//! Hybrid logical clock (HLC) used to version every syncable field.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A hybrid logical clock timestamp.
///
/// Ordering is total and lexicographic over `(wall_ms, counter, node)`
/// (the derived `Ord` follows field declaration order).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Hlc {
    pub wall_ms: i64,
    pub counter: u32,
    pub node: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid HLC string: {0}")]
pub struct ParseHlcError(pub String);

impl Hlc {
    /// Encodes the timestamp as a string whose byte order matches `Ord`,
    /// so it can be compared directly in SQLite.
    pub fn to_sortable_string(&self) -> String {
        // Flipping the sign bit maps i64 order onto u64 order; fixed-width hex
        // keeps lexicographic order equal to numeric order.
        let wall = (self.wall_ms as u64) ^ SIGN_BIT;
        format!("{wall:016x}-{:08x}-{}", self.counter, self.node)
    }

    fn successor(wall_ms: i64, counter: u32, node: &str) -> Hlc {
        match counter.checked_add(1) {
            Some(counter) => Hlc {
                wall_ms,
                counter,
                node: node.to_owned(),
            },
            None => Hlc {
                wall_ms: wall_ms + 1,
                counter: 0,
                node: node.to_owned(),
            },
        }
    }
}

const SIGN_BIT: u64 = 1 << 63;

impl fmt::Display for Hlc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_sortable_string())
    }
}

impl FromStr for Hlc {
    type Err = ParseHlcError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseHlcError(s.to_owned());
        let mut parts = s.splitn(3, '-');
        let (wall, counter, node) = match (parts.next(), parts.next(), parts.next()) {
            (Some(w), Some(c), Some(n)) if w.len() == 16 && c.len() == 8 => (w, c, n),
            _ => return Err(err()),
        };
        let wall = u64::from_str_radix(wall, 16).map_err(|_| err())?;
        let counter = u32::from_str_radix(counter, 16).map_err(|_| err())?;
        Ok(Hlc {
            wall_ms: (wall ^ SIGN_BIT) as i64,
            counter,
            node: node.to_owned(),
        })
    }
}

/// A per-node clock that produces monotonically increasing [`Hlc`] values.
#[derive(Debug, Clone)]
pub struct HlcClock {
    last: Hlc,
}

impl HlcClock {
    pub fn new(node: impl Into<String>) -> Self {
        Self {
            last: Hlc {
                wall_ms: i64::MIN,
                counter: 0,
                node: node.into(),
            },
        }
    }

    /// Restores a clock whose last issued timestamp is `last`.
    pub fn resume(last: Hlc) -> Self {
        Self { last }
    }

    pub fn last(&self) -> &Hlc {
        &self.last
    }

    /// Issues a timestamp for a local event.
    pub fn tick(&mut self, now_ms: i64) -> Hlc {
        let node = &self.last.node;
        let next = if now_ms > self.last.wall_ms {
            Hlc {
                wall_ms: now_ms,
                counter: 0,
                node: node.clone(),
            }
        } else {
            Hlc::successor(self.last.wall_ms, self.last.counter, node)
        };
        self.last = next.clone();
        next
    }

    /// Merges a timestamp observed from another node.
    pub fn receive(&mut self, remote: &Hlc, now_ms: i64) -> Hlc {
        let node = &self.last.node;
        let wall = now_ms.max(self.last.wall_ms).max(remote.wall_ms);
        let local_wall = self.last.wall_ms;
        let next = if wall == local_wall && wall == remote.wall_ms {
            Hlc::successor(wall, self.last.counter.max(remote.counter), node)
        } else if wall == local_wall {
            Hlc::successor(wall, self.last.counter, node)
        } else if wall == remote.wall_ms {
            Hlc::successor(wall, remote.counter, node)
        } else {
            Hlc {
                wall_ms: wall,
                counter: 0,
                node: node.clone(),
            }
        };
        self.last = next.clone();
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hlc(wall_ms: i64, counter: u32, node: &str) -> Hlc {
        Hlc {
            wall_ms,
            counter,
            node: node.into(),
        }
    }

    #[test]
    fn orders_by_wall_then_counter_then_node() {
        assert!(hlc(1, 9, "z") < hlc(2, 0, "a"));
        assert!(hlc(2, 0, "z") < hlc(2, 1, "a"));
        assert!(hlc(2, 1, "a") < hlc(2, 1, "b"));
    }

    #[test]
    fn tick_uses_wall_clock_when_it_advances() {
        let mut clock = HlcClock::new("a");
        assert_eq!(clock.tick(100), hlc(100, 0, "a"));
        assert_eq!(clock.tick(200), hlc(200, 0, "a"));
    }

    #[test]
    fn tick_increments_counter_when_wall_clock_stalls() {
        let mut clock = HlcClock::new("a");
        clock.tick(100);
        assert_eq!(clock.tick(100), hlc(100, 1, "a"));
    }

    #[test]
    fn tick_is_monotonic_when_wall_clock_goes_backwards() {
        let mut clock = HlcClock::new("a");
        let first = clock.tick(1_000);
        let second = clock.tick(500);
        assert!(second > first);
        assert_eq!(second, hlc(1_000, 1, "a"));
    }

    #[test]
    fn receive_jumps_ahead_of_remote_timestamp() {
        let mut clock = HlcClock::new("a");
        clock.tick(100);
        let remote = hlc(500, 3, "b");
        let merged = clock.receive(&remote, 200);
        assert_eq!(merged, hlc(500, 4, "a"));
        assert!(clock.tick(200) > merged);
    }

    #[test]
    fn receive_uses_wall_clock_when_it_is_ahead_of_both() {
        let mut clock = HlcClock::new("a");
        clock.tick(100);
        assert_eq!(clock.receive(&hlc(150, 7, "b"), 900), hlc(900, 0, "a"));
    }

    #[test]
    fn receive_with_equal_walls_takes_max_counter_plus_one() {
        let mut clock = HlcClock::new("a");
        clock.tick(100);
        clock.tick(100); // counter 1
        assert_eq!(clock.receive(&hlc(100, 5, "b"), 50), hlc(100, 6, "a"));
    }

    #[test]
    fn counter_overflow_advances_wall_instead_of_wrapping() {
        let mut clock = HlcClock::resume(hlc(100, u32::MAX, "a"));
        let next = clock.tick(100);
        assert!(next > hlc(100, u32::MAX, "a"));
        assert_eq!(next, hlc(101, 0, "a"));
    }

    #[test]
    fn sortable_string_round_trips() {
        let original = hlc(1_731_800_000_123, 42, "node-1");
        let parsed: Hlc = original.to_sortable_string().parse().unwrap();
        assert_eq!(parsed, original);
    }

    #[test]
    fn sortable_string_order_matches_ord() {
        let mut values = vec![
            hlc(-5, 0, "a"),
            hlc(0, 0, "a"),
            hlc(9, 0, "a"),
            hlc(10, 0, "a"),
            hlc(10, 2, "a"),
            hlc(10, 10, "a"),
            hlc(10, 10, "b"),
            hlc(1_731_800_000_000, 0, "a"),
        ];
        let mut by_string = values.clone();
        values.sort();
        by_string.sort_by_key(|h| h.to_sortable_string());
        assert_eq!(values, by_string);
    }

    #[test]
    fn parse_rejects_garbage() {
        assert!("nope".parse::<Hlc>().is_err());
        assert!("zzzzzzzzzzzzzzzz-00000000-a".parse::<Hlc>().is_err());
    }
}
