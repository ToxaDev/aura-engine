//! slskd run by the player itself, on Windows, Linux and macOS.
//!
//! [`LocalSlskd`] keeps the module's own settings (the Soulseek account, the
//! shared folders, the downloads folder) in one JSON file, writes slskd's
//! config from them, starts slskd as a child process listening on 127.0.0.1
//! only, and hands out a [`TrackFetcher`] wired to it.
//!
//! Soulseek has no separate sign-up: the first login with a name nobody holds
//! creates the account with that password; a taken name with another password
//! is refused. So [`LocalSlskd::sign_in`] is both "register" and "log in", and
//! the account is saved only once the server took it. After that,
//! [`LocalSlskd::start`] logs in by itself. Until an account is saved there
//! is no fetcher, so nothing can be downloaded.
//!
//! The password is kept in the settings file as plain text, as slskd keeps it
//! in its own config; the file lives in the app's data folder.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::portmap::{PortMap, PortMapState};
use crate::{FetchConfig, FetchError, TrackFetcher};

/// The settings file's name in the data folder.
pub const SETTINGS_FILE: &str = "aura-courier.json";
/// slskd's own folder (config, database, logs) in the data folder.
pub const SLSKD_DIR: &str = "slskd";

/// A Soulseek account.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Account({}, …)", self.username)
    }
}

/// What the module remembers between runs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LocalSettings {
    /// Saved only after the Soulseek server accepted it.
    pub account: Option<Account>,
    /// Folders slskd shares (and indexes) for other users.
    pub shared_dirs: Vec<PathBuf>,
    /// Where downloads land; `None`: `<data>/downloads`.
    pub downloads_dir: Option<PathBuf>,
    /// slskd's HTTP port on 127.0.0.1 (not 5030, so a slskd of the user's own keeps its port).
    pub http_port: u16,
    /// The port other Soulseek users connect to (forward it on the router for best results).
    pub listen_port: u16,
    /// The key this module uses with slskd (made on first run).
    pub api_key: String,
    /// slskd's web page login (`http://127.0.0.1:<http_port>`), user `aura`.
    pub web_password: String,
    /// Ask the router (UPnP, NAT-PMP) to forward `listen_port` to this machine.
    pub forward_port: bool,
}

impl Default for LocalSettings {
    fn default() -> Self {
        Self {
            account: None,
            shared_dirs: Vec::new(),
            downloads_dir: None,
            http_port: 5130,
            listen_port: 50300,
            api_key: String::new(),
            web_password: String::new(),
            forward_port: true,
        }
    }
}

/// The module's own log in the data folder (port forwarding, mostly).
pub const LOG_FILE: &str = "aura-courier.log";
/// The log is started over when it grows past this.
const LOG_MAX_BYTES: u64 = 256 * 1024;

// slskd's transfer limits (`transfers:` in slskd.yml).
//
// Downloads: no cap of our own, neither on speed nor on how many files run at
// once (the app decides how many tracks it fetches). Uploads: a few slots at
// full speed. Sharing is what other users judge us by, and a peer that sees
// us sending gives our requests a better place, so uploads are kept on;
// a handful of slots keeps them from eating the line that downloads need.
/// slskd's "no limit" (int.MaxValue).
const SLSKD_UNLIMITED: u32 = i32::MAX as u32;
/// Files sent to other users at once.
pub const UPLOAD_SLOTS: u32 = 8;
/// KiB/s for all uploads together; `SLSKD_UNLIMITED`: the line's speed.
pub const UPLOAD_SPEED_LIMIT_KIB: u32 = SLSKD_UNLIMITED;
/// KiB/s for all downloads together.
pub const DOWNLOAD_SPEED_LIMIT_KIB: u32 = SLSKD_UNLIMITED;
/// Files downloaded at once (slskd's own queue; the app sets the pace).
pub const DOWNLOAD_SLOTS: u32 = SLSKD_UNLIMITED;

