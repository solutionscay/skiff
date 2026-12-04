//! The 2 s hold: a change waits this long before it is a row, so a flap
//! writes nothing.

use super::rows::{Key, Row};

/// A change waits this long for the next one.
pub(crate) const HOLD_MS: u64 = 2000;

/// One session's place in the log: its last row's key, and the change that
/// waits to be written.
#[derive(Debug)]
pub(crate) struct Track {
    pub last: Key,
    held: Option<Held>,
}

#[derive(Debug)]
struct Held {
    row: Row,
    /// The time of the newest change. The row keeps the time of the first.
    changed_at: u64,
}

impl Track {
    pub fn new(last: Key) -> Self {
        Self { last, held: None }
    }

    /// A change seen at `now`. A change back to the last row drops the held
    /// one. Another change takes the held one's place and keeps its time.
    pub fn observe(&mut self, row: Row, now: u64) {
        match &mut self.held {
            Some(h) if h.row.key == row.key => {}
            Some(_) if row.key == self.last => self.held = None,
            Some(h) => {
                let at = h.row.at;
                *h = Held { row: Row { at, ..row }, changed_at: now };
            }
            None if row.key == self.last => {}
            None => self.held = Some(Held { row, changed_at: now }),
        }
    }

    pub fn deadline(&self) -> Option<u64> {
        self.held.as_ref().map(|h| h.changed_at + HOLD_MS)
    }

    /// The held change, once it has waited [`HOLD_MS`] with no other.
    pub fn due(&mut self, now: u64) -> Option<Row> {
        if self.deadline().is_some_and(|at| now >= at) {
            return self.take();
        }
        None
    }

    /// The held change now, whatever its age: before an exit or a reload.
    pub fn take(&mut self) -> Option<Row> {
        let row = self.held.take()?.row;
        self.last = row.key.clone();
        Some(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: &'static str, at: u64) -> Row {
        Row { session: "s".into(), at, key: Key { state, cause: None, kind: None }, msg: None, code: None }
    }

    #[test]
    fn session_log_a_flap_under_2s_writes_none() {
        let mut t = Track::new(row("working", 0).key);
        t.observe(row("idle", 1000), 1000);
        t.observe(row("working", 1800), 1800);
        assert_eq!(t.due(10_000), None);
        // A wait under 2 s, then back.
        t.observe(row("waiting", 20_000), 20_000);
        t.observe(row("working", 21_500), 21_500);
        assert_eq!(t.due(30_000), None);
    }

    #[test]
    fn session_log_a_new_change_keeps_the_first_time() {
        let mut t = Track::new(row("working", 0).key);
        t.observe(row("waiting", 1000), 1000);
        t.observe(row("idle", 2500), 2500);
        assert_eq!(t.due(4000), None, "the hold starts again at the newest change");
        assert_eq!(t.due(4500), Some(row("idle", 1000)));
        assert_eq!(t.last, row("idle", 0).key);
    }

    #[test]
    fn session_log_a_change_that_stays_is_written_once() {
        let mut t = Track::new(row("working", 0).key);
        t.observe(row("idle", 5000), 5000);
        t.observe(row("idle", 6000), 6000);
        assert_eq!(t.due(7000), Some(row("idle", 5000)));
        assert_eq!(t.due(9000), None);
        t.observe(row("idle", 9000), 9000);
        assert_eq!(t.due(20_000), None);
    }
}
