//! Who may control a display for a while. One application holds a display at a
//! time; its lease ends when it is released, runs out, or is taken over.

use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const MIN_DURATION: Duration = Duration::from_secs(1);
pub const MAX_DURATION: Duration = Duration::from_secs(600);
/// How long a display waits for a streaming application that disconnected.
pub const STREAM_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq)]
pub struct Lease {
    pub id: String,
    /// ID of the application that owns it.
    pub app: String,
    /// Name to show to the user.
    pub source: String,
    pub priority: u8,
    pub duration: Duration,
}

struct Held {
    lease: Lease,
    expires: Instant,
}

/// Active leases by device ID.
#[derive(Default)]
pub struct Leases {
    held: HashMap<String, Held>,
}

impl Leases {
    /// An application may replace its own lease. Another one needs a higher
    /// priority; with an equal one the current owner stays. On refusal, returns
    /// the time until the current lease runs out.
    pub fn acquire(
        &mut self,
        device: &str,
        mut lease: Lease,
        now: Instant,
    ) -> Result<Duration, Duration> {
        if let Some(held) = self.held.get(device)
            && now < held.expires
            && held.lease.app != lease.app
            && held.lease.priority >= lease.priority
        {
            return Err(held.expires - now);
        }
        lease.duration = lease.duration.clamp(MIN_DURATION, MAX_DURATION);
        let duration = lease.duration;
        let expires = now + duration;
        self.held.insert(device.to_owned(), Held { lease, expires });
        Ok(duration)
    }

    fn find(&mut self, device: &str, id: &str, app: &str, now: Instant) -> Option<&mut Held> {
        self.held
            .get_mut(device)
            .filter(|h| h.lease.id == id && h.lease.app == app && now < h.expires)
    }

    pub fn is_valid(&mut self, device: &str, id: &str, app: &str, now: Instant) -> bool {
        self.find(device, id, app, now).is_some()
    }

    /// Starts the full duration again.
    pub fn renew(&mut self, device: &str, id: &str, app: &str, now: Instant) -> Option<Duration> {
        let held = self.find(device, id, app, now)?;
        held.expires = now + held.lease.duration;
        Some(held.lease.duration)
    }

    /// Leaves a short time to reconnect.
    pub fn stream_lost(&mut self, device: &str, id: &str, app: &str, now: Instant) {
        if let Some(held) = self.find(device, id, app, now) {
            held.expires = held.expires.min(now + STREAM_GRACE);
        }
    }

    /// Ends the lease of a display; `false` if there was none.
    pub fn end(&mut self, device: &str) -> bool {
        self.held.remove(device).is_some()
    }

    /// Ends all leases that ran out or match, and returns their displays.
    pub fn end_where(&mut self, now: Instant, matches: impl Fn(&Lease) -> bool) -> Vec<String> {
        let mut ended = Vec::new();
        self.held.retain(|device, held| {
            let keep = now < held.expires && !matches(&held.lease);
            if !keep {
                ended.push(device.clone());
            }
            keep
        });
        ended
    }

    pub fn holder(&self, device: &str) -> Option<&Lease> {
        self.held.get(device).map(|h| &h.lease)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lease(id: &str, app: &str, priority: u8) -> Lease {
        Lease {
            id: id.into(),
            app: app.into(),
            source: app.into(),
            priority,
            duration: Duration::from_secs(10),
        }
    }

    #[test]
    fn higher_priority_takes_over_and_equal_does_not() {
        let (mut leases, now) = (Leases::default(), Instant::now());
        assert!(leases.acquire("d", lease("1", "a", 50), now).is_ok());
        let wait = leases.acquire("d", lease("2", "b", 50), now + Duration::from_secs(4));
        assert_eq!(wait, Err(Duration::from_secs(6)));
        assert!(leases.acquire("other", lease("3", "b", 1), now).is_ok());
        assert!(leases.acquire("d", lease("4", "b", 51), now).is_ok());
        assert!(!leases.is_valid("d", "1", "a", now));
        assert!(leases.is_valid("d", "4", "b", now));
        // The owner may start again, also with a lower priority.
        assert!(leases.acquire("d", lease("5", "b", 1), now).is_ok());
    }

    #[test]
    fn leases_run_out_unless_renewed() {
        let (mut leases, start) = (Leases::default(), Instant::now());
        let at = |seconds| start + Duration::from_secs(seconds);
        leases.acquire("d", lease("1", "a", 50), start).unwrap();
        assert!(leases.renew("d", "1", "b", at(5)).is_none());
        assert!(leases.renew("d", "x", "a", at(5)).is_none());
        assert!(leases.renew("d", "1", "a", at(9)).is_some());
        assert!(leases.end_where(at(18), |_| false).is_empty());
        assert!(leases.renew("d", "1", "a", at(19)).is_none());
        assert_eq!(leases.end_where(at(19), |_| false), ["d"]);
        assert!(leases.holder("d").is_none());
    }

    #[test]
    fn a_lost_stream_ends_soon_and_revoking_ends_at_once() {
        let (mut leases, now) = (Leases::default(), Instant::now());
        leases.acquire("d", lease("1", "a", 50), now).unwrap();
        leases.stream_lost("d", "1", "a", now);
        assert!(!leases.is_valid("d", "1", "a", now + STREAM_GRACE));
        leases.acquire("d", lease("2", "a", 50), now).unwrap();
        assert_eq!(leases.end_where(now, |l| l.app == "a"), ["d"]);
    }

    #[test]
    fn durations_are_limited() {
        let (mut leases, now) = (Leases::default(), Instant::now());
        let mut long = lease("1", "a", 50);
        long.duration = Duration::MAX;
        assert_eq!(leases.acquire("d", long, now), Ok(MAX_DURATION));
    }
}
