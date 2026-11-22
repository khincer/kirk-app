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

/// Returns a key that sorts strictly between `before` and `after` (`None` is an open end).
///
/// Every key returned stays inside `0-9A-Za-z` and never ends in `'0'`, so two keys produced
/// by this function always have room between them. Inputs must therefore not end in `'0'`
/// and must satisfy `before < after`; both are `debug_assert!`ed. In release builds an
/// invalid `after` (only possible with corrupted data) does not panic: the call behaves as
/// `between(before, None)` and returns a key strictly greater than `before`.
pub fn between(before: Option<&str>, after: Option<&str>) -> String {
    let a = before.unwrap_or("").as_bytes();
    let mut b = after.map(str::as_bytes);

    debug_assert!(a.last() != Some(&b'0'), "before must not end in '0'");
    if let Some(bytes) = b {
        debug_assert!(
            bytes.last().is_some_and(|c| *c != b'0'),
            "after must be non-empty and not end in '0'"
        );
        debug_assert!(a < bytes, "before must sort strictly below after");
        if bytes.last().is_none_or(|c| *c == b'0') || a >= bytes {
            b = None;
        }
    }
    midpoint(a, b)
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
            return format!("{}{}", String::from_utf8_lossy(&b[..n]), tail);
        }
    }

    let da = digit_index(digit_at(a, 0));
    let db = b.map_or(OPEN_END, |b| digit_index(b[0]));
    if db > da + 1 {
        return (DIGITS[(da + db) / 2] as char).to_string();
    }
    if let Some(b) = b {
        if b.len() > 1 {
            return (b[0] as char).to_string();
        }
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
