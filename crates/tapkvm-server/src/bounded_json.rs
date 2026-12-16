//! JSON that comes from outside the process: a request body, or a setting typed
//! by someone (rules, macros). It is refused when it is longer than the caller
//! allows, before anything is parsed, and read into a named type (never into
//! free-form data), so a body can neither be huge nor of a shape the code does
//! not know. serde_json itself stops at 128 levels of nesting.

use serde::de::DeserializeOwned;

/// The most an optional request body with one or two small fields may have.
pub const SMALL_BODY: usize = 8 * 1024;

/// Read {text} as a T, at most {max} bytes. The error names {what}.
pub fn parse<T: DeserializeOwned>(text: &[u8], max: usize, what: &str) -> Result<T, String> {
    if text.len() > max {
        return Err(format!("{what}: more than {max} bytes"));
    }
    serde_json::from_slice(text).map_err(|e| format!("{what}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize, Debug, PartialEq)]
    struct Point {
        x: u8,
    }

    #[test]
    fn reads_the_named_type() {
        assert_eq!(parse::<Point>(br#"{"x":3}"#, 100, "point"), Ok(Point { x: 3 }));
    }

    #[test]
    fn refuses_text_longer_than_the_limit_before_parsing() {
        let long = format!(r#"{{"x":3,"pad":"{}"}}"#, "a".repeat(200));
        let e = parse::<Point>(long.as_bytes(), 100, "point").unwrap_err();
        assert_eq!(e, "point: more than 100 bytes");
        // Not JSON at all: the limit is checked first, the parse error is the parser's.
        assert!(parse::<Point>(&[b'{'; 101], 100, "point").unwrap_err().contains("more than"));
    }

    #[test]
    fn refuses_a_wrong_shape_and_deep_nesting() {
        assert!(parse::<Point>(br#"{"x":"three"}"#, 100, "point").is_err());
        assert!(parse::<Point>(br#"[1,2]"#, 100, "point").is_err());
        let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert!(parse::<Point>(deep.as_bytes(), 1000, "point").is_err());
    }
}
