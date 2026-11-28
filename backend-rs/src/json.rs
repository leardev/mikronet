//! JSON output matching System.Text.Json.
//!
//! chrono serializes `DateTime<Utc>` with 0/3/6/9 fractional digits (`…:36.017840Z`), while .NET
//! writes DateTime with trailing fractional zeros trimmed (`…:36.01784Z`). Instead of wrapping every
//! timestamp field, all outgoing JSON goes through [`NetFormatter`], which rewrites string values that
//! look exactly like chrono's RFC 3339 UTC output. Strings with 7 fractional digits (deliberate
//! round-trip "O" format) are left untouched.

use std::io;

use serde::Serialize;
use serde_json::ser::{CharEscape, CompactFormatter, Formatter, Serializer};

/// Compact formatter that buffers each string (up to 30 bytes, the longest timestamp) so it can be
/// inspected whole: chrono writes timestamps through `collect_str`, i.e. in many small fragments.
#[derive(Default)]
pub struct NetFormatter {
    buf: [u8; 30],
    len: usize,
    buffering: bool,
}

/// Length to keep (prefix before 'Z') if `b` is chrono UTC timestamp output with trimmable zeros.
pub fn trim_timestamp(b: &[u8]) -> Option<usize> {
    // 2026-11-28T19:02:47.123Z = 24 bytes (3 digits) … 30 bytes (9 digits)
    if !(24..=30).contains(&b.len())
        || b[b.len() - 1] != b'Z'
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'.'
    {
        return None;
    }
    let frac = &b[20..b.len() - 1];
    if !matches!(frac.len(), 3 | 6 | 9) || !frac.iter().all(u8::is_ascii_digit) || !b[..4].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let keep = frac.iter().rposition(|&c| c != b'0').map_or(0, |i| i + 1);
    if keep == frac.len() {
        return None;
    }
    Some(if keep == 0 { 19 } else { 20 + keep })
}

impl NetFormatter {
    fn flush<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.buffering = false;
        w.write_all(&self.buf[..self.len])
    }
}

impl Formatter for NetFormatter {
    #[inline]
    fn begin_string<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        self.buffering = true;
        self.len = 0;
        w.write_all(b"\"")
    }

    #[inline]
    fn end_string<W: ?Sized + io::Write>(&mut self, w: &mut W) -> io::Result<()> {
        if self.buffering {
            self.buffering = false;
            match trim_timestamp(&self.buf[..self.len]) {
                Some(keep) => {
                    w.write_all(&self.buf[..keep])?;
                    w.write_all(b"Z")?;
                }
                None => w.write_all(&self.buf[..self.len])?,
            }
        }
        w.write_all(b"\"")
    }

    #[inline]
    fn write_string_fragment<W: ?Sized + io::Write>(&mut self, w: &mut W, fragment: &str) -> io::Result<()> {
        if self.buffering {
            let f = fragment.as_bytes();
            if self.len + f.len() <= self.buf.len() {
                self.buf[self.len..self.len + f.len()].copy_from_slice(f);
                self.len += f.len();
                return Ok(());
            }
            self.flush(w)?;
        }
        w.write_all(fragment.as_bytes())
    }

    #[inline]
    fn write_char_escape<W: ?Sized + io::Write>(&mut self, w: &mut W, e: CharEscape) -> io::Result<()> {
        if self.buffering {
            self.flush(w)?;
        }
        CompactFormatter.write_char_escape(w, e)
    }
}

pub fn to_vec<T: ?Sized + Serialize>(v: &T) -> serde_json::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(256);
    v.serialize(&mut Serializer::with_formatter(&mut out, NetFormatter::default()))?;
    Ok(out)
}

pub fn to_string<T: ?Sized + Serialize>(v: &T) -> serde_json::Result<String> {
    Ok(String::from_utf8(to_vec(v)?).expect("serde_json output is UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Utc};
    use serde_json::json;

    fn ts(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn trims_like_dotnet() {
        assert_eq!(to_string(&json!({ "a": ts("2026-11-23T05:20:36.017840Z") })).unwrap(), r#"{"a":"2026-11-23T05:20:36.01784Z"}"#);
        assert_eq!(to_string(&ts("2026-11-23T05:20:36.100Z")).unwrap(), r#""2026-11-23T05:20:36.1Z""#);
        assert_eq!(to_string(&ts("2026-11-23T05:20:36Z")).unwrap(), r#""2026-11-23T05:20:36Z""#);

        #[derive(Serialize)]
        struct S {
            at: DateTime<Utc>,
            name: String,
        }
        let s = S { at: ts("2026-11-24T23:45:55.262860Z"), name: "x".repeat(50) };
        assert_eq!(to_string(&s).unwrap(), format!(r#"{{"at":"2026-11-24T23:45:55.26286Z","name":"{}"}}"#, "x".repeat(50)));
    }

    #[test]
    fn leaves_other_strings_alone() {
        assert_eq!(to_string("2026-11-23T05:20:36.0178400Z").unwrap(), r#""2026-11-23T05:20:36.0178400Z""#);
        assert_eq!(to_string("hello \"0\"\n").unwrap(), r#""hello \"0\"\n""#);
        assert_eq!(to_string("2026-11-23T05:20:36.100Z and more").unwrap(), r#""2026-11-23T05:20:36.100Z and more""#);
        assert_eq!(to_string("äöü €").unwrap(), r#""äöü €""#);
    }
}
