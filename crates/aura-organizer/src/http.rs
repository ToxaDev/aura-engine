//! What the organizer asks of the network: a GET through the engine's own
//! client, a pace per service and the reason a call failed.

use std::sync::Mutex;
use std::time::{Duration, Instant};

pub trait Http: Send + Sync {
    /// GET `url` with `user_agent`; the status and the body.
    fn get(&self, url: &str, user_agent: &str) -> Result<(u16, Vec<u8>), String>;
}

/// No more than one call per `every` (MusicBrainz 1 s, AcoustID 1/3 s): a
/// caller waits its turn.
pub struct Pace {
    every: Duration,
    next: Mutex<Instant>,
}

impl Pace {
    pub fn new(every: Duration) -> Pace {
        Pace { every, next: Mutex::new(Instant::now()) }
    }
    /// The time to wait before the call may go (and books its slot).
    pub fn book(&self, now: Instant) -> Duration {
        let mut n = self.next.lock().unwrap();
        let at = (*n).max(now);
        *n = at + self.every;
        at - now
    }
    pub fn wait(&self) {
        let d = self.book(Instant::now());
        if !d.is_zero() {
            std::thread::sleep(d);
        }
    }
    /// A 503 says slow down: the next call waits a while longer.
    pub fn back_off(&self, by: Duration) {
        let mut n = self.next.lock().unwrap();
        *n = (*n).max(Instant::now()) + by;
    }
}

/// The longest wait between two tries of a busy service.
const MOST_WAIT: Duration = Duration::from_secs(30);

/// GET with the pace, retried on 503 / 429 and on a failed connection with
/// growing back-off (2, 4, 8, 16, 30, 30 s: up to 7 tries, about 1.5 min);
/// other statuses come back as they are. Still busy after that: an error
/// that says "busy" (the caller waits longer and goes on).
pub fn paced_get(http: &dyn Http, pace: &Pace, url: &str, ua: &str) -> Result<(u16, Vec<u8>), String> {
    let mut wait = Duration::from_secs(2);
    let mut last = String::new();
    for _ in 0..7 {
        pace.wait();
        match http.get(url, ua) {
            Ok((status, _)) if status == 503 || status == 429 || status == 502 || status == 504 => last = format!("HTTP {status}"),
            Ok(r) => return Ok(r),
            Err(e) => last = e,
        }
        pace.back_off(wait);
        wait = (wait * 2).min(MOST_WAIT);
    }
    Err(format!("the service is busy ({last})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_spaced() {
        let p = Pace::new(Duration::from_millis(1000));
        let t = Instant::now();
        assert_eq!(p.book(t), Duration::ZERO);
        assert_eq!(p.book(t), Duration::from_millis(1000));
        assert_eq!(p.book(t + Duration::from_millis(500)), Duration::from_millis(1500));
        // A caller long after the last slot goes at once.
        assert_eq!(p.book(t + Duration::from_secs(10)), Duration::ZERO);
    }

    struct Busy(Mutex<u32>);
    impl Http for Busy {
        fn get(&self, _: &str, _: &str) -> Result<(u16, Vec<u8>), String> {
            let mut n = self.0.lock().unwrap();
            *n += 1;
            Ok(if *n < 2 { (503, vec![]) } else { (200, b"{}".to_vec()) })
        }
    }

    #[test]
    fn a_busy_answer_is_tried_again() {
        let h = Busy(Mutex::new(0));
        let p = Pace::new(Duration::from_millis(1));
        // back_off makes the retry wait 2 s; acceptable in a test.
        let r = paced_get(&h, &p, "u", "ua").unwrap();
        assert_eq!(r.0, 200);
    }
}
