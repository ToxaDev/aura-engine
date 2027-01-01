//! When to give up on a peer and take the next copy.
//!
//! A Soulseek transfer can sit in a peer's queue for hours, or crawl at a few
//! KB/s, while other peers have the same file and a free line. [`TransferWatch`]
//! follows one transfer from its [`DownloadStatus`] samples and says when it
//! is worth cancelling it for the next candidate. Pure logic: the caller
//! samples (e.g. every 500 ms) and cancels.

use std::time::{Duration, Instant};

use crate::{DownloadState, DownloadStatus};

/// Waiting in the peer's queue this long: the next peer.
pub const QUEUED_PATIENCE: Duration = Duration::from_secs(20);
/// A place in the peer's queue at least this far back…
pub const DEEP_QUEUE_PLACE: i64 = 10;
/// …is given only this long.
pub const DEEP_QUEUE_PATIENCE: Duration = Duration::from_secs(6);
/// No new byte this long while sending: the next peer.
pub const STALL_PATIENCE: Duration = Duration::from_secs(30);
/// The speed is judged only after the transfer has run this long (TCP and the
/// peer's own pacing need a moment).
pub const SPEED_RAMP_UP: Duration = Duration::from_secs(15);
/// Bytes per second below which a transfer counts as slow…
pub const SLOW_SPEED_BPS: f64 = 100.0 * 1024.0;
/// …and is given up only while the rest would take longer than this at that speed…
pub const SLOW_REST_LIMIT: Duration = Duration::from_secs(90);
/// …and less than this share of the file has arrived (a nearly finished file is kept).
pub const SLOW_MAX_DONE: f64 = 0.5;

// The last copy left (no other peer to go to: [`TransferWatch::verdict_alone`])
// is given much more time, but not for ever: slskd can keep a failed peer in
// its own queue between retries, and a transfer never seen to end leaves the
// track hanging as "Queued".

/// The last copy, held in slskd's own queue (its retries of a peer it cannot reach) this long: given up.
pub const ALONE_LOCAL_PATIENCE: Duration = Duration::from_secs(90);
/// The last copy, waiting in the peer's queue this long: given up.
pub const ALONE_QUEUE_PATIENCE: Duration = Duration::from_secs(10 * 60);
/// The last copy, no new byte this long while sending: given up.
pub const ALONE_STALL_PATIENCE: Duration = Duration::from_secs(2 * 60);

/// Why a transfer is not worth waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GiveUp {
    /// In the peer's queue too long.
    Queued,
    /// Far back in the peer's queue.
    DeepQueue,
    /// Sending, but no byte came for a while.
    Stalled,
    /// Sending too slowly for what is left.
    Slow,
    /// slskd could not connect to the peer and is trying again.
    Unreachable,
    /// Held in slskd's own queue (retries of a peer it cannot reach) too long.
    Stuck,
}

impl GiveUp {
    pub fn reason(self) -> &'static str {
        match self {
            GiveUp::Queued => "kept in the peer's queue",
            GiveUp::DeepQueue => "far back in the peer's queue",
            GiveUp::Stalled => "the peer stopped sending",
            GiveUp::Slow => "the peer sends too slowly",
            GiveUp::Unreachable => "the peer cannot be reached",
            GiveUp::Stuck => "the transfer does not start",
        }
    }
}

/// One transfer's clock.
#[derive(Debug, Clone)]
pub struct TransferWatch {
    state: DownloadState,
    state_since: Instant,
    bytes: u64,
    last_byte_at: Instant,
    sending_since: Option<Instant>,
    bytes_at_send_start: u64,
    size: u64,
    place_in_queue: Option<i64>,
    /// In slskd's own queue (`Queued, Locally`, `Requested`), not the peer's.
    local: bool,
    /// slskd is trying the peer again after a failed attempt.
    retrying: bool,
}

