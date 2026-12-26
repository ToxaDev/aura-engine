//! Anonymous usage counts of the streamer, as the desktop app's
//! (`desktop-app/src/js/usage-stats-core.js`), marked `"app": "streamer"`: a
//! random number made for this installation (not taken from the computer, and
//! made anew when the counts are turned off and on again), the version, the
//! system, and for each day the minutes the streamer ran and the minutes music
//! played; and for each day as minutes under short names: `st:app` while the
//! desktop app runs on the same machine, `st:remote` while a page of the remote
//! is open. No titles, paths, devices or names.
//!
//! It goes at the start and every ten minutes; the minutes not sent wait in the
//! pages' store (`kv.rs`, on disk) for up to 30 days. Failures are silent.
//!
//! On unless turned off: the switch and the one notice are the app's own, in the
//! remote's page (`usage-stats.js`, the head's bug), and they write the same keys
//! into the same store. Off forgets the number and the minutes not yet sent.

use crate::kv::Kv;
use chrono::{Duration as Days, Local, NaiveDate};
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Duration;

pub const OFF_KEY: &str = "auraUsageOff";
pub const ID_KEY: &str = "auraUsageId";
pub const PENDING_KEY: &str = "auraUsagePending";
pub const FEAT_KEY: &str = "auraUsageFeat";
/// Only for a test receiver, as in the app.
pub const URL_KEY: &str = "auraUsageUrl";

pub const PING_URL: &str = "https://toxadev-aura-engine-audio-upscaler.hf.space/api/ping";
pub const SEND_EVERY_MIN: u32 = 10;
pub const KEEP_DAYS: i64 = 30;
const MAX_KEYS_PER_DAY: usize = 120;
const MAX_COUNT: u64 = 100_000;

/// The desktop app's process name, with no `.exe`.
const APP_PROCESS: &str = "aura-engine";

/// Where the counts are kept: the pages' store, or a map in a test.
pub trait Store {
    fn get(&self, key: &str) -> Option<String>;
    fn put(&self, key: &str, value: Option<String>);
}

impl<T: Store + ?Sized> Store for Arc<T> {
    fn get(&self, key: &str) -> Option<String> {
        (**self).get(key)
    }
    fn put(&self, key: &str, value: Option<String>) {
        (**self).put(key, value)
    }
}

impl Store for Kv {
    fn get(&self, key: &str) -> Option<String> {
        Kv::get(self, key)
    }
    fn put(&self, key: &str, value: Option<String>) {
        let _ = self.set(key.to_string(), value);
    }
}

pub fn day_of(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn is_day(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() })
}

/// A feature key: lower case, digits and : . _ -, at most 40 long.
pub fn is_key(k: &str) -> bool {
    let b = k.as_bytes();
    !b.is_empty()
        && b.len() <= 40
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b":._-".contains(c))
}

fn is_uuid_v4(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            14 => *c == b'4',
            19 => b"89ab".contains(c),
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
}

