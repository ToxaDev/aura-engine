//! `TrackFetcher` against a stand-in slskd: the same routes and JSON shapes,
//! answers chosen by each test.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aura_courier::{DownloadState, FetchConfig, FetchError, FetchOutcome, QualityPolicy, TrackFetcher};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};

#[derive(Default)]
struct Mock {
    /// Peers' answers to every search.
    responses: Value,
    /// Users whose enqueue answers 500 (offline).
    offline: Vec<String>,
    /// How many polls before the search is complete.
    polls_left: u32,
    /// Answer 429 to the first search this many times.
    busy: u32,
    /// What was enqueued: (user, filename).
    enqueued: Vec<(String, String)>,
    /// State the download reports.
    transfer_state: String,
    /// slskd's attempts at the download, the last attempt's error, and
    /// whether it was taken off the list.
    transfer_attempts: u32,
    transfer_exception: Option<String>,
    transfer_removed: bool,
    deleted_searches: u32,
    /// slskd is not logged in to Soulseek.
    logged_out: bool,
    /// The search is complete (timed out or stopped); like slskd, answers are
    /// served only then.
    complete: bool,
    stops: u32,
}

type Shared = Arc<Mutex<Mock>>;

const KEY: &str = "test-key";
const SEARCH_ID: &str = "8d9b2a4e-1111-2222-3333-444455556666";
const TRANSFER_ID: &str = "0b7c1e2f-aaaa-bbbb-cccc-ddddeeeeffff";

fn authed(h: &HeaderMap) -> bool {
    h.get("x-api-key").is_some_and(|v| v == KEY)
}

async fn start_search(State(m): State<Shared>, h: HeaderMap, Json(body): Json<Value>) -> impl IntoResponse {
    if !authed(&h) {
        return (StatusCode::UNAUTHORIZED, Json(json!(null)));
    }
    let mut m = m.lock().unwrap();
    if m.busy > 0 {
        m.busy -= 1;
        return (StatusCode::TOO_MANY_REQUESTS, Json(json!("Only one concurrent operation is permitted")));
    }
    assert!(body["searchText"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(body["searchTimeout"].as_u64().unwrap() >= 5);
    (StatusCode::OK, Json(json!({"id": SEARCH_ID, "isComplete": false, "state": "InProgress", "responseCount": 0, "searchText": body["searchText"]})))
}

async fn get_search(State(m): State<Shared>, Path(id): Path<String>) -> impl IntoResponse {
    assert_eq!(id, SEARCH_ID);
    let mut m = m.lock().unwrap();
    let done = m.complete || m.polls_left == 0;
    m.complete = done;
    m.polls_left = m.polls_left.saturating_sub(1);
    Json(json!({"id": SEARCH_ID, "isComplete": done, "state": if done {"Completed, TimedOut"} else {"InProgress"}}))
}

async fn delete_search(State(m): State<Shared>) -> StatusCode {
    m.lock().unwrap().deleted_searches += 1;
    StatusCode::NO_CONTENT
}

async fn stop_search(State(m): State<Shared>) -> StatusCode {
    let mut m = m.lock().unwrap();
    m.stops += 1;
    m.complete = true;
    StatusCode::NO_CONTENT
}

async fn responses(State(m): State<Shared>) -> Json<Value> {
    let m = m.lock().unwrap();
    Json(if m.complete { m.responses.clone() } else { json!([]) })
}

async fn enqueue(State(m): State<Shared>, Path(user): Path<String>, Json(body): Json<Value>) -> impl IntoResponse {
    let mut m = m.lock().unwrap();
    if m.offline.contains(&user) {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!(format!("User {user} appears to be offline"))));
    }
    let filename = body[0]["filename"].as_str().unwrap().to_string();
    m.enqueued.push((user.clone(), filename.clone()));
    (
        StatusCode::CREATED,
        Json(json!({"enqueued": [{"id": TRANSFER_ID, "username": user, "filename": filename, "size": body[0]["size"], "state": "Requested"}], "failed": []})),
    )
}

async fn transfer(State(m): State<Shared>, Path((user, id)): Path<(String, String)>) -> impl IntoResponse {
    assert_eq!(id, TRANSFER_ID);
    let m = m.lock().unwrap();
    let state = m.transfer_state.clone();
    let done = state.contains("Succeeded");
    Json(json!({
        "id": TRANSFER_ID, "username": user, "filename": "x", "size": 1000,
        "state": state, "bytesTransferred": if done {1000} else {250}, "percentComplete": if done {100.0} else {25.0},
        "averageSpeed": 500.0, "attempts": m.transfer_attempts, "exception": m.transfer_exception, "removed": m.transfer_removed
    }))
}

async fn server(State(m): State<Shared>, h: HeaderMap) -> impl IntoResponse {
    if !authed(&h) {
        return (StatusCode::UNAUTHORIZED, Json(json!(null)));
    }
    let on = !m.lock().unwrap().logged_out;
    (StatusCode::OK, Json(json!({"address": "vps.slsknet.org", "state": if on {"Connected, LoggedIn"} else {"Disconnected"}, "isConnected": on, "isLoggedIn": on})))
}

