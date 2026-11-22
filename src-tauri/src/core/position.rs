//! Fractional position keys for ordering list items.
//!
//! Keys are strings over the base-62 alphabet `0-9A-Za-z`, which is in ASCII
//! order, so plain byte comparison (SQL `ORDER BY` and Rust `str` ordering)
//! matches key order. Inserting between two neighbours never rewrites them.

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
/// Upper bound used when there is no `after` key: caps the first midpoint at `U`.
const OPEN_END: usize = 61;

fn digit_index(byte: u8) -> usize {
    DIGITS.iter().position(|d| *d == byte).unwrap_or(0)
}

fn digit_at(key: &[u8], i: usize) -> u8 {
    key.get(i).copied().unwrap_or(b'0')
}

fn in_alphabet(key: &[u8]) -> bool {
    key.iter().all(|c| c.is_ascii_alphanumeric())
}

/// The bounds `between` works with: an invalid key is replaced by an open end.
///
/// `before` is invalid when it holds a byte outside `0-9A-Za-z`; a trailing
/// `'0'` is harmless there. `after` is invalid when it is empty, ends in
/// `'0'`, holds a byte outside the alphabet or does not sort strictly above
/// `before` (equal keys from two devices included). Synced data can hold any
/// of these, so they never panic.
fn bounds<'a>(before: Option<&'a str>, after: Option<&'a str>) -> (&'a [u8], Option<&'a [u8]>) {
    let a = before
        .map(str::as_bytes)
        .filter(|a| in_alphabet(a))
        .unwrap_or(&[]);
    let b = after
        .map(str::as_bytes)
        .filter(|b| b.last().is_some_and(|c| *c != b'0') && in_alphabet(b) && a < *b);
    (a, b)
}

/// Returns a key that sorts strictly between `before` and `after` (`None` is an open end).
///
/// Every key returned stays inside `0-9A-Za-z` and never ends in `'0'`, so two keys produced
/// by this function always have room between them. Invalid input (see [`bounds`]) never
/// panics: an invalid `after` is treated as `None`, so the result sorts strictly above
/// `before`, and an invalid `before` is treated as `None`.
pub fn between(before: Option<&str>, after: Option<&str>) -> String {
    let (a, b) = bounds(before, after);
    midpoint(a, b)
}

/// Like [`between`], plus two random digits, so keys that two devices create offline for
/// the same spot (e.g. both appending to a list) practically never collide.
pub fn between_unique(before: Option<&str>, after: Option<&str>) -> String {
    let (a, b) = bounds(before, after);
    let mut key = midpoint(a, b);
    if let Some(b) = b {
        // A suffix only keeps the key below `after` when the key is not a prefix of it.
        // Each step yields a key strictly between that is longer or no longer a prefix.
        while b.starts_with(key.as_bytes()) {
            key = midpoint(key.as_bytes(), Some(b));
        }
    }
    let random = uuid::Uuid::new_v4();
    let [r0, r1, ..] = *random.as_bytes();
    key.push(char::from(DIGITS[usize::from(r0) % DIGITS.len()]));
    key.push(char::from(DIGITS[1 + usize::from(r1) % (DIGITS.len() - 1)]));
    key
}

