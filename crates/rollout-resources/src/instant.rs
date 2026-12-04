//! RFC 3339 date and time, read as an instant so that two spellings of one moment compare equal.

/// A moment: whole seconds since 1970-01-01T00:00:00Z, and the nanoseconds after them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Instant {
    pub seconds: i64,
    pub nanos: u32,
}

fn digits(bytes: &[u8], start: usize, count: usize) -> Option<i64> {
    let slice = bytes.get(start..start.checked_add(count)?)?;
    let mut n: i64 = 0;
    for b in slice {
        if !b.is_ascii_digit() {
            return None;
        }
        n = n * 10 + i64::from(b - b'0');
    }
    Some(n)
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(year) => 29,
        _ => 28,
    }
}

/// Days from 1970-01-01 to the given civil date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The moment an RFC 3339 text names, as something that orders: whole seconds and nanoseconds, so that two
/// spellings of one moment are equal. `None` when the text is not one.
pub fn instant_key(text: &str) -> Option<(i64, u32)> {
    parse_instant(text).map(|instant| (instant.seconds, instant.nanos))
}

/// Read an RFC 3339 date and time, such as `2026-12-20T18:00:00Z` or
/// `2026-12-20T13:00:00.5-05:00`. `None` when it is not one.
pub(crate) fn parse_instant(text: &str) -> Option<Instant> {
    let b = text.as_bytes();
    let year = digits(b, 0, 4)?;
    if *b.get(4)? != b'-' {
        return None;
    }
    let month = digits(b, 5, 2)?;
    if *b.get(7)? != b'-' {
        return None;
    }
    let day = digits(b, 8, 2)?;
    if !matches!(*b.get(10)?, b'T' | b't') {
        return None;
    }
    let hour = digits(b, 11, 2)?;
    if *b.get(13)? != b':' {
        return None;
    }
    let minute = digits(b, 14, 2)?;
    if *b.get(16)? != b':' {
        return None;
    }
    let second = digits(b, 17, 2)?;
    if !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut at = 19;
    let mut nanos: u32 = 0;
    if b.get(at) == Some(&b'.') {
        at += 1;
        let first = at;
        let mut scale: u32 = 100_000_000;
        while let Some(c) = b.get(at).filter(|c| c.is_ascii_digit()) {
            nanos += u32::from(c - b'0') * scale;
            scale /= 10;
            at += 1;
        }
        if at == first {
            return None;
        }
    }
    let offset = match *b.get(at)? {
        b'Z' | b'z' => {
            at += 1;
            0
        }
        sign @ (b'+' | b'-') => {
            let oh = digits(b, at + 1, 2)?;
            if *b.get(at + 3)? != b':' {
                return None;
            }
            let om = digits(b, at + 4, 2)?;
            if oh > 23 || om > 59 {
                return None;
            }
            at += 6;
            let total = oh * 3600 + om * 60;
            if sign == b'-' { -total } else { total }
        }
        _ => return None,
    };
    if at != b.len() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
    Some(Instant { seconds, nanos })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn z_and_zero_offset_are_one_instant() {
        assert_eq!(
            parse_instant("2026-12-20T18:00:00Z"),
            parse_instant("2026-12-20T18:00:00+00:00")
        );
        assert!(parse_instant("2026-12-20T18:00:00Z").is_some());
    }

    #[test]
    fn another_offset_for_the_same_instant() {
        assert_eq!(
            parse_instant("2026-12-20T13:00:00-05:00"),
            parse_instant("2026-12-20T18:00:00Z")
        );
        assert_eq!(
            parse_instant("2026-12-21T03:30:00+09:30"),
            parse_instant("2026-12-20T18:00:00Z")
        );
    }

    #[test]
    fn fractions_count() {
        assert_eq!(
            parse_instant("2026-12-20T18:00:00.000Z"),
            parse_instant("2026-12-20T18:00:00Z")
        );
        assert_ne!(
            parse_instant("2026-12-20T18:00:00.5Z"),
            parse_instant("2026-12-20T18:00:00Z")
        );
        assert_eq!(
            parse_instant("2026-12-20T18:00:00.5Z").map(|i| i.nanos),
            Some(500_000_000)
        );
    }

    #[test]
    fn epoch_and_leap_day() {
        assert_eq!(
            parse_instant("1970-01-01T00:00:00Z"),
            Some(Instant {
                seconds: 0,
                nanos: 0
            })
        );
        assert!(parse_instant("2024-02-29T00:00:00Z").is_some());
        assert!(parse_instant("2026-02-29T00:00:00Z").is_none());
    }

    /// Values worked out independently, so the day count is pinned on both sides of the epoch,
    /// across a century that is a leap year and one that is not.
    #[test]
    fn known_instants() {
        for (text, seconds) in [
            ("2026-12-20T18:00:00Z", 1_797_789_600),
            ("2000-03-01T00:00:00Z", 951_868_800),
            ("1969-12-31T23:59:59Z", -1),
            ("2100-03-01T12:34:56Z", 4_107_587_696),
        ] {
            assert_eq!(
                parse_instant(text).map(|i| i.seconds),
                Some(seconds),
                "{text}"
            );
        }
    }

    /// More fraction digits than a nanosecond holds are read and dropped, not an overflow.
    #[test]
    fn a_long_fraction_is_not_an_overflow() {
        assert_eq!(
            parse_instant("2026-12-20T18:00:00.123456789123Z").map(|i| i.nanos),
            Some(123_456_789)
        );
    }

    #[test]
    fn not_a_time() {
        for text in [
            "",
            "2026-12-20",
            "2026-12-20T18:00:00",
            "2026-12-20 18:00:00Z",
            "2026-13-20T18:00:00Z",
            "2026-12-20T24:00:00Z",
            "2026-12-20T18:00:00.Z",
            "2026-12-20T18:00:00+0000",
            "2026-12-20T18:00:00Zx",
            "tomorrow",
        ] {
            assert!(parse_instant(text).is_none(), "{text}");
        }
    }
}