impl TransferWatch {
    pub fn new(now: Instant) -> Self {
        Self {
            state: DownloadState::Queued,
            state_since: now,
            bytes: 0,
            last_byte_at: now,
            sending_since: None,
            bytes_at_send_start: 0,
            size: 0,
            place_in_queue: None,
            local: false,
            retrying: false,
        }
    }

    pub fn state(&self) -> DownloadState {
        self.state
    }

    /// How long the transfer has been in its present state.
    pub fn in_state(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.state_since)
    }

    /// Takes a new sample.
    pub fn observe(&mut self, s: &DownloadStatus, now: Instant) {
        if s.state != self.state {
            self.state = s.state;
            self.state_since = now;
            if s.state == DownloadState::InProgress {
                self.sending_since = Some(now);
                self.bytes_at_send_start = s.bytes;
                self.last_byte_at = now;
            }
        }
        if s.bytes > self.bytes {
            self.last_byte_at = now;
        }
        self.bytes = s.bytes;
        self.size = s.size;
        self.place_in_queue = s.place_in_queue;
        self.local = is_local(&s.raw_state);
        self.retrying = s.retrying;
    }

    /// Whether to give this transfer up now for another copy.
    pub fn verdict(&self, now: Instant) -> Option<GiveUp> {
        let in_state = now.saturating_duration_since(self.state_since);
        // A peer slskd could not reach: another copy rather than its retries
        // (a transfer that broke off after some bytes is let resume).
        if self.retrying && self.bytes == 0 && !self.state.is_finished() {
            return Some(GiveUp::Unreachable);
        }
        match self.state {
            DownloadState::Queued => {
                if self.place_in_queue.is_some_and(|p| p >= DEEP_QUEUE_PLACE) && in_state >= DEEP_QUEUE_PATIENCE {
                    Some(GiveUp::DeepQueue)
                } else if in_state >= QUEUED_PATIENCE {
                    Some(GiveUp::Queued)
                } else {
                    None
                }
            }
            DownloadState::InProgress => {
                if now.saturating_duration_since(self.last_byte_at) >= STALL_PATIENCE {
                    return Some(GiveUp::Stalled);
                }
                let sending = now.saturating_duration_since(self.sending_since?);
                if sending < SPEED_RAMP_UP || self.size == 0 {
                    return None;
                }
                let got = self.bytes.saturating_sub(self.bytes_at_send_start) as f64;
                let speed = got / sending.as_secs_f64();
                let done = self.bytes as f64 / self.size as f64;
                let rest_secs = self.size.saturating_sub(self.bytes) as f64 / speed.max(1.0);
                (speed < SLOW_SPEED_BPS && done < SLOW_MAX_DONE && rest_secs > SLOW_REST_LIMIT.as_secs_f64())
                    .then_some(GiveUp::Slow)
            }
            _ => None,
        }
    }

    /// Whether to give up the last copy (no other peer left): only a
    /// transfer that does not move for long, so the track ends as failed
    /// (and can be asked for again) instead of waiting for ever.
    pub fn verdict_alone(&self, now: Instant) -> Option<GiveUp> {
        let in_state = now.saturating_duration_since(self.state_since);
        match self.state {
            DownloadState::Queued if self.local && in_state >= ALONE_LOCAL_PATIENCE => Some(GiveUp::Stuck),
            DownloadState::Queued if !self.local && in_state >= ALONE_QUEUE_PATIENCE => Some(GiveUp::Queued),
            DownloadState::InProgress if now.saturating_duration_since(self.last_byte_at) >= ALONE_STALL_PATIENCE => {
                Some(GiveUp::Stalled)
            }
            _ => None,
        }
    }
}