/// Why [`LocalSlskd::sign_in`] or [`LocalSlskd::start`] did not end logged in.
#[derive(Debug, Clone, PartialEq)]
pub enum SignInError {
    /// No account saved yet: ask for a name and password, then `sign_in`.
    NoAccount,
    /// The name is taken and the password is not its own.
    Rejected,
    /// The name or password is empty or too long.
    InvalidInput(&'static str),
    /// slskd could not be started or did not come up.
    Daemon(String),
    /// slskd runs but did not reach the Soulseek server (network, firewall).
    NoServer,
    Settings(String),
}

impl std::fmt::Display for SignInError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SignInError::NoAccount => f.write_str("no Soulseek account yet"),
            SignInError::Rejected => f.write_str("this name is taken and the password is not its own"),
            SignInError::InvalidInput(m) => f.write_str(m),
            SignInError::Daemon(m) => write!(f, "slskd: {m}"),
            SignInError::NoServer => f.write_str("the Soulseek server could not be reached"),
            SignInError::Settings(m) => write!(f, "settings: {m}"),
        }
    }
}

impl std::error::Error for SignInError {}

/// How long slskd may take to open its HTTP port, and then to log in.
const START_TIMEOUT: Duration = Duration::from_secs(60);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(40);
const POLL: Duration = Duration::from_millis(500);

/// slskd's log line when the server refused the name or password (Application.cs).
const REJECTED_LINE: &str = "invalid username or password";

struct Running {
    child: Child,
}

/// slskd owned by this process.
pub struct LocalSlskd {
    data_dir: PathBuf,
    binary: PathBuf,
    settings: Mutex<LocalSettings>,
    running: Mutex<Option<Running>>,
    /// The listen port kept open on the router while slskd runs.
    port_map: Mutex<Option<PortMap>>,
}

impl LocalSlskd {
    /// Reads (or creates) the settings in `data_dir`. `binary` is slskd's
    /// executable (`slskd.exe` on Windows), e.g. from [`crate::install::install_slskd`].
    pub fn open(data_dir: impl Into<PathBuf>, binary: impl Into<PathBuf>) -> Result<Self, SignInError> {
        let data_dir = data_dir.into();
        std::fs::create_dir_all(&data_dir).map_err(|e| SignInError::Settings(e.to_string()))?;
        let mut settings = load_settings(&data_dir.join(SETTINGS_FILE))?;
        let mut changed = false;
        if settings.api_key.len() < 16 {
            settings.api_key = random_token(32);
            changed = true;
        }
        if settings.web_password.len() < 8 {
            settings.web_password = random_token(20);
            changed = true;
        }
        if changed {
            save_settings(&data_dir.join(SETTINGS_FILE), &settings)?;
        }
        Ok(Self {
            data_dir,
            binary: binary.into(),
            settings: Mutex::new(settings),
            running: Mutex::new(None),
            port_map: Mutex::new(None),
        })
    }

    /// Whether the listen port is open on the router (see [`crate::portmap`]).
    pub async fn port_status(&self) -> PortMapState {
        match self.port_map.lock().await.as_ref() {
            Some(m) => m.state(),
            None if !self.settings.lock().await.forward_port => PortMapState::Off,
            None => PortMapState::Pending,
        }
    }

    /// Turns asking the router for the listen port on or off (kept for the next runs).
    pub async fn set_forward_port(&self, on: bool) -> Result<(), SignInError> {
        {
            let mut s = self.settings.lock().await;
            s.forward_port = on;
            save_settings(&self.data_dir.join(SETTINGS_FILE), &s)?;
        }
        if on {
            if self.is_running().await {
                self.open_port().await;
            }
        } else if let Some(m) = self.port_map.lock().await.take() {
            m.release().await;
        }
        Ok(())
    }

    /// Starts keeping the listen port open on the router, in the background
    /// (once: a running mapping for the same port is left as it is).
    async fn open_port(&self) {
        let (on, port) = {
            let s = self.settings.lock().await;
            (s.forward_port, s.listen_port)
        };
        let mut pm = self.port_map.lock().await;
        if !on || pm.as_ref().is_some_and(|m| m.port() == port) {
            return;
        }
        if let Some(old) = pm.take() {
            old.release().await;
        }
        let log = self.data_dir.join(LOG_FILE);
        *pm = Some(PortMap::spawn(port, move |s| log_line(&log, &format!("port {port}: {s}"))));
    }

    pub async fn settings(&self) -> LocalSettings {
        self.settings.lock().await.clone()
    }

    /// The saved account's name; `None`: sign-in is still to be done.
    pub async fn username(&self) -> Option<String> {
        self.settings.lock().await.account.as_ref().map(|a| a.username.clone())
    }

    /// Where downloads land.
    pub async fn downloads_dir(&self) -> PathBuf {
        let s = self.settings.lock().await;
        s.downloads_dir.clone().unwrap_or_else(|| self.data_dir.join("downloads"))
    }