async fn serve(mock: Mock) -> (SocketAddr, Shared) {
    let shared = Arc::new(Mutex::new(mock));
    let app = Router::new()
        .route("/api/v0/server", get(server))
        .route("/api/v0/searches", post(start_search))
        .route("/api/v0/searches/{id}", get(get_search).put(stop_search).delete(delete_search))
        .route("/api/v0/searches/{id}/responses", get(responses))
        .route("/api/v0/transfers/downloads/{user}", post(enqueue))
        .route("/api/v0/transfers/downloads/{user}/{id}", get(transfer))
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, shared)
}

fn fetcher(addr: SocketAddr) -> TrackFetcher {
    TrackFetcher::new(FetchConfig::new(format!("http://{addr}")).with_api_key(KEY).with_search_timeout(Duration::from_millis(50)).with_login_wait(Duration::from_millis(300)))
        .unwrap()
}

fn peers() -> Value {
    json!([
        {"username": "mp3guy", "hasFreeUploadSlot": true, "queueLength": 0, "uploadSpeed": 900000, "files": [
            {"filename": "@@a\\Music\\Daft Punk\\RAM\\08 Get Lucky.mp3", "size": 9000000, "bitRate": 320, "length": 369}
        ]},
        {"username": "hires fan", "hasFreeUploadSlot": true, "queueLength": 0, "uploadSpeed": 800000, "files": [
            {"filename": "@@b\\Daft Punk\\Random Access Memories [24-88]\\08 - Get Lucky.flac", "size": 120000000, "bitDepth": 24, "sampleRate": 88200, "length": 369},
            {"filename": "@@b\\Daft Punk\\Random Access Memories [24-88]\\cover.jpg", "size": 100000}
        ]},
        {"username": "cdrip", "hasFreeUploadSlot": true, "queueLength": 0, "uploadSpeed": 800000, "files": [
            {"filename": "@@c\\Daft Punk - RAM\\08 Get Lucky.flac", "size": 40000000, "bitDepth": 16, "sampleRate": 44100, "length": 369}
        ]}
    ])
}

#[tokio::test]
async fn fetch_picks_hires_and_starts_it() {
    let (addr, m) = serve(Mock { responses: peers(), polls_left: 2, busy: 2, transfer_state: "InProgress".into(), ..Mock::default() }).await;
    let f = fetcher(addr);
    let out = f.fetch("Daft Punk – Get Lucky").await.unwrap();
    let FetchOutcome::Started(dl) = out else { panic!("{out:?}") };
    assert_eq!(dl.username, "hires fan");
    assert_eq!(dl.quality.to_string(), "FLAC 24/88.2");
    assert_eq!(dl.found, 3);
    assert_eq!(dl.id, TRANSFER_ID);
    assert_eq!(dl.expected_relative_path(), "Random Access Memories [24-88]/08 - Get Lucky.flac");
    {
        let m = m.lock().unwrap();
        assert_eq!(m.enqueued.len(), 1);
        assert_eq!(m.deleted_searches, 1);
    }
    let s = f.status(&dl).await.unwrap();
    assert_eq!(s.state, DownloadState::InProgress);
    assert_eq!(s.percent, 25.0);
}

#[tokio::test]
async fn skips_offline_peer() {
    let (addr, m) = serve(Mock { responses: peers(), offline: vec!["hires fan".into()], ..Mock::default() }).await;
    let out = fetcher(addr).fetch("daft punk get lucky").await.unwrap();
    assert_eq!(out.download().unwrap().username, "cdrip");
    assert_eq!(m.lock().unwrap().enqueued, [("cdrip".to_string(), "@@c\\Daft Punk - RAM\\08 Get Lucky.flac".to_string())]);
}

#[tokio::test]
async fn unavailable_when_every_peer_is_offline() {
    let offline = vec!["hires fan".into(), "cdrip".into(), "mp3guy".into()];
    let (addr, _) = serve(Mock { responses: peers(), offline, ..Mock::default() }).await;
    assert_eq!(fetcher(addr).fetch("daft punk get lucky").await.unwrap(), FetchOutcome::Unavailable { found: 3 });
}

#[tokio::test]
async fn not_found() {
    let (addr, m) = serve(Mock { responses: peers(), ..Mock::default() }).await;
    assert_eq!(fetcher(addr).fetch("Metallica One").await.unwrap(), FetchOutcome::NotFound);
    assert!(m.lock().unwrap().enqueued.is_empty());
}

#[tokio::test]
async fn lossless_only_policy() {
    let (addr, _) = serve(Mock { responses: json!([peers()[0].clone()]), ..Mock::default() }).await;
    let cfg = FetchConfig::new(format!("http://{addr}"))
        .with_api_key(KEY)
        .with_search_timeout(Duration::from_millis(50))
        .with_quality(QualityPolicy { lossless_only: true, ..QualityPolicy::default() });
    assert_eq!(TrackFetcher::new(cfg).unwrap().fetch("daft punk get lucky").await.unwrap(), FetchOutcome::NotFound);
}

