//! JavaScript semantics the output depends on. openapi-typescript is JavaScript: its output
//! carries `Number#toString` text, `Object.entries` key order, `JSON.stringify` and
//! `String#trim`. Matching them is what keeps the output byte-identical.

use serde_json::{Map, Number, Value};

/// `String(n)` for a JSON number, which JavaScript reads as an IEEE double.
pub fn number(n: &Number) -> String {
    float(n.as_f64().unwrap_or(f64::NAN))
}

/// `String(f)`: `-0` prints as `0`, like JavaScript.
pub fn float(f: f64) -> String {
    if f == 0.0 {
        return "0".to_owned();
    }
    let mut buffer = ryu_js::Buffer::new();
    buffer.format(f).to_owned()
}

/// `Object.entries(obj)` order: integer-like keys ascending, then the rest in insertion order.
pub fn entries(map: &Map<String, Value>) -> Vec<(&str, &Value)> {
    let mut indexed: Vec<(u32, &str, &Value)> = Vec::new();
    let mut named: Vec<(&str, &Value)> = Vec::with_capacity(map.len());
    for (key, value) in map {
        match array_index(key) {
            Some(index) => indexed.push((index, key, value)),
            None => named.push((key, value)),
        }
    }
    if indexed.is_empty() {
        return named;
    }
    indexed.sort_unstable_by_key(|(index, _, _)| *index);
    indexed
        .into_iter()
        .map(|(_, key, value)| (key, value))
        .chain(named)
        .collect()
}

/// A canonical array index (`"0"`, `"42"`, never `"042"`), below 2^32 - 1.
fn array_index(key: &str) -> Option<u32> {
    let bytes = key.as_bytes();
    if bytes.is_empty() || bytes.len() > 10 || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return None;
    }
    key.parse::<u64>()
        .ok()
        .filter(|&n| n < u64::from(u32::MAX))
        .map(|n| n as u32)
}

/// `JSON.stringify(value, null, 2)`.
pub fn stringify_pretty(value: &Value) -> String {
    let mut out = String::new();
    write_json(value, 0, &mut out);
    out
}

fn write_json(value: &Value, depth: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(f64::NAN);
            if f.is_finite() {
                out.push_str(&float(f))
            } else {
                out.push_str("null")
            }
        }
        Value::String(s) => quote_json_into(s, out),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline_indent(depth + 1, out);
                write_json(item, depth + 1, out);
            }
            newline_indent(depth, out);
            out.push(']');
        }
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (key, item)) in entries(map).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline_indent(depth + 1, out);
                quote_json_into(key, out);
                out.push_str(": ");
                write_json(item, depth + 1, out);
            }
            newline_indent(depth, out);
            out.push('}');
        }
    }
}

fn newline_indent(depth: usize, out: &mut String) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// `JSON.stringify(s)` for a string: non-ASCII stays as is.
pub fn quote_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    quote_json_into(s, &mut out);
    out
}

fn quote_json_into(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `String(value)` for what `addJSDocComment` does not hand to `JSON.stringify`.
pub fn to_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => number(n),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_owned(),
        // Arrays and objects go through `JSON.stringify` at the call sites.
        other => stringify_pretty(other),
    }
}

/// `String#trim`: JavaScript's whitespace and line terminators, not Rust's.
pub fn trim(s: &str) -> &str {
    s.trim_matches(is_js_whitespace)
}

pub fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// TypeScript's `isWhiteSpaceSingleLine`: indentation a comment line may start with.
pub fn is_single_line_whitespace(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\u{b}' | '\u{c}' | '\u{a0}' | '\u{85}' | '\u{1680}' | '\u{2000}'
            ..='\u{200b}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `String(Number(s)) === s`: the string is a number's canonical text.
pub fn is_canonical_number(s: &str) -> bool {
    match s.parse::<f64>() {
        Ok(f) => float(f) == s,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_print_like_javascript() {
        assert_eq!(float(1.0), "1");
        assert_eq!(float(-0.0), "0");
        assert_eq!(float(0.1), "0.1");
        assert_eq!(float(1e21), "1e+21");
        assert_eq!(float(-9007199254740991.0), "-9007199254740991");
    }

    #[test]
    fn entries_put_integer_keys_first() {
        let value = json!({ "default": 1, "404": 2, "200": 3, "2XX": 4, "007": 5 });
        let keys: Vec<&str> = entries(value.as_object().unwrap())
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        assert_eq!(keys, ["200", "404", "default", "2XX", "007"]);
    }

    #[test]
    fn stringify_matches_json_stringify() {
        let value = json!({ "b": [1, "x\n"], "a": {}, "1": null });
        assert_eq!(
            stringify_pretty(&value),
            "{\n  \"1\": null,\n  \"b\": [\n    1,\n    \"x\\n\"\n  ],\n  \"a\": {}\n}"
        );
    }

    #[test]
    fn canonical_numbers() {
        assert!(is_canonical_number("200"));
        assert!(is_canonical_number("0.5"));
        assert!(!is_canonical_number("007"));
        assert!(!is_canonical_number("1e3"));
        assert!(!is_canonical_number("2XX"));
        assert!(!is_canonical_number(""));
    }
}
