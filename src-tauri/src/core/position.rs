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
/// With `before < after` and both valid, the result is always strictly between them.
/// `after == before + "0"*k` leaves no room inside the alphabet, so the result then uses
/// a `/` (sorts below `0`) to stay strictly between instead of panicking.
pub fn between(before: Option<&str>, after: Option<&str>) -> String {
    let a = before.unwrap_or("").as_bytes();
    let b = after.map(str::as_bytes);

    if let Some(b) = b {
        if !b.is_empty() && b.starts_with(a) && b[a.len()..].iter().all(|c| *c == b'0') {
            let mut out = b[..b.len() - 1].to_vec();
            out.extend_from_slice(b"/U");
            return String::from_utf8(out).expect("ascii key");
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
    fn between_adjacent_keys() {
        let k = between(Some("U"), Some("U0"));
        assert!(k.as_str() > "U" && k.as_str() < "U0", "{k}");
    }
}