#[tokio::test]
async fn wait_reports_until_done() {
    let (addr, m) = serve(Mock { responses: peers(), transfer_state: "Queued, Remotely".into(), ..Mock::default() }).await;
    let f = fetcher(addr);
    let dl = f.fetch("daft punk get lucky").await.unwrap().download().unwrap().clone();
    let m2 = m.clone();
    let mut seen = Vec::new();
    let end = f
        .wait(&dl, Duration::from_millis(20), |s| {
            seen.push(s.state);
            m2.lock().unwrap().transfer_state = "Completed, Succeeded".into();
        })
        .await
        .unwrap();
    assert_eq!(end.state, DownloadState::Succeeded);
    assert_eq!(end.percent, 100.0);
    assert_eq!(seen, [DownloadState::Queued, DownloadState::Succeeded]);
}

#[tokio::test]
async fn wrong_key_is_unauthorized() {
    let (addr, _) = serve(Mock::default()).await;
    let f = TrackFetcher::new(FetchConfig::new(format!("http://{addr}")).with_api_key("wrong")).unwrap();
    assert_eq!(f.fetch("anything").await.unwrap_err(), FetchError::Unauthorized);
}

#[tokio::test]
async fn unreachable_server() {
    let f = TrackFetcher::new(FetchConfig::new("http://127.0.0.1:1").with_api_key(KEY).with_login_wait(Duration::from_millis(300))).unwrap();
    assert!(matches!(f.fetch("anything").await.unwrap_err(), FetchError::Unreachable(_)));
}

#[tokio::test]
async fn empty_query() {
    let f = TrackFetcher::new(FetchConfig::new("http://127.0.0.1:1")).unwrap();
    assert_eq!(f.fetch(" — ").await.unwrap_err(), FetchError::EmptyQuery);
}

#[tokio::test]
async fn nothing_before_login() {
    let (addr, m) = serve(Mock { responses: peers(), logged_out: true, ..Mock::default() }).await;
    assert_eq!(fetcher(addr).fetch("daft punk get lucky").await.unwrap_err(), FetchError::NotLoggedIn);
    assert!(m.lock().unwrap().enqueued.is_empty());
}

#[tokio::test]
async fn a_search_waits_for_slskd_to_log_in_again() {
    // slskd restarted (new shares) or mending a dropped link: logged in a moment later.
    let (addr, m) = serve(Mock { responses: peers(), logged_out: true, transfer_state: "InProgress".into(), ..Mock::default() }).await;
    let m2 = m.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(400)).await;
        m2.lock().unwrap().logged_out = false;
    });
    let f = TrackFetcher::new(
        FetchConfig::new(format!("http://{addr}"))
            .with_api_key(KEY)
            .with_search_timeout(Duration::from_millis(50))
            .with_login_wait(Duration::from_secs(5)),
    )
    .unwrap();
    let out = f.fetch("daft punk get lucky").await.unwrap();
    assert_eq!(out.download().unwrap().username, "hires fan");
}

#[tokio::test]
async fn stops_a_long_search_and_waits_for_its_answers() {
    // A popular track: slskd keeps the search running past our timeout.
    let (addr, m) = serve(Mock { responses: peers(), polls_left: u32::MAX, transfer_state: "InProgress".into(), ..Mock::default() }).await;
    let out = fetcher(addr).fetch("Daft Punk - Get Lucky").await.unwrap();
    assert_eq!(out.download().unwrap().username, "hires fan");
    assert_eq!(m.lock().unwrap().stops, 1);
}

/// slskd trying a peer again (`Completed, Errored` is not shown in between,
/// the download goes back to `Queued, Locally`): told as `retrying`, and the
/// change is reported though the state is still Queued.
#[tokio::test]
async fn a_retry_of_slskd_is_told_and_a_removed_download_has_failed() {
    let (addr, m) = serve(Mock { responses: peers(), transfer_state: "Queued, Remotely".into(), transfer_attempts: 1, ..Mock::default() }).await;
    let f = fetcher(addr);
    let dl = f.fetch("daft punk get lucky").await.unwrap().download().unwrap().clone();
    let s = f.status(&dl).await.unwrap();
    assert_eq!((s.state, s.retrying, s.attempts), (DownloadState::Queued, false, 1));
    let m2 = m.clone();
    let mut seen = Vec::new();
    let end = f
        .wait(&dl, Duration::from_millis(20), |s| {
            seen.push((s.state, s.retrying));
            let mut m = m2.lock().unwrap();
            if !s.retrying {
                m.transfer_state = "Queued, Locally".into();
                m.transfer_attempts = 2;
                m.transfer_exception = Some("Failed to establish a direct or indirect transfer connection".into());
            } else {
                // Taken off slskd's list while not finished.
                m.transfer_removed = true;
            }
        })
        .await
        .unwrap();
    assert_eq!(seen, [(DownloadState::Queued, false), (DownloadState::Queued, true), (DownloadState::Failed, false)]);
    assert_eq!(end.state, DownloadState::Failed);
    assert!(end.error.as_deref().unwrap_or("").contains("transfer connection"));
}
