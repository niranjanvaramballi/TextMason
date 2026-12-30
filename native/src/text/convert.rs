//! UUIDs and Unix time.
use chrono::{DateTime, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, SecondsFormat, TimeZone, Utc};

pub fn uuid_from(mut b: [u8; 16]) -> String {
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// A random (version 4) UUID.
pub fn uuid() -> Result<String, String> {
    let mut b = [0; 16];
    getrandom::fill(&mut b).map_err(|e| format!("The system gave no random numbers: {e}"))?;
    Ok(uuid_from(b))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Converted {
    /// What replaces the input.
    pub text: String,
    /// The conversion in words, for the status bar.
    pub note: String,
}

fn iso(ms: i64) -> Option<String> {
    Utc.timestamp_millis_opt(ms).single().map(|d| d.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// A Unix time (seconds, or milliseconds from 1e12 on) to ISO 8601, or a date to Unix seconds.
pub fn timestamp(input: &str) -> Result<Converted, String> {
    let s = input.trim();
    let digits = s.strip_prefix('-').unwrap_or(s);
    let (whole, frac) = digits.split_once('.').map_or((digits, None), |(w, f)| (w, Some(f)));
    let all_digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
    if all_digits(whole) && whole.len() <= 16 && frac.is_none_or(all_digits) {
        let n: f64 = s.parse().map_err(|_| "Timestamp out of range".to_string())?;
        let (unit, ms) = if n.abs() >= 1e12 { ("ms", n) } else { ("s", n * 1000.0) };
        // the range of dates JavaScript and most databases can hold
        let text = Some(ms).filter(|m| m.abs() <= 8.64e15).and_then(|m| iso(m.round() as i64)).ok_or("Timestamp out of range")?;
        return Ok(Converted { note: format!("{s} ({unit}) = {text}"), text });
    }
    let ms = parse_date(s).ok_or_else(|| format!("Not a timestamp or date: {}", s.chars().take(40).collect::<String>()))?;
    let seconds = ms.div_euclid(1000);
    Ok(Converted { text: seconds.to_string(), note: format!("{} = {seconds} s", iso(ms).unwrap_or_default()) })
}

/// Dates with a zone, plain dates (in UTC) and local dates with a time, in the common spellings.
fn parse_date(s: &str) -> Option<i64> {
    if let Ok(d) = DateTime::parse_from_rfc3339(s).or_else(|_| DateTime::parse_from_rfc2822(s)) {
        return Some(d.timestamp_millis());
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(d.and_time(NaiveTime::MIN).and_utc().timestamp_millis());
    }
    let zones = ["%Y-%m-%dT%H:%M%:z", "%Y-%m-%dT%H:%M:%S%.f%:z", "%Y-%m-%d %H:%M:%S%.f %z", "%Y-%m-%d %H:%M:%S%.f%:z"];
    let zoned = s.strip_suffix('Z').map_or(s.to_string(), |t| format!("{t}+00:00"));
    if let Some(d) = zones.iter().find_map(|f| DateTime::parse_from_str(&zoned, f).ok()) {
        return Some(d.timestamp_millis());
    }
    let dates = ["%Y-%m-%d", "%Y/%m/%d", "%m/%d/%Y", "%b %d, %Y", "%B %d, %Y", "%b %d %Y", "%d %b %Y", "%d %B %Y", "%a %b %d %Y"];
    let times = ["T%H:%M:%S%.f", "T%H:%M", " %H:%M:%S%.f", " %H:%M", ", %I:%M:%S %p", " %I:%M:%S %p", " %I:%M %p"];
    let local = dates
        .iter()
        .find_map(|d| NaiveDate::parse_from_str(s, d).ok().map(|x| x.and_time(NaiveTime::MIN)).or_else(|| times.iter().find_map(|t| NaiveDateTime::parse_from_str(s, &format!("{d}{t}")).ok())))?;
    match Local.from_local_datetime(&local) {
        LocalResult::Single(d) | LocalResult::Ambiguous(d, _) => Some(d.timestamp_millis()),
        // a time that daylight saving skips
        LocalResult::None => Some(local.and_utc().timestamp_millis()),
    }
}

/// The formats Insert Date/Time offers for a moment.
pub fn date_formats(now: DateTime<Local>) -> Vec<String> {
    let utc = now.with_timezone(&Utc);
    vec![
        now.format("%x %X").to_string(),
        utc.to_rfc3339_opts(SecondsFormat::Millis, true),
        now.format("%x").to_string(),
        now.format("%X").to_string(),
        utc.format("%Y-%m-%d").to_string(),
        now.timestamp().to_string(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuids_have_version_and_variant_bits() {
        assert_eq!(uuid_from([255; 16]), "ffffffff-ffff-4fff-bfff-ffffffffffff");
        let (a, b) = (uuid().unwrap(), uuid().unwrap());
        assert_ne!(a, b);
        assert_eq!((a.len(), &a[14..15]), (36, "4"));
    }

    #[test]
    fn unix_time_both_ways() {
        let t = |s| timestamp(s).map(|c| c.text);
        assert_eq!(t("0").unwrap(), "1970-01-01T00:00:00.000Z");
        assert_eq!(timestamp(" 1700000000123 ").unwrap().note, "1700000000123 (ms) = 2023-11-14T22:13:20.123Z");
        assert_eq!(t("1700000000.5").unwrap(), "2023-11-14T22:13:20.500Z");
        assert_eq!(t("-1").unwrap(), "1969-12-31T23:59:59.000Z");
        for d in ["2024-01-01T00:00:00Z", "2024-01-01", "Mon, 01 Jan 2024 00:00:00 GMT", "2024-01-01T01:00+01:00"] {
            assert_eq!(t(d).unwrap(), "1704067200", "{d}");
        }
        assert_eq!(t("2024-01-01 00:00").unwrap(), t("Jan 1, 2024").unwrap(), "dates without a zone are local");
        assert_eq!(t("9999999999999999").unwrap_err(), "Timestamp out of range");
        assert_eq!(t("not a date").unwrap_err(), "Not a timestamp or date: not a date");
        assert!(t("").is_err() && t("1.2.3").is_err());
    }

    #[test]
    fn date_formats_for_a_moment() {
        let now = Utc.timestamp_opt(1_704_067_200, 0).unwrap().with_timezone(&Local);
        let f = date_formats(now);
        assert_eq!((f[1].as_str(), f[4].as_str(), f[5].as_str()), ("2024-01-01T00:00:00.000Z", "2024-01-01", "1704067200"));
        assert_eq!(f.len(), 6);
    }
}
