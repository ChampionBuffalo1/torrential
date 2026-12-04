use time::OffsetDateTime;
use time::format_description::well_known::{Rfc2822, Rfc3339};

pub(crate) fn rfc3339(s: &str) -> Option<i64> {
    OffsetDateTime::parse(s.trim(), &Rfc3339).ok().map(OffsetDateTime::unix_timestamp)
}

pub(crate) fn rfc2822(s: &str) -> Option<i64> {
    OffsetDateTime::parse(s.trim(), &Rfc2822).ok().map(OffsetDateTime::unix_timestamp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_source_format() {
        assert_eq!(rfc3339("2026-06-03T21:09:06+00:00"), Some(1_780_520_946));
        assert_eq!(rfc3339("2021-02-03T16:09:29Z"), Some(1_612_368_569));
        assert_eq!(rfc2822("Thu, 15 Oct 2026 14:00:32 -0000"), Some(1_792_072_832));
    }
}