    /// First run, or another account: starts slskd with `username` and
    /// `password` and waits for the server's answer. A free name is
    /// registered by this very login. Saved only if the server took it.
    pub async fn sign_in(&self, username: &str, password: &str) -> Result<TrackFetcher, SignInError> {
        let username = username.trim();
        if username.is_empty() || username.chars().count() > 30 {
            return Err(SignInError::InvalidInput("the name must be 1 to 30 characters"));
        }
        if password.is_empty() || password.chars().count() > 255 {
            return Err(SignInError::InvalidInput("the password must not be empty"));
        }
        let account = Account { username: username.to_string(), password: password.to_string() };
        let fetcher = self.run_with(account.clone()).await?;
        let mut s = self.settings.lock().await;
        s.account = Some(account);
        save_settings(&self.data_dir.join(SETTINGS_FILE), &s)?;
        Ok(fetcher)
    }

    /// Starts slskd with the saved account and its shared folders, logs in
    /// and returns the fetcher. [`SignInError::NoAccount`] until `sign_in` succeeded once.
    pub async fn start(&self) -> Result<TrackFetcher, SignInError> {
        let account = self.settings.lock().await.account.clone().ok_or(SignInError::NoAccount)?;
        self.run_with(account).await
    }

    /// Sets the shared folders (kept for the next runs) and restarts slskd
    /// with them if it runs; slskd indexes them on start.
    pub async fn set_shared_dirs(&self, dirs: Vec<PathBuf>) -> Result<(), SignInError> {
        for d in &dirs {
            if !d.is_dir() {
                return Err(SignInError::Settings(format!("not a folder: {}", d.display())));
            }
        }
        {
            let mut s = self.settings.lock().await;
            // The same folders (in another order, or another case on Windows):
            // nothing to restart slskd for.
            if same_dirs(&s.shared_dirs, &dirs) {
                return Ok(());
            }
            s.shared_dirs = dirs;
            save_settings(&self.data_dir.join(SETTINGS_FILE), &s)?;
        }
        self.restart_if_running().await
    }

    /// Sets the downloads folder (kept for the next runs; `None`: the default).
    pub async fn set_downloads_dir(&self, dir: Option<PathBuf>) -> Result<(), SignInError> {
        {
            let mut s = self.settings.lock().await;
            if same_dirs(s.downloads_dir.as_slice(), dir.as_slice()) {
                return Ok(());
            }
            s.downloads_dir = dir;
            save_settings(&self.data_dir.join(SETTINGS_FILE), &s)?;
        }
        self.restart_if_running().await
    }

    /// Forgets the account and stops slskd.
    pub async fn sign_out(&self) -> Result<(), SignInError> {
        self.stop().await;
        let mut s = self.settings.lock().await;
        s.account = None;
        save_settings(&self.data_dir.join(SETTINGS_FILE), &s)
    }

    pub async fn is_running(&self) -> bool {
        let mut r = self.running.lock().await;
        match r.as_mut() {
            Some(run) => matches!(run.child.try_wait(), Ok(None)),
            None => false,
        }
    }

    /// Stops slskd (downloads in progress resume on the next start) and
    /// closes its port on the router again.
    pub async fn stop(&self) {
        self.stop_daemon().await;
        if let Some(m) = self.port_map.lock().await.take() {
            m.release().await;
        }
    }

    /// Stops slskd only (a restart keeps the port mapping).
    async fn stop_daemon(&self) {
        if let Some(mut run) = self.running.lock().await.take() {
            let _ = run.child.kill().await;
        }
    }

    /// The app is quitting: ends slskd at once, without waiting (the process
    /// exits without dropping its state, so `kill_on_drop` never runs and
    /// slskd would stay on, answering the next run in place of its own).
    pub fn kill_now(&self) {
        if let Ok(mut r) = self.running.try_lock() {
            if let Some(run) = r.as_mut() {
                let _ = run.child.start_kill();
            }
            *r = None;
        }
    }