fn midpoint(a: &[u8], b: Option<&[u8]>) -> String {
    if let Some(b) = b {
        let mut n = 0;
        while n < b.len() && digit_at(a, n) == b[n] {
            n += 1;
        }
        if n > 0 {
            let rest_a = a.get(n..).unwrap_or(&[]);
            let tail = midpoint(rest_a, Some(&b[n..]));
            let prefix: String = b[..n].iter().map(|c| char::from(*c)).collect();
            return format!("{prefix}{tail}");
        }
    }

    let da = digit_index(digit_at(a, 0));
    let db = b.map_or(OPEN_END, |b| digit_index(b[0]));
    if db > da + 1 {
        return (DIGITS[(da + db) / 2] as char).to_string();
    }
    if let Some(b) = b
        && b.len() > 1
    {
        return (b[0] as char).to_string();
    }
    let rest_a = a.get(1..).unwrap_or(&[]);
    format!("{}{}", DIGITS[da] as char, midpoint(rest_a, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_alphabet_no_trailing_zero(k: &str) -> bool {
        !k.is_empty() && k.bytes().all(|c| DIGITS.contains(&c)) && !k.ends_with('0')
    }

    #[test]
    fn first_key() {
        assert_eq!(between(None, None), "U");
    }

    #[test]
    fn before_first() {
        let k = between(None, Some("U"));
        assert!(k.as_str() < "U", "{k}");
        assert!(!k.is_empty());
    }

    #[test]
    fn after_last() {
        let k = between(Some("U"), None);
        assert!(k.as_str() > "U", "{k}");
        let z = between(Some("zzz"), None);
        assert!(z.as_str() > "zzz", "{z}");
    }

    #[test]
    fn between_neighbours() {
        let k = between(Some("A"), Some("z"));
        assert!(k.as_str() > "A" && k.as_str() < "z", "{k}");
        let k = between(Some("U"), Some("V"));
        assert!(k.as_str() > "U" && k.as_str() < "V", "{k}");
    }

    #[test]
    fn fifty_inserts_between_same_pair_stay_ordered() {
        let a = "U".to_string();
        let mut last = between(Some(&a), None);
        let mut keys = vec![a.clone(), last.clone()];
        for _ in 0..50 {
            let k = between(Some(&a), Some(&last));
            assert!(k > a && k < last, "{a} < {k} < {last}");
            keys.insert(1, k.clone());
            last = k;
        }
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
        let mut unique = keys.clone();
        unique.dedup();
        assert_eq!(unique.len(), keys.len());
    }

    #[test]
    fn between_tight_neighbours() {
        let k = between(Some("U"), Some("U1"));
        assert!(k.as_str() > "U" && k.as_str() < "U1", "{k}");
        assert!(in_alphabet_no_trailing_zero(&k));
    }

    #[test]
    fn between_equal_keys_does_not_panic() {
        let k = between(Some("U"), Some("U"));
        assert!(k.as_str() > "U", "{k}");
        assert!(in_alphabet_no_trailing_zero(&k));
        let k = between(Some("V"), Some("U"));
        assert!(k.as_str() > "V", "{k}");
    }

    #[test]
    fn between_non_alphabet_input_is_treated_as_invalid() {
        // An invalid `after` is an open end.
        let k = between(Some("U"), Some("U~"));
        assert!(k.as_str() > "U" && in_alphabet_no_trailing_zero(&k), "{k}");
        let k = between(Some("U"), Some("Ué"));
        assert!(k.as_str() > "U" && in_alphabet_no_trailing_zero(&k), "{k}");
        let k = between(Some("U"), Some("V0"));
        assert!(k.as_str() > "U" && in_alphabet_no_trailing_zero(&k), "{k}");
        // An invalid `before` is an open start.
        let k = between(Some("é"), Some("U"));
        assert!(k.as_str() < "U" && in_alphabet_no_trailing_zero(&k), "{k}");
        let k = between(Some("A-"), None);
        assert!(in_alphabet_no_trailing_zero(&k), "{k}");
    }

    #[test]
    fn between_unique_keys_differ_and_stay_ordered() {
        let pairs: [(Option<&str>, Option<&str>); 6] = [
            (None, None),
            (Some("U"), None),
            (None, Some("U")),
            (Some("A"), Some("B5")),
            (Some("U"), Some("U1")),
            (Some("U"), Some("U")),
        ];
        for (before, after) in pairs {
            let keys: Vec<String> = (0..20).map(|_| between_unique(before, after)).collect();
            for k in &keys {
                assert!(in_alphabet_no_trailing_zero(k), "{k}");
                if let Some(b) = before {
                    assert!(&k[..] > b, "{b} < {k}");
                }
                if let Some(a) = after.filter(|a| before.is_none_or(|b| b < *a)) {
                    assert!(&k[..] < a, "{k} < {a}");
                }
            }
            let mut unique = keys.clone();
            unique.sort();
            unique.dedup();
            assert!(
                unique.len() > 1,
                "20 keys for {before:?}..{after:?} were all {}",
                keys[0]
            );
        }
        // Keys from two devices appending to the same list can be ordered
        // between later without equal neighbours.
        let a = between_unique(Some("U"), None);
        let b = between_unique(Some("U"), None);
        if a != b {
            let (lo, hi) = if a < b { (&a, &b) } else { (&b, &a) };
            let k = between_unique(Some(lo), Some(hi));
            assert!(k > *lo && k < *hi, "{lo} < {k} < {hi}");
        }
    }

    #[test]
    fn generated_keys_never_end_in_zero() {
        let a = "U".to_string();
        let mut last = between(Some(&a), None);
        assert!(in_alphabet_no_trailing_zero(&last));
        for _ in 0..50 {
            let k = between(Some(&a), Some(&last));
            assert!(in_alphabet_no_trailing_zero(&k), "{k}");
            last = k;
        }
        let mut first = "U".to_string();
        for _ in 0..50 {
            first = between(None, Some(&first));
            assert!(in_alphabet_no_trailing_zero(&first), "{first}");
        }
        let mut tail = "U".to_string();
        for _ in 0..50 {
            tail = between(Some(&tail), None);
            assert!(in_alphabet_no_trailing_zero(&tail), "{tail}");
        }
    }
}