/// slskd's own queue rather than the peer's: `Queued, Locally`, `Requested`.
fn is_local(raw_state: &str) -> bool {
    raw_state.split(',').any(|p| {
        let p = p.trim();
        p.eq_ignore_ascii_case("Locally") || p.eq_ignore_ascii_case("Requested")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(state: DownloadState, bytes: u64, size: u64, place: Option<i64>) -> DownloadStatus {
        DownloadStatus {
            state,
            bytes,
            size,
            percent: 0.0,
            speed: 0.0,
            place_in_queue: place,
            raw_state: String::new(),
            error: None,
            attempts: 1,
            retrying: false,
        }
    }

    fn raw(mut s: DownloadStatus, raw_state: &str) -> DownloadStatus {
        s.raw_state = raw_state.into();
        s
    }

    const MB: u64 = 1024 * 1024;

    #[test]
    fn a_queue_gets_its_patience_and_a_deep_one_less() {
        let t0 = Instant::now();
        let mut w = TransferWatch::new(t0);
        w.observe(&st(DownloadState::Queued, 0, 30 * MB, Some(2)), t0);
        assert_eq!(w.verdict(t0 + Duration::from_secs(19)), None);
        assert_eq!(w.verdict(t0 + QUEUED_PATIENCE), Some(GiveUp::Queued));
        let mut deep = TransferWatch::new(t0);
        deep.observe(&st(DownloadState::Queued, 0, 30 * MB, Some(40)), t0);
        assert_eq!(deep.verdict(t0 + Duration::from_secs(3)), None);
        assert_eq!(deep.verdict(t0 + DEEP_QUEUE_PATIENCE), Some(GiveUp::DeepQueue));
    }

    #[test]
    fn a_slow_line_is_left_after_the_ramp_up() {
        let t0 = Instant::now();
        let mut w = TransferWatch::new(t0);
        w.observe(&st(DownloadState::InProgress, 0, 40 * MB, None), t0);
        // 20 KB/s: slow, but judged only after the ramp-up.
        let t = t0 + Duration::from_secs(10);
        w.observe(&st(DownloadState::InProgress, 200 * 1024, 40 * MB, None), t);
        assert_eq!(w.verdict(t), None);
        let t = t0 + SPEED_RAMP_UP;
        w.observe(&st(DownloadState::InProgress, 300 * 1024, 40 * MB, None), t);
        assert_eq!(w.verdict(t), Some(GiveUp::Slow));
    }

    #[test]
    fn a_fast_or_nearly_done_transfer_is_kept() {
        let t0 = Instant::now();
        let mut fast = TransferWatch::new(t0);
        fast.observe(&st(DownloadState::InProgress, 0, 40 * MB, None), t0);
        let t = t0 + Duration::from_secs(20);
        fast.observe(&st(DownloadState::InProgress, 20 * MB, 40 * MB, None), t);
        assert_eq!(fast.verdict(t), None);
        // Slow, but most of it is here.
        let mut late = TransferWatch::new(t0);
        late.observe(&st(DownloadState::InProgress, 30 * MB, 40 * MB, None), t0);
        let t = t0 + Duration::from_secs(20);
        late.observe(&st(DownloadState::InProgress, 30 * MB + 400 * 1024, 40 * MB, None), t);
        assert_eq!(late.verdict(t), None);
        // A small file at a low speed ends soon anyway.
        let mut small = TransferWatch::new(t0);
        small.observe(&st(DownloadState::InProgress, 0, 3 * MB, None), t0);
        let t = t0 + Duration::from_secs(20);
        small.observe(&st(DownloadState::InProgress, 1200 * 1024, 3 * MB, None), t);
        assert_eq!(small.verdict(t), None);
    }

    #[test]
    fn no_byte_for_a_while_is_a_stall() {
        let t0 = Instant::now();
        let mut w = TransferWatch::new(t0);
        w.observe(&st(DownloadState::InProgress, 5 * MB, 10 * MB, None), t0);
        let t = t0 + Duration::from_secs(29);
        w.observe(&st(DownloadState::InProgress, 5 * MB, 10 * MB, None), t);
        assert_ne!(w.verdict(t), Some(GiveUp::Stalled));
        assert_eq!(w.verdict(t0 + STALL_PATIENCE), Some(GiveUp::Stalled));
    }

    #[test]
    fn finished_is_never_given_up() {
        let t0 = Instant::now();
        let mut w = TransferWatch::new(t0);
        w.observe(&st(DownloadState::Succeeded, 1, 1, None), t0);
        assert_eq!(w.verdict(t0 + Duration::from_secs(3600)), None);
    }

    #[test]
    fn a_peer_slskd_tries_again_is_left_at_once() {
        let t0 = Instant::now();
        let mut w = TransferWatch::new(t0);
        w.observe(&raw(st(DownloadState::InProgress, 0, 30 * MB, None), "Initializing"), t0);
        assert_eq!(w.verdict(t0 + Duration::from_secs(1)), None);
        // slskd's attempt #2 after "Failed to establish a transfer connection".
        let mut again = raw(st(DownloadState::Queued, 0, 30 * MB, None), "Queued, Locally");
        again.attempts = 2;
        again.retrying = true;
        let t = t0 + Duration::from_secs(3);
        w.observe(&again, t);
        assert_eq!(w.verdict(t), Some(GiveUp::Unreachable));
        // One that broke off after some bytes is let resume.
        let mut resumed = TransferWatch::new(t0);
        let mut part = raw(st(DownloadState::Queued, 5 * MB, 30 * MB, None), "Queued, Locally");
        part.retrying = true;
        resumed.observe(&part, t0);
        assert_eq!(resumed.verdict(t0 + Duration::from_secs(1)), None);
    }

    #[test]
    fn the_last_copy_waits_long_but_not_for_ever() {
        let t0 = Instant::now();
        // slskd retrying a peer it cannot reach (the Not Afraid case): no other
        // copy, so it is waited for, but a transfer stuck there ends.
        let mut local = TransferWatch::new(t0);
        local.observe(&raw(st(DownloadState::Queued, 0, 30 * MB, None), "Queued, Locally"), t0);
        assert_eq!(local.verdict_alone(t0 + Duration::from_secs(60)), None);
        assert_eq!(local.verdict_alone(t0 + ALONE_LOCAL_PATIENCE), Some(GiveUp::Stuck));
        // The peer's own queue: much longer.
        let mut remote = TransferWatch::new(t0);
        remote.observe(&raw(st(DownloadState::Queued, 0, 30 * MB, Some(3)), "Queued, Remotely"), t0);
        assert_eq!(remote.verdict_alone(t0 + ALONE_LOCAL_PATIENCE), None);
        assert_eq!(remote.verdict_alone(t0 + ALONE_QUEUE_PATIENCE), Some(GiveUp::Queued));
        // Sending, then silent.
        let mut silent = TransferWatch::new(t0);
        silent.observe(&raw(st(DownloadState::InProgress, MB, 30 * MB, None), "InProgress"), t0);
        assert_eq!(silent.verdict_alone(t0 + STALL_PATIENCE), None);
        assert_eq!(silent.verdict_alone(t0 + ALONE_STALL_PATIENCE), Some(GiveUp::Stalled));
        // A slow line is the last one: kept.
        let mut slow = TransferWatch::new(t0);
        slow.observe(&raw(st(DownloadState::InProgress, 0, 40 * MB, None), "InProgress"), t0);
        let t = t0 + SPEED_RAMP_UP;
        slow.observe(&raw(st(DownloadState::InProgress, 300 * 1024, 40 * MB, None), "InProgress"), t);
        assert_eq!(slow.verdict_alone(t), None);
        // Finished: never.
        let mut done = TransferWatch::new(t0);
        done.observe(&st(DownloadState::Failed, 0, 1, None), t0);
        assert_eq!(done.verdict_alone(t0 + Duration::from_secs(3600)), None);
    }
}