    /// An slskd of ours left running by an earlier run (the app ended without
    /// stopping it) holds our port: the new one could not open it and the
    /// module would talk to the old one, perhaps another build. Ask it to quit
    /// (our web login), else end it if its executable is in our `bin` folder;
    /// a slskd of the user's own (another folder) is left alone.
    async fn stop_stray(&self, s: &LocalSettings) {
        let log = self.data_dir.join(LOG_FILE);
        let base = format!("http://127.0.0.1:{}", s.http_port);
        let expected = self.binary.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match stop_stray_at(&base, &s.api_key, &s.web_password, STRAY_WAIT).await {
            Stray::None => {}
            Stray::Stopped(v) => log_line(&log, &format!("slskd {v} was left running on port {} by an earlier run: stopped it (starting {expected})", s.http_port)),
            Stray::Left(v) => {
                let bin = self.binary.parent().and_then(|d| d.parent()).map(Path::to_path_buf);
                let killed = match &bin {
                    Some(b) => kill_in_folder(b).await,
                    None => false,
                };
                log_line(
                    &log,
                    &format!(
                        "slskd {v} on port {} did not quit when asked; {}",
                        s.http_port,
                        if killed { "ended the one in the module's folder" } else { "none of ours found to end, going on with it" }
                    ),
                );
            }
        }
    }

    /// Writes a line to the module's log (aura-courier.log).
    pub fn note(&self, line: &str) {
        log_line(&self.data_dir.join(LOG_FILE), line);
    }

    async fn restart_if_running(&self) -> Result<(), SignInError> {
        if !self.is_running().await {
            return Ok(());
        }
        self.start().await.map(|_| ())
    }

    fn fetch_config(&self, s: &LocalSettings) -> FetchConfig {
        FetchConfig::new(format!("http://127.0.0.1:{}", s.http_port)).with_api_key(s.api_key.clone())
    }

    /// (Re)starts slskd as `account` and waits until it is logged in.
    async fn run_with(&self, account: Account) -> Result<TrackFetcher, SignInError> {
        self.stop_daemon().await;
        let s = self.settings.lock().await.clone();
        self.stop_stray(&s).await;
        let app_dir = self.data_dir.join(SLSKD_DIR);
        let downloads = s.downloads_dir.clone().unwrap_or_else(|| self.data_dir.join("downloads"));
        let incomplete = app_dir.join("incomplete");
        for d in [&app_dir, &downloads, &incomplete] {
            std::fs::create_dir_all(d).map_err(|e| SignInError::Settings(format!("{}: {e}", d.display())))?;
        }
        let config = app_dir.join("slskd.yml");
        std::fs::write(&config, slskd_yaml(&s, &account, &downloads, &incomplete))
            .map_err(|e| SignInError::Settings(e.to_string()))?;

        let mut cmd = Command::new(&self.binary);
        cmd.arg("--app-dir")
            .arg(&app_dir)
            .arg("--config")
            .arg(&config)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            // No console window for the daemon.
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| SignInError::Daemon(format!("cannot start {}: {e}", self.binary.display())))?;
        let rejected = Arc::new(AtomicBool::new(false));
        for out in [child.stdout.take().map(|o| Box::new(o) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), child.stderr.take().map(|e| Box::new(e) as _)]
            .into_iter()
            .flatten()
        {
            let flag = rejected.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(out).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if line.to_lowercase().contains(REJECTED_LINE) {
                        flag.store(true, Ordering::SeqCst);
                    }
                }
            });
        }
        *self.running.lock().await = Some(Running { child });
        // The router is asked meanwhile; slskd does not wait for it.
        self.open_port().await;

        let fetcher = TrackFetcher::new(self.fetch_config(&s)).map_err(|e| SignInError::Daemon(e.to_string()))?;
        // The HTTP side first, then the login.
        let started = Instant::now();
        loop {
            if !self.is_running().await {
                return Err(SignInError::Daemon("slskd exited on start (see slskd/logs)".into()));
            }
            match fetcher.server_state().await {
                Ok(_) => break,
                Err(FetchError::Unreachable(_)) if started.elapsed() < START_TIMEOUT => tokio::time::sleep(POLL).await,
                Err(e) => {
                    self.stop().await;
                    return Err(SignInError::Daemon(e.to_string()));
                }
            }
        }
        let login_start = Instant::now();
        loop {
            if rejected.load(Ordering::SeqCst) {
                self.stop().await;
                return Err(SignInError::Rejected);
            }
            let st = fetcher.server_state().await.map_err(|e| SignInError::Daemon(e.to_string()))?;
            if st.is_logged_in {
                return Ok(fetcher);
            }
            if login_start.elapsed() > LOGIN_TIMEOUT {
                // slskd keeps retrying by itself; the caller may try `start` later.
                return Err(SignInError::NoServer);
            }
            tokio::time::sleep(POLL).await;
        }
    }
}

