//! When the live sync worker runs a round. Pure state, driven by explicit
//! timestamps, so the cadence is tested without threads or waiting.
//!
//! Triggers: sign-in and app start (immediately), local edits (debounced),
//! a periodic interval, and "Sync now". After a failed round the next one
//! waits for an exponential backoff; only "Sync now" skips it.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cadence {
    /// Quiet time after the last local edit before syncing.
    pub debounce_ms: i64,
    /// Longest a stream of edits can delay a sync.
    pub max_debounce_ms: i64,
    /// Time between rounds when nothing else triggers one.
    pub interval_ms: i64,
    /// First retry delay after a failure; doubles per failure.
    pub backoff_initial_ms: i64,
    pub backoff_max_ms: i64,
}

impl Default for Cadence {
    fn default() -> Self {
        Self {
            debounce_ms: 2_000,
            max_debounce_ms: 10_000,
            interval_ms: 2 * 60_000,
            backoff_initial_ms: 5_000,
            backoff_max_ms: 5 * 60_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundOutcome {
    Success,
    /// The server could not be reached.
    Offline,
    /// The server answered with an error.
    Failed,
    /// No round ran (signed out).
    Skipped,
}

#[derive(Debug, Clone)]
pub struct Schedule {
    cadence: Cadence,
    active: bool,
    immediate: bool,
    first_edit: Option<i64>,
    last_edit: Option<i64>,
    next_periodic: Option<i64>,
    retry_at: Option<i64>,
    failures: u32,
}

impl Schedule {
    pub fn new(cadence: Cadence) -> Self {
        Self {
            cadence,
            active: false,
            immediate: false,
            first_edit: None,
            last_edit: None,
            next_periodic: None,
            retry_at: None,
            failures: 0,
        }
    }

    /// Signed in (or started signed in): sync right away.
    pub fn activate(&mut self) {
        *self = Self {
            active: true,
            immediate: true,
            ..Self::new(self.cadence)
        };
    }

    /// Signed out: nothing is scheduled.
    pub fn deactivate(&mut self) {
        *self = Self::new(self.cadence);
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn local_edit(&mut self, now: i64) {
        if self.active {
            self.first_edit.get_or_insert(now);
            self.last_edit = Some(now);
        }
    }

    /// "Sync now": run as soon as possible, even during a backoff.
    pub fn request_now(&mut self) {
        if self.active {
            self.immediate = true;
        }
    }

    /// When the next round is due (`i64::MIN` for "now"), `None` if idle.
    pub fn due_at(&self) -> Option<i64> {
        if !self.active {
            return None;
        }
        if self.immediate {
            return Some(i64::MIN);
        }
        if let Some(retry_at) = self.retry_at {
            return Some(retry_at);
        }
        let edits = match (self.first_edit, self.last_edit) {
            (Some(first), Some(last)) => {
                Some((last + self.cadence.debounce_ms).min(first + self.cadence.max_debounce_ms))
            }
            _ => None,
        };
        match (edits, self.next_periodic) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn is_due(&self, now: i64) -> bool {
        self.due_at().is_some_and(|at| at <= now)
    }

    /// A round starts: it covers every edit made so far.
    pub fn begin(&mut self) {
        self.immediate = false;
        self.first_edit = None;
        self.last_edit = None;
    }

    pub fn finish(&mut self, now: i64, outcome: RoundOutcome) {
        if !self.active {
            return;
        }
        match outcome {
            RoundOutcome::Success => {
                self.failures = 0;
                self.retry_at = None;
            }
            RoundOutcome::Offline | RoundOutcome::Failed => {
                self.failures += 1;
                self.retry_at = Some(now + self.backoff_ms());
            }
            RoundOutcome::Skipped => return,
        }
        self.next_periodic = Some(now + self.cadence.interval_ms);
    }

    /// Delay before the next retry after `failures` failed rounds in a row.
    pub fn backoff_ms(&self) -> i64 {
        let doublings = self.failures.saturating_sub(1).min(32);
        self.cadence
            .backoff_initial_ms
            .saturating_mul(1_i64 << doublings)
            .min(self.cadence.backoff_max_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active() -> Schedule {
        let mut s = Schedule::new(Cadence::default());
        s.activate();
        s
    }

    /// Runs the round that is due at `now` with `outcome`.
    fn run(s: &mut Schedule, now: i64, outcome: RoundOutcome) {
        assert!(s.is_due(now), "nothing due at {now}: {:?}", s.due_at());
        s.begin();
        s.finish(now, outcome);
    }

    #[test]
    fn inactive_schedule_never_fires() {
        let mut s = Schedule::new(Cadence::default());
        s.local_edit(0);
        s.request_now();
        assert_eq!(s.due_at(), None);
    }

    #[test]
    fn activation_syncs_immediately_then_every_two_minutes() {
        let mut s = active();
        assert!(s.is_due(0));
        run(&mut s, 0, RoundOutcome::Success);
        assert_eq!(s.due_at(), Some(120_000));
        run(&mut s, 120_000, RoundOutcome::Success);
        assert_eq!(s.due_at(), Some(240_000));
    }

    #[test]
    fn edits_are_debounced_and_coalesced_into_one_round() {
        let mut s = active();
        run(&mut s, 0, RoundOutcome::Success);
        s.local_edit(1_000);
        s.local_edit(2_000);
        s.local_edit(2_500);
        assert_eq!(s.due_at(), Some(4_500), "2s after the last edit");
        assert!(!s.is_due(4_499));
        run(&mut s, 4_500, RoundOutcome::Success);
        assert_eq!(
            s.due_at(),
            Some(124_500),
            "no second round for the same edits"
        );
    }

    #[test]
    fn a_stream_of_edits_cannot_postpone_sync_forever() {
        let mut s = active();
        run(&mut s, 0, RoundOutcome::Success);
        for t in (1_000..=20_000).step_by(1_000) {
            s.local_edit(t);
        }
        assert_eq!(s.due_at(), Some(11_000), "capped 10s after the first edit");
    }

    #[test]
    fn an_edit_during_a_round_triggers_another_round() {
        let mut s = active();
        s.begin();
        s.local_edit(500);
        s.finish(1_000, RoundOutcome::Success);
        assert_eq!(s.due_at(), Some(2_500));
    }

    #[test]
    fn failures_back_off_exponentially_up_to_five_minutes() {
        let mut s = active();
        let mut now = 0;
        let mut delays = Vec::new();
        for _ in 0..9 {
            run(&mut s, now, RoundOutcome::Offline);
            let next = s.due_at().unwrap();
            delays.push((next - now) / 1000);
            now = next;
        }
        assert_eq!(delays, vec![5, 10, 20, 40, 80, 160, 300, 300, 300]);
        run(&mut s, now, RoundOutcome::Success);
        assert_eq!(
            s.due_at(),
            Some(now + 120_000),
            "success resets the backoff"
        );
        run(&mut s, now + 120_000, RoundOutcome::Failed);
        assert_eq!(s.due_at(), Some(now + 125_000), "back to 5s after a reset");
    }

    #[test]
    fn edits_wait_for_the_backoff_but_sync_now_does_not() {
        let mut s = active();
        run(&mut s, 0, RoundOutcome::Offline);
        s.local_edit(1_000);
        assert_eq!(s.due_at(), Some(5_000), "edit waits for the retry");
        s.request_now();
        assert!(s.is_due(1_001));
    }

    #[test]
    fn deactivate_clears_everything() {
        let mut s = active();
        run(&mut s, 0, RoundOutcome::Offline);
        s.deactivate();
        assert_eq!(s.due_at(), None);
        s.activate();
        assert!(s.is_due(0));
        run(&mut s, 0, RoundOutcome::Offline);
        assert_eq!(s.due_at(), Some(5_000), "failure count starts over");
    }
}
