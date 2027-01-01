//! The process's scheduling priority: the player above the other programs.
//!
//! Windows: HIGH_PRIORITY_CLASS for this process and, in the app, for the
//! WebView2 processes its windows draw in. The threads inside keep their
//! places relative to one another (the background pools below the window,
//! the render pools above it, the output thread under MMCSS "Pro Audio" over
//! all of them), only now every one of them is above the other programs.
//! Linux, macOS: a nice of −10 where the system allows it (root,
//! CAP_SYS_NICE or RLIMIT_NICE); refused, the process stays as it was.
//!
//! `AURA_PROCESS_PRIORITY`: `high` (the default), `above` (above normal),
//! `normal` (left as the system started it).

use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Normal,
    Above,
    High,
}

/// `AURA_PROCESS_PRIORITY`'s value as a level (unset or unknown: high).
fn level_from(v: Option<&str>) -> Level {
    match v.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("normal" | "off" | "0") => Level::Normal,
        Some("above" | "above_normal" | "abovenormal") => Level::Above,
        _ => Level::High,
    }
}

static LEVEL: OnceLock<Level> = OnceLock::new();
static OUTCOME: OnceLock<String> = OnceLock::new();

/// Raise this process. First thing in `main`, before any thread starts: on
/// Linux the nice value is the calling thread's, and the threads started
/// after it inherit it. The outcome goes to the log with `log_outcome`, once
/// there is one.
pub fn raise() {
    let level = *LEVEL.get_or_init(|| level_from(std::env::var("AURA_PROCESS_PRIORITY").ok().as_deref()));
    let _ = OUTCOME.set(apply(level));
}

/// The level `raise` applied (normal before it ran).
pub fn level() -> Level {
    LEVEL.get().copied().unwrap_or(Level::Normal)
}

/// What `raise` did, in the log.
pub fn log_outcome() {
    if let Some(o) = OUTCOME.get() {
        crate::aelog!("[PRIORITY] process: {o}");
    }
}

#[cfg(windows)]
fn class_of(level: Level) -> Option<u32> {
    use winapi::um::winbase::{ABOVE_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS};
    match level {
        Level::Normal => None,
        Level::Above => Some(ABOVE_NORMAL_PRIORITY_CLASS),
        Level::High => Some(HIGH_PRIORITY_CLASS),
    }
}

#[cfg(windows)]
fn class_name(class: u32) -> &'static str {
    use winapi::um::winbase::*;
    match class {
        HIGH_PRIORITY_CLASS => "high",
        ABOVE_NORMAL_PRIORITY_CLASS => "above normal",
        NORMAL_PRIORITY_CLASS => "normal",
        BELOW_NORMAL_PRIORITY_CLASS => "below normal",
        IDLE_PRIORITY_CLASS => "idle",
        REALTIME_PRIORITY_CLASS => "realtime",
        _ => "unknown",
    }
}

/// Sets process `h` to `class`; answers what it is now.
#[cfg(windows)]
fn set_class(h: winapi::um::winnt::HANDLE, class: u32) -> String {
    use winapi::um::errhandlingapi::GetLastError;
    use winapi::um::processthreadsapi::{GetPriorityClass, SetPriorityClass};
    // SAFETY: `h` is a process handle the caller holds open.
    unsafe {
        if SetPriorityClass(h, class) == 0 {
            let e = GetLastError();
            format!("{} refused (error {e}), stays {}", class_name(class), class_name(GetPriorityClass(h)))
        } else {
            class_name(GetPriorityClass(h)).to_string()
        }
    }
}

#[cfg(windows)]
fn apply(level: Level) -> String {
    let Some(class) = class_of(level) else { return "normal (AURA_PROCESS_PRIORITY)".into() };
    // SAFETY: no arguments; the pseudo handle of this process.
    set_class(unsafe { winapi::um::processthreadsapi::GetCurrentProcess() }, class)
}

#[cfg(unix)]
fn apply(level: Level) -> String {
    let nice = match level {
        Level::Normal => return "normal (AURA_PROCESS_PRIORITY)".into(),
        Level::Above => -5,
        Level::High => -10,
    };
    // SAFETY: who = 0 is the calling thread (Linux) or process (macOS).
    if unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, nice) } == 0 {
        format!("nice {nice}")
    } else {
        format!("nice {nice} refused ({}), stays as it was", std::io::Error::last_os_error())
    }
}

#[cfg(not(any(windows, unix)))]
fn apply(_level: Level) -> String {
    "left as it was (nothing for this system)".into()
}

/// The app's WebView2 processes in this process's class, as they come up:
/// looked for every 5 s for the first minute, every 15 s after (the studio
/// and the analyzer open their windows later, a renderer can restart).
/// Without them the window would draw below the engine's own background
/// pools whenever those keep every core busy.
pub fn follow_webviews() {
    #[cfg(windows)]
    {
        let Some(class) = class_of(level()) else { return };
        let _ = std::thread::Builder::new().name("priority-webviews".into()).spawn(move || {
            use winapi::um::handleapi::CloseHandle;
            use winapi::um::processthreadsapi::{GetCurrentProcessId, OpenProcess};
            use winapi::um::winnt::{PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION};
            let mut done = std::collections::HashSet::new();
            // SAFETY: no arguments.
            let me = unsafe { GetCurrentProcessId() };
            for round in 0u32.. {
                let alive = crate::gpu_sched::win::descendants(me);
                done.retain(|pid| alive.iter().any(|(p, _)| p == pid));
                for (pid, name) in alive {
                    if !name.to_ascii_lowercase().starts_with("msedgewebview2") || !done.insert(pid) {
                        continue;
                    }
                    // SAFETY: the handle is checked and closed here.
                    let r = unsafe {
                        let h = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                        if h.is_null() {
                            "OpenProcess failed".to_string()
                        } else {
                            let r = set_class(h, class);
                            CloseHandle(h);
                            r
                        }
                    };
                    crate::aelog!("[PRIORITY] {name} {pid}: {r}");
                }
                std::thread::sleep(std::time::Duration::from_secs(if round < 12 { 5 } else { 15 }));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_reads_from_the_variable() {
        assert_eq!(level_from(None), Level::High);
        assert_eq!(level_from(Some("high")), Level::High);
        assert_eq!(level_from(Some(" Normal ")), Level::Normal);
        assert_eq!(level_from(Some("off")), Level::Normal);
        assert_eq!(level_from(Some("above")), Level::Above);
        assert_eq!(level_from(Some("nonsense")), Level::High);
    }
}