/// Whether two lists name the same folders: order aside, and case aside on
/// Windows, a trailing separator aside.
fn same_dirs(a: &[PathBuf], b: &[PathBuf]) -> bool {
    let key = |l: &[PathBuf]| {
        let mut k: Vec<String> = l
            .iter()
            .map(|p| {
                let s = p.to_string_lossy();
                let s = s.trim_end_matches(['/', '\\']);
                if cfg!(windows) { s.replace('/', "\\").to_lowercase() } else { s.to_string() }
            })
            .collect();
        k.sort();
        k.dedup();
        k
    };
    key(a) == key(b)
}

/// How long a stray slskd may take to quit when asked.
const STRAY_WAIT: Duration = Duration::from_secs(15);

/// What [`stop_stray_at`] found on the port.
#[derive(Debug, PartialEq, Eq)]
enum Stray {
    /// Nothing answers there.
    None,
    /// An slskd (its version) answered and quit when asked.
    Stopped(String),
    /// An slskd (its version, `?` if unknown) answered and is still there.
    Left(String),
}

/// Asks an slskd answering at `base` with our API key to quit (slskd's
/// shutdown wants a web login: user `aura`, our password) and waits up to
/// `wait` for it to be gone.
async fn stop_stray_at(base: &str, api_key: &str, web_password: &str, wait: Duration) -> Stray {
    // No kept connections: one kept open would keep answering after it quit.
    let Ok(http) = reqwest::Client::builder().timeout(Duration::from_secs(3)).pool_max_idle_per_host(0).build() else {
        return Stray::None;
    };
    let client = &http;
    let answers = move || async move {
        client.get(format!("{base}/api/v0/application")).header("X-API-Key", api_key).send().await.ok()
    };
    let Some(r) = answers().await else { return Stray::None };
    let version = r
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|v| v.pointer("/version/full").and_then(|f| f.as_str()).map(str::to_string))
        .unwrap_or_else(|| "?".into());
    let token = async {
        let t: serde_json::Value = http
            .post(format!("{base}/api/v0/session"))
            .json(&serde_json::json!({ "username": "aura", "password": web_password }))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .await
            .ok()?;
        t.get("token").and_then(|t| t.as_str()).map(str::to_string)
    }
    .await;
    if let Some(token) = token {
        let _ = http.delete(format!("{base}/api/v0/application")).bearer_auth(token).send().await;
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if answers().await.is_none() {
                return Stray::Stopped(version);
            }
            tokio::time::sleep(POLL).await;
        }
    }
    Stray::Left(version)
}

/// Ends every slskd whose executable lies under `folder` (the module's `bin`).
/// Whether one was found.
async fn kill_in_folder(folder: &Path) -> bool {
    let dir = folder.to_string_lossy().into_owned();
    #[cfg(windows)]
    let out = {
        let script = format!(
            "$d='{}'; $p = Get-CimInstance Win32_Process -Filter \"Name='slskd.exe'\" | Where-Object {{ $_.ExecutablePath -and $_.ExecutablePath.StartsWith($d, [StringComparison]::OrdinalIgnoreCase) }}; $p | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}; if ($p) {{ 'yes' }}",
            dir.replace('\'', "''")
        );
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c.output().await
    };
    #[cfg(not(windows))]
    let out = Command::new("pkill").args(["-f", &format!("{dir}/slskd-")]).output().await;
    match out {
        #[cfg(windows)]
        Ok(o) => String::from_utf8_lossy(&o.stdout).contains("yes"),
        #[cfg(not(windows))]
        Ok(o) => o.status.success(),
        Err(_) => false,
    }
}

fn load_settings(path: &Path) -> Result<LocalSettings, SignInError> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| SignInError::Settings(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(LocalSettings::default()),
        Err(e) => Err(SignInError::Settings(e.to_string())),
    }
}

fn save_settings(path: &Path, s: &LocalSettings) -> Result<(), SignInError> {
    let json = serde_json::to_vec_pretty(s).map_err(|e| SignInError::Settings(e.to_string()))?;
    // Whole file or nothing: write aside, then replace.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| SignInError::Settings(e.to_string()))?;
    std::fs::rename(&tmp, path).map_err(|e| SignInError::Settings(e.to_string()))
}

