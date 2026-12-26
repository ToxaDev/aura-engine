//! The HTTP side: slskd's REST API under `<base>/api/v0`, its API key or a
//! session token, and the retries its one-request-at-a-time limits need.

use std::time::Duration;

use reqwest::{Method, RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::sync::Mutex;

use crate::dto;
use crate::{Auth, FetchError};

/// slskd answers 429 when a search or an enqueue is already running; it lasts
/// a moment, so the request goes again this many times.
const BUSY_RETRIES: u32 = 8;
const BUSY_WAIT: Duration = Duration::from_millis(400);

pub(crate) struct Client {
    http: reqwest::Client,
    api: String,
    auth: Auth,
    /// The session token, when `auth` is a login (fetched on first use, again on 401).
    token: Mutex<Option<String>>,
}

/// Percent-encodes one path segment (a Soulseek user name can hold anything).
pub(crate) fn segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl Client {
    pub(crate) fn new(base_url: &str, auth: Auth, timeout: Duration) -> Result<Self, FetchError> {
        let http = reqwest::Client::builder()
            .timeout(timeout)
            .user_agent(concat!("aura-courier/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| FetchError::Config(e.to_string()))?;
        let base = base_url.trim().trim_end_matches('/');
        if !(base.starts_with("http://") || base.starts_with("https://")) {
            return Err(FetchError::Config(format!("slskd address must start with http:// or https://: {base_url}")));
        }
        Ok(Self { http, api: format!("{base}/api/v0"), auth, token: Mutex::new(None) })
    }

    async fn login(&self) -> Result<String, FetchError> {
        let Auth::Login { username, password } = &self.auth else {
            return Err(FetchError::Unauthorized);
        };
        let resp = self
            .http
            .post(format!("{}/session", self.api))
            .json(&dto::LoginRequest { username, password })
            .send()
            .await
            .map_err(FetchError::from_reqwest)?;
        if resp.status() == StatusCode::UNAUTHORIZED || resp.status() == StatusCode::FORBIDDEN {
            return Err(FetchError::Unauthorized);
        }
        let resp = check(resp).await?;
        let t: dto::TokenResponse = resp.json().await.map_err(FetchError::from_reqwest)?;
        Ok(t.token)
    }

    async fn authorize(&self, rb: RequestBuilder, fresh: bool) -> Result<RequestBuilder, FetchError> {
        Ok(match &self.auth {
            Auth::None => rb,
            Auth::ApiKey(key) => rb.header("X-API-Key", key),
            Auth::Login { .. } => {
                let mut tok = self.token.lock().await;
                if fresh || tok.is_none() {
                    *tok = Some(self.login().await?);
                }
                rb.bearer_auth(tok.as_deref().unwrap_or_default())
            }
        })
    }

    /// Sends one request: a 401 with a login gets a new token once, a 429 waits and goes again.
    async fn send<B: Serialize + ?Sized>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
    ) -> Result<reqwest::Response, FetchError> {
        let url = format!("{}{}", self.api, path);
        let mut fresh = false;
        let mut busy = 0;
        loop {
            let mut rb = self.http.request(method.clone(), &url);
            if let Some(b) = body {
                rb = rb.json(b);
            }
            let rb = self.authorize(rb, fresh).await?;
            let resp = rb.send().await.map_err(FetchError::from_reqwest)?;
            match resp.status() {
                StatusCode::UNAUTHORIZED if matches!(self.auth, Auth::Login { .. }) && !fresh => fresh = true,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err(FetchError::Unauthorized),
                StatusCode::TOO_MANY_REQUESTS if busy < BUSY_RETRIES => {
                    busy += 1;
                    tokio::time::sleep(BUSY_WAIT).await;
                }
                _ => return Ok(resp),
            }
        }
    }

    pub(crate) async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, FetchError> {
        let resp = check(self.send::<()>(Method::GET, path, None).await?).await?;
        resp.json().await.map_err(FetchError::from_reqwest)
    }

    /// GET that tells a 404 apart (`None`).
    pub(crate) async fn get_opt<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>, FetchError> {
        let resp = self.send::<()>(Method::GET, path, None).await?;
        if resp.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let resp = check(resp).await?;
        resp.json().await.map(Some).map_err(FetchError::from_reqwest)
    }

    pub(crate) async fn post<B: Serialize + ?Sized>(&self, path: &str, body: &B) -> Result<reqwest::Response, FetchError> {
        self.send(Method::POST, path, Some(body)).await
    }

    /// PUT with no body (stops a search).
    pub(crate) async fn put_empty(&self, path: &str) -> Result<(), FetchError> {
        check(self.send::<()>(Method::PUT, path, None).await?).await.map(|_| ())
    }

    /// DELETE, best effort: the answer is not looked at.
    pub(crate) async fn delete(&self, path: &str) {
        let _ = self.send::<()>(Method::DELETE, path, None).await;
    }

    /// Whether slskd is up and this crate may use it (`GET /session`).
    pub(crate) async fn ping(&self) -> Result<(), FetchError> {
        let resp = self.send::<()>(Method::GET, "/session", None).await?;
        check(resp).await.map(|_| ())
    }
}

/// Turns a non-2xx answer into an error carrying slskd's text.
pub(crate) async fn check(resp: reqwest::Response) -> Result<reqwest::Response, FetchError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().await.unwrap_or_default();
    Err(FetchError::Server { status: status.as_u16(), message: text.trim().chars().take(500).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_encodes_all_but_unreserved() {
        assert_eq!(segment("a b/ё"), "a%20b%2F%D1%91");
        assert_eq!(segment("User_1.x~"), "User_1.x~");
    }

    #[test]
    fn rejects_address_without_scheme() {
        assert!(Client::new("localhost:5030", Auth::None, Duration::from_secs(5)).is_err());
        assert!(Client::new("http://localhost:5030/", Auth::None, Duration::from_secs(5)).is_ok());
    }
}