fn random_id() -> String {
    let mut b: [u8; 16] = rand::random();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// 'win', 'mac', 'linux' or 'other'.
pub fn os_name() -> &'static str {
    if cfg!(windows) {
        "win"
    } else if cfg!(target_os = "macos") {
        "mac"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

pub type Pending = std::collections::BTreeMap<String, [u32; 2]>;
pub type Features = std::collections::BTreeMap<String, std::collections::BTreeMap<String, u64>>;

pub struct Meter<S: Store> {
    pub store: S,
}

impl<S: Store> Meter<S> {
    pub fn enabled(&self) -> bool {
        self.store.get(OFF_KEY).as_deref() != Some("1")
    }

    /// Off: nothing of the counts is kept (the page drops them too; this covers
    /// a minute counted while the switch went).
    pub fn forget(&self) {
        for k in [ID_KEY, PENDING_KEY, FEAT_KEY] {
            if self.store.get(k).is_some() {
                self.store.put(k, None);
            }
        }
    }

    pub fn id(&self) -> String {
        match self.store.get(ID_KEY) {
            Some(v) if is_uuid_v4(&v) => v,
            _ => {
                let v = random_id();
                self.store.put(ID_KEY, Some(v.clone()));
                v
            }
        }
    }

    fn oldest(today: NaiveDate) -> String {
        day_of(today - Days::days(KEEP_DAYS))
    }

    /// { day: [running, playing] }, only well-formed days within KEEP_DAYS.
    pub fn pending(&self, today: NaiveDate) -> Pending {
        let limit = Self::oldest(today);
        let raw: Value = self.store.get(PENDING_KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        let mut out = Pending::new();
        if let Value::Object(m) = raw {
            for (d, v) in m {
                if !is_day(&d) || d < limit {
                    continue;
                }
                let Value::Array(a) = v else { continue };
                let n = |i: usize| a.get(i).and_then(Value::as_f64).unwrap_or(0.0).floor().clamp(0.0, 1440.0) as u32;
                let open = n(0);
                out.insert(d, [open, n(1).min(open)]);
            }
        }
        out
    }

    fn keep(&self, p: &Pending) {
        self.store.put(PENDING_KEY, Some(serde_json::to_string(p).unwrap_or_default()));
    }

    /// { day: { key: n } }, only well-formed days, keys and counts.
    pub fn features(&self, today: NaiveDate) -> Features {
        let limit = Self::oldest(today);
        let raw: Value = self.store.get(FEAT_KEY).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
        let mut out = Features::new();
        if let Value::Object(m) = raw {
            for (d, v) in m {
                if !is_day(&d) || d < limit {
                    continue;
                }
                let Value::Object(keys) = v else { continue };
                let mut day = std::collections::BTreeMap::new();
                for (k, n) in keys {
                    let n = n.as_f64().unwrap_or(0.0).floor().clamp(0.0, MAX_COUNT as f64) as u64;
                    if is_key(&k) && n > 0 && day.len() < MAX_KEYS_PER_DAY {
                        day.insert(k, n);
                    }
                }
                if !day.is_empty() {
                    out.insert(d, day);
                }
            }
        }
        out
    }

    fn keep_feat(&self, f: &Features) {
        self.store.put(FEAT_KEY, Some(serde_json::to_string(f).unwrap_or_default()));
    }

    /// One minute of the streamer running, music playing or not; `keys`: what
    /// was so during it (each gets the minute).
    pub fn minute(&self, today: NaiveDate, playing: bool, keys: &[&str]) {
        if !self.enabled() {
            self.forget();
            return;
        }
        let d = day_of(today);
        if !keys.is_empty() {
            let mut f = self.features(today);
            let day = f.entry(d.clone()).or_default();
            for k in keys {
                if !is_key(k) || (!day.contains_key(*k) && day.len() >= MAX_KEYS_PER_DAY) {
                    continue;
                }
                let n = day.entry(k.to_string()).or_insert(0);
                *n = (*n + 1).min(MAX_COUNT);
            }
            if !day.is_empty() {
                self.keep_feat(&f);
            }
        }
        let mut p = self.pending(today);
        let [open, play] = p.get(&d).copied().unwrap_or([0, 0]);
        let open1 = (open + 1).min(1440);
        p.insert(d, [open1, (play + u32::from(playing)).min(open1)]);
        self.keep(&p);
    }

    /// What goes: today always named, minutes or not, so a start counts.
    pub fn body(&self, today: NaiveDate, version: &str) -> (Value, Pending, Features) {
        let mut p = self.pending(today);
        p.entry(day_of(today)).or_insert([0, 0]);
        let f = self.features(today);
        let mut b = Map::new();
        b.insert("id".into(), json!(self.id()));
        b.insert("v".into(), json!(version));
        b.insert("ui".into(), json!(0));
        b.insert("os".into(), json!(os_name()));
        b.insert("days".into(), json!(p));
        if !f.is_empty() {
            b.insert("f".into(), json!(f));
        }
        b.insert("app".into(), json!("streamer"));
        (Value::Object(b), p, f)
    }

    /// The receiver took `sent`: only those minutes go, what was counted
    /// meanwhile stays.
    pub fn sent(&self, today: NaiveDate, sent: &Pending, sent_f: &Features) {
        let mut after = self.pending(today);
        for (d, [o, pl]) in sent {
            if let Some(a) = after.get(d).copied() {
                let left = [a[0].saturating_sub(*o), a[1].saturating_sub(*pl)];
                if left == [0, 0] {
                    after.remove(d);
                } else {
                    after.insert(d.clone(), left);
                }
            }
        }
        self.keep(&after);
        let mut fa = self.features(today);
        for (d, m) in sent_f {
            let Some(day) = fa.get_mut(d) else { continue };
            for (k, n) in m {
                let left = day.get(k).copied().unwrap_or(0).saturating_sub(*n);
                if left > 0 {
                    day.insert(k.clone(), left);
                } else {
                    day.remove(k);
                }
            }
            if day.is_empty() {
                fa.remove(d);
            }
        }
        self.keep_feat(&fa);
    }
}

/// Whether a process named as the desktop app runs on this machine.
fn app_running(sys: &mut sysinfo::System) -> bool {
    use sysinfo::{ProcessExt, ProcessRefreshKind, SystemExt};
    sys.refresh_processes_specifics(ProcessRefreshKind::new());
    sys.processes().values().any(|p| {
        let n = p.name().to_ascii_lowercase();
        n.strip_suffix(".exe").unwrap_or(&n) == APP_PROCESS
    })
}

async fn post(url: &str, text: String) -> bool {
    let Ok(client) = reqwest::Client::builder().timeout(Duration::from_secs(30)).build() else { return false };
    match client.post(url).header("content-type", "text/plain").body(text).send().await {
        Ok(r) => r.status().is_success(),
        Err(_) => false,
    }
}

async fn send(meter: &Meter<Arc<Kv>>) {
    if !meter.enabled() {
        return;
    }
    let today = Local::now().date_naive();
    let (body, p, f) = meter.body(today, env!("CARGO_PKG_VERSION"));
    let url = meter.store.get(URL_KEY).unwrap_or_else(|| PING_URL.to_string());
    if post(&url, body.to_string()).await && meter.enabled() {
        meter.sent(Local::now().date_naive(), &p, &f);
    }
}

/// The minute clock and the sends, for as long as the streamer runs.
/// `pages_open`: whether a page of the remote is open now.
pub fn start(kv: Arc<Kv>, pages_open: impl Fn() -> bool + Send + 'static) {
    tokio::spawn(async move {
        use sysinfo::SystemExt;
        let meter = Meter { store: kv };
        let sys = Arc::new(std::sync::Mutex::new(sysinfo::System::new()));
        send(&meter).await;
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.tick().await;
        let mut minutes = 0u32;
        loop {
            tick.tick().await;
            let playing = aura_core::player::controller::is_playing_now().unwrap_or(false);
            let s = sys.clone();
            let app = tokio::task::spawn_blocking(move || app_running(&mut s.lock().unwrap_or_else(|e| e.into_inner())))
                .await
                .unwrap_or(false);
            let mut keys = Vec::new();
            if app {
                keys.push("st:app");
            }
            if pages_open() {
                keys.push("st:remote");
            }
            // A station on the air, as the app counts it (the page's `p:radio`).
            if playing && aura_core::player::controller::is_radio_now() {
                keys.push("p:radio");
            }
            meter.minute(Local::now().date_naive(), playing, &keys);
            minutes += 1;
            if minutes % SEND_EVERY_MIN == 0 {
                send(&meter).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Map(Mutex<HashMap<String, String>>);
    impl Store for Map {
        fn get(&self, k: &str) -> Option<String> {
            self.0.lock().unwrap().get(k).cloned()
        }
        fn put(&self, k: &str, v: Option<String>) {
            let mut m = self.0.lock().unwrap();
            match v {
                Some(v) => m.insert(k.into(), v),
                None => m.remove(k),
            };
        }
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn the_body_is_the_apps_with_the_streamer_marked() {
        let m = Meter { store: Map::default() };
        let t = day("2026-12-24");
        m.minute(t, true, &["st:app"]);
        m.minute(t, false, &["st:app", "st:remote"]);
        let (b, _, _) = m.body(t, "2.4.6");
        assert!(is_uuid_v4(b["id"].as_str().unwrap()));
        assert_eq!(b["v"], "2.4.6");
        assert_eq!(b["ui"], 0);
        assert_eq!(b["app"], "streamer");
        assert_eq!(b["days"]["2026-12-24"], json!([2, 1]));
        assert_eq!(b["f"]["2026-12-24"], json!({"st:app": 2, "st:remote": 1}));
        let keys: Vec<_> = b.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys.len(), 7, "id v ui os days f app: {keys:?}");
    }

    #[test]
    fn a_start_with_nothing_counted_still_names_today_and_sends_no_features() {
        let m = Meter { store: Map::default() };
        let (b, _, _) = m.body(day("2026-12-24"), "2.4.6");
        assert_eq!(b["days"], json!({"2026-12-24": [0, 0]}));
        assert!(b.get("f").is_none());
    }

    #[test]
    fn only_the_sent_minutes_go_and_those_counted_meanwhile_stay() {
        let m = Meter { store: Map::default() };
        let t = day("2026-12-24");
        for _ in 0..3 {
            m.minute(t, true, &["st:app"]);
        }
        let (_, p, f) = m.body(t, "x");
        m.minute(t, false, &["st:app", "st:remote"]);
        m.sent(t, &p, &f);
        assert_eq!(m.pending(t).get("2026-12-24"), Some(&[1, 0]));
        let left = m.features(t);
        assert_eq!(left["2026-12-24"].get("st:app"), Some(&1));
        assert_eq!(left["2026-12-24"].get("st:remote"), Some(&1));
        let (_, p, f) = m.body(t, "x");
        m.sent(t, &p, &f);
        assert!(m.pending(t).is_empty());
        assert!(m.features(t).is_empty());
    }

    #[test]
    fn days_older_than_thirty_and_broken_entries_are_dropped() {
        let m = Meter { store: Map::default() };
        m.store.put(
            PENDING_KEY,
            Some(r#"{"2026-11-01":[5,2],"2026-12-01":[9000,9999],"bad":[1,1],"2026-12-02":"x"}"#.into()),
        );
        m.store.put(FEAT_KEY, Some(r#"{"2026-12-01":{"st:app":3,"C:\\x":1,"st:remote":0}}"#.into()));
        let t = day("2026-12-24");
        assert_eq!(m.pending(t), Pending::from([("2026-12-01".into(), [1440, 1440])]));
        assert_eq!(m.features(t)["2026-12-01"].len(), 1);
    }

    #[test]
    fn off_counts_nothing_and_forgets_and_on_again_is_a_new_number() {
        let m = Meter { store: Map::default() };
        let t = day("2026-12-24");
        m.minute(t, true, &["st:app"]);
        let first = m.id();
        m.store.put(OFF_KEY, Some("1".into()));
        m.minute(t, true, &["st:app"]);
        assert!(m.store.get(PENDING_KEY).is_none() && m.store.get(FEAT_KEY).is_none() && m.store.get(ID_KEY).is_none());
        m.store.put(OFF_KEY, None);
        assert_ne!(m.id(), first);
    }

    #[test]
    fn a_feature_key_is_a_short_name_never_a_value() {
        assert!(is_key("st:app") && is_key("p:out:dsd256"));
        assert!(!is_key("") && !is_key("St:app") && !is_key("C:\\x") && !is_key(&"a".repeat(41)));
    }
}