/// Appends a dated line to the module's log (and stderr); a log past
/// [`LOG_MAX_BYTES`] is started over.
fn log_line(path: &Path, line: &str) {
    use std::io::Write;
    eprintln!("[courier] {line}");
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_MAX_BYTES) {
        let _ = std::fs::remove_file(path);
    }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {line}", utc_stamp(secs));
    }
}

/// `YYYY-MM-DD HH:MM:SSZ` of a Unix time.
fn utc_stamp(secs: u64) -> String {
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// A random token of `len` letters and digits.
fn random_token(len: usize) -> String {
    use rand::Rng;
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut rng = rand::thread_rng();
    (0..len).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect()
}

/// A YAML single-quoted scalar (the only escape is `''`).
fn yq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// slskd's config for this run: local HTTP only, our API key, the account,
/// the folders.
pub(crate) fn slskd_yaml(s: &LocalSettings, account: &Account, downloads: &Path, incomplete: &Path) -> String {
    let mut y = String::new();
    y.push_str("# Written by the player (aura-courier) at every start; edits here are lost.\n");
    y.push_str("remote_configuration: false\n");
    y.push_str("flags:\n  no_logo: true\n  no_version_check: true\n");
    y.push_str(&format!("directories:\n  downloads: {}\n  incomplete: {}\n", yq(&downloads.to_string_lossy()), yq(&incomplete.to_string_lossy())));
    y.push_str("shares:\n  directories:");
    if s.shared_dirs.is_empty() {
        y.push_str(" []\n");
    } else {
        y.push('\n');
        for d in &s.shared_dirs {
            y.push_str(&format!("    - {}\n", yq(&d.to_string_lossy())));
        }
    }
    y.push_str(&format!(
        "web:\n  port: {}\n  ip_address: 127.0.0.1\n  https:\n    disabled: true\n  authentication:\n    disabled: false\n    username: aura\n    password: {}\n    api_keys:\n      aura:\n        key: {}\n        role: administrator\n        cidr: 127.0.0.1/32,::1/128\n",
        s.http_port,
        yq(&s.web_password),
        yq(&s.api_key)
    ));
    y.push_str(&format!(
        "transfers:\n  upload:\n    slots: {UPLOAD_SLOTS}\n    speed_limit: {UPLOAD_SPEED_LIMIT_KIB}\n  download:\n    slots: {DOWNLOAD_SLOTS}\n    speed_limit: {DOWNLOAD_SPEED_LIMIT_KIB}\n"
    ));
    y.push_str(&format!(
        // No children in the distributed network (Anton 11.12): we take others'
        // searches from our parent and answer them, but pass none on, so no
        // peers hang on us for it; a home router's table of connections hung.
        // A peer's idle link closes after 5 s, not 15: each search brings in
        // every peer holding a match, and they were all kept open together.
        "soulseek:\n  username: {}\n  password: {}\n  listen_port: {}\n  distributed_network:\n    disable_children: true\n  connection:\n    timeout:\n      inactivity: 5000\n",
        yq(&account.username),
        yq(&account.password),
        s.listen_port
    ));
    y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_quotes_and_lists() {
        let s = LocalSettings {
            shared_dirs: vec![PathBuf::from(r"D:\Music"), PathBuf::from("/home/a/It's mine")],
            api_key: "k".repeat(32),
            web_password: "w".repeat(20),
            ..LocalSettings::default()
        };
        let a = Account { username: "Anton".into(), password: "p'ss: #1".into() };
        let y = slskd_yaml(&s, &a, Path::new("/dl"), Path::new("/inc"));
        assert!(y.contains("    - 'D:\\Music'\n"));
        assert!(y.contains("    - '/home/a/It''s mine'\n"));
        assert!(y.contains("  password: 'p''ss: #1'\n"));
        assert!(y.contains("  ip_address: 127.0.0.1\n"));
        assert!(y.contains("  listen_port: 50300\n  distributed_network:\n    disable_children: true\n  connection:\n    timeout:\n      inactivity: 5000\n"));
        // No cap on downloads; uploads kept on.
        assert!(y.contains("  download:\n    slots: 2147483647\n    speed_limit: 2147483647\n"));
        assert!(y.contains(&format!("  upload:\n    slots: {UPLOAD_SLOTS}\n")));
    }

    #[test]
    fn log_stamp() {
        assert_eq!(utc_stamp(0), "1970-01-01 00:00:00Z");
        assert_eq!(utc_stamp(1_796_774_400 + 3_661), "2026-12-09 01:01:01Z");
        assert!(LocalSettings::default().forward_port);
        // Settings saved before the option existed turn it on.
        let old: LocalSettings = serde_json::from_str(r#"{"listen_port":50300}"#).unwrap();
        assert!(old.forward_port);
    }

    #[test]
    fn yaml_without_shares() {
        let y = slskd_yaml(&LocalSettings::default(), &Account { username: "a".into(), password: "b".into() }, Path::new("d"), Path::new("i"));
        assert!(y.contains("shares:\n  directories: []\n"));
    }

    #[test]
    fn settings_round_trip_and_secrets() {
        let dir = std::env::temp_dir().join(format!("aura-courier-test-{}", random_token(8)));
        let l = LocalSlskd::open(&dir, "slskd").unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let s = rt.block_on(l.settings());
        assert_eq!(s.api_key.len(), 32);
        assert!(s.account.is_none());
        // Same key on the next open.
        let again = LocalSlskd::open(&dir, "slskd").unwrap();
        assert_eq!(rt.block_on(again.settings()).api_key, s.api_key);
        assert!(!format!("{:?}", Account { username: "u".into(), password: "secret".into() }).contains("secret"));
        assert!(matches!(rt.block_on(l.start()), Err(SignInError::NoAccount)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sign_in_checks_input_first() {
        let dir = std::env::temp_dir().join(format!("aura-courier-test-{}", random_token(8)));
        let l = LocalSlskd::open(&dir, "no-such-slskd").unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert!(matches!(rt.block_on(l.sign_in("  ", "x")), Err(SignInError::InvalidInput(_))));
        assert!(matches!(rt.block_on(l.sign_in("me", "")), Err(SignInError::InvalidInput(_))));
        assert!(matches!(rt.block_on(l.sign_in("me", "pw")), Err(SignInError::Daemon(_))));
        assert!(rt.block_on(l.username()).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_same_folders_in_another_order_are_no_change() {
        let p = |s: &str| PathBuf::from(s);
        assert!(same_dirs(&[p("D:/Music"), p("E:/Hi-Res")], &[p("E:/Hi-Res/"), p("D:/Music")]));
        assert!(same_dirs(&[], &[]));
        assert!(!same_dirs(&[p("D:/Music")], &[]));
        assert!(!same_dirs(&[p("D:/Music")], &[p("D:/Music/Jazz")]));
        assert_eq!(same_dirs(&[p("D:/Music")], &[p("d:/music")]), cfg!(windows));
    }

    #[tokio::test]
    async fn an_slskd_left_running_is_asked_to_quit() {
        use axum::http::StatusCode;
        use axum::routing::{get, post};
        use axum::{Json, Router};
        use serde_json::{json, Value};
        let (quit, quitting) = tokio::sync::oneshot::channel::<()>();
        let quit = Arc::new(std::sync::Mutex::new(Some(quit)));
        let app = Router::new()
            .route(
                "/api/v0/application",
                get(|| async { Json(json!({ "version": { "full": "0.26.2.0 (0.26.2.0+abc)" } })) }).delete(move || {
                    let quit = quit.clone();
                    async move {
                        if let Some(q) = quit.lock().unwrap().take() {
                            let _ = q.send(());
                        }
                        StatusCode::NO_CONTENT
                    }
                }),
            )
            .route(
                "/api/v0/session",
                post(|Json(b): Json<Value>| async move {
                    if b["username"] == "aura" && b["password"] == "pw" {
                        Ok(Json(json!({ "token": "t" })))
                    } else {
                        Err(StatusCode::UNAUTHORIZED)
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = quitting.await;
                })
                .await
                .unwrap();
        });
        let full = "0.26.2.0 (0.26.2.0+abc)".to_string();
        // Not our password: not ours to stop.
        assert_eq!(stop_stray_at(&base, "k", "other", Duration::from_secs(1)).await, Stray::Left(full.clone()));
        assert_eq!(stop_stray_at(&base, "k", "pw", Duration::from_secs(5)).await, Stray::Stopped(full));
        assert_eq!(stop_stray_at(&base, "k", "pw", Duration::from_secs(1)).await, Stray::None);
    }
}
