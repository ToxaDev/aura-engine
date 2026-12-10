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
}

impl GiveUp {
    pub fn reason(self) -> &'static str {
        match self {
            GiveUp::Queued => "kept in the peer's queue",
            GiveUp::DeepQueue => "far back in the peer's queue",
            GiveUp::Stalled => "the peer stopped sending",
            GiveUp::Slow => "the peer sends too slowly",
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
    }

    /// Whether to give this transfer up now.
    pub fn verdict(&self, now: Instant) -> Option<GiveUp> {
        let in_state = now.saturating_duration_since(self.state_since);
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
        }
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
}
