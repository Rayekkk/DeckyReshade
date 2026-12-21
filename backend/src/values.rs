// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms under GPL section 7: see ADDITIONAL-TERMS.md
// Copyright (c) 2026 Rayek

//! How DeckyReshade reads the values the panel sends and the files it reads: what counts as set, text, equality,
//! whitespace, dict keys and text lines.

use dk::Error;
use serde_json::Value;

/// `str(value)` of a JSON value as Python holds it.
pub fn str_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => repr(other),
    }
}

/// `repr(value)`.
pub fn repr(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() => float_text(f),
            _ => n.to_string(),
        },
        Value::String(s) => quoted(s),
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(repr).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(map) => {
            let items: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{}: {}", quoted(k), repr(v)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

/// `bool(value)`.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python's type name of a JSON value.
pub fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(n) if n.is_f64() => "float",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

/// `str.isspace()` of one character: Unicode's whitespace and the four ASCII separators 0x1C-0x1F.
pub fn space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `str.strip()`.
pub fn strip(text: &str) -> &str {
    text.trim_matches(space)
}

/// A dict key: `Some(n)` for a value equal to the integer `n` (an int, a bool, a whole float), `None` for one that
/// matches no app id, `TypeError` for a list or dict.
pub fn key(value: &Value) -> Result<Option<String>, Error> {
    Ok(match value {
        Value::Bool(b) => Some(u8::from(*b).to_string()),
        Value::Number(n) if !n.is_f64() => Some(n.to_string()),
        Value::Number(n) => n
            .as_f64()
            .filter(|f| f.fract() == 0.0 && f.abs() < 1e18)
            .map(|f| (f as i64).to_string()),
        Value::Array(_) | Value::Object(_) => {
            return Err(Error::new(
                "TypeError",
                format!("unhashable type: '{}'", type_name(value)),
            ));
        }
        _ => None,
    })
}

/// The lines of a text file read in Python's text mode (universal newlines, undecodable bytes replaced), each
/// without its line end.
pub fn lines(data: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(data)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// `a == b` of two values as Python compares them: a bool or a whole float equals the integer.
pub fn eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Bool(_) | Value::Number(_), Value::Bool(_) | Value::Number(_)) => {
            number(a) == number(b)
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| eq(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| eq(v, w)))
        }
        _ => a == b,
    }
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// `str.splitlines()`: every line break Python knows, each line without it.
pub fn splitlines(text: &str) -> Vec<&str> {
    let mut lines = vec![];
    let (mut start, mut chars) = (0, text.char_indices().peekable());
    while let Some((at, c)) = chars.next() {
        if matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            lines.push(&text[start..at]);
            start = at + c.len_utf8();
            if c == '\r' && chars.peek().is_some_and(|(_, n)| *n == '\n') {
                chars.next();
                start += 1;
            }
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// A string inside a list or object: single quotes, or double ones for a string that holds a single quote only.
pub fn quoted(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::from(quote);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// A float as the plugin writes it: the shortest digits that read back the same.
pub fn float_text(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sci = format!("{f:e}");
    let (mantissa, exp) = sci.split_once('e').expect("{:e} has an exponent");
    let exp: i32 = exp.parse().expect("an integer exponent");
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    if !(-4..16).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let dot = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
        let esign = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{first}{dot}e{esign}{:02}", exp.abs());
    }
    if exp < 0 {
        return format!("{sign}0.{}{digits}", "0".repeat((-exp - 1) as usize));
    }
    let point = exp as usize + 1;
    if digits.len() <= point {
        return format!("{sign}{digits}{}.0", "0".repeat(point - digits.len()));
    }
    format!("{sign}{}.{}", &digits[..point], &digits[point..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_read_as_in_python() {
        assert_eq!(str_of(&json!(null)), "None");
        assert_eq!(str_of(&json!([1, "a", 2.5, true])), "[1, 'a', 2.5, True]");
        assert_eq!(str_of(&json!({"a": 1.0})), "{'a': 1.0}");
        assert!(!truthy(&json!(0.0)) && truthy(&json!([0])) && !truthy(&json!({})));
        assert_eq!(strip("\x1f a \n"), "a");
        assert_eq!(key(&json!(true)).unwrap(), Some("1".into()));
        assert_eq!(key(&json!(70.0)).unwrap(), Some("70".into()));
        assert_eq!(key(&json!(70.5)).unwrap(), None);
        assert_eq!(key(&json!("70")).unwrap(), None);
        assert_eq!(key(&json!([70])).unwrap_err().name(), "TypeError");
        assert_eq!(lines(b"a\r\nb\rc\n\xff"), ["a", "b", "c", "\u{fffd}"]);
        assert!(
            eq(&json!(true), &json!(1)) && eq(&json!(2.0), &json!(2)) && !eq(&json!(""), &json!(0))
        );
        assert!(eq(&json!({"a": [1]}), &json!({"a": [1.0]})) && !eq(&json!(null), &json!(0)));
        assert_eq!(
            splitlines("a\r\nb\rc\x0bd\n\ne\n"),
            ["a", "b", "c", "d", "", "e"]
        );
        assert_eq!(splitlines(""), Vec::<&str>::new());
    }
}
