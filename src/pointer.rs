//! JSON pointers as openapi-typescript (via redocly) builds and reads them.

use serde_json::Value;

/// redocly `escapePointer`.
pub fn escape(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

/// redocly `unescapePointer`. An invalid percent-escape stays as written; JavaScript throws.
pub fn unescape(segment: &str) -> String {
    decode_uri_component(&segment.replace("~1", "/").replace("~0", "~"))
}

/// redocly `parseRef(ref).pointer`: the segments after `#/`, unescaped, empty ones dropped.
pub fn parse_ref(reference: &str) -> Vec<String> {
    let pointer = match reference.split_once("#/") {
        Some((_, pointer)) => pointer.split("#/").next().unwrap_or(pointer),
        None => "",
    };
    pointer
        .split('/')
        .map(unescape)
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// openapi-typescript `createRef([base, segment])`, for a `base` that is already a pointer.
pub fn join(base: &str, segment: &str) -> String {
    if segment.is_empty() {
        return base.to_owned();
    }
    let mut out = String::with_capacity(base.len() + segment.len() + 1);
    out.push_str(base);
    out.push('/');
    out.push_str(&escape(segment));
    out
}

/// openapi-typescript `resolveRef`: a falsy step fails, and a target that is itself a `$ref`
/// is followed, with cycles refused.
pub fn resolve<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    let mut visited: Vec<String> = Vec::new();
    let mut reference = reference.to_owned();
    loop {
        let segments = parse_ref(&reference);
        if segments.is_empty() {
            return None;
        }
        let mut node = root;
        for segment in &segments {
            node = step(node, segment).filter(|next| truthy(next))?;
        }
        match node.get("$ref").and_then(Value::as_str) {
            Some(next) if node.is_object() => {
                if visited.iter().any(|seen| seen == next) {
                    return None;
                }
                visited.push(next.to_owned());
                reference = next.to_owned();
            }
            _ => return Some(node),
        }
    }
}

fn step<'a>(node: &'a Value, segment: &str) -> Option<&'a Value> {
    match node {
        Value::Object(map) => map.get(segment),
        Value::Array(items) => segment.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    }
}

/// JavaScript truthiness of a JSON value.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

fn decode_uri_component(input: &str) -> String {
    if !input.contains('%') {
        return input.to_owned();
    }
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            decoded.push(hi << 4 | lo);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(decoded).unwrap_or_else(|_| input.to_owned())
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_refs() {
        assert_eq!(
            parse_ref("#/components/schemas/User"),
            ["components", "schemas", "User"]
        );
        assert_eq!(
            parse_ref("#/paths/~1users~1{id}/get"),
            ["paths", "/users/{id}", "get"]
        );
        assert_eq!(
            parse_ref("#/components/schemas/A%20B"),
            ["components", "schemas", "A B"]
        );
        assert!(parse_ref("User").is_empty());
    }

    #[test]
    fn joins_like_create_ref() {
        assert_eq!(join("#/paths", "/users/{id}"), "#/paths/~1users~1{id}");
        assert_eq!(join("#/paths", ""), "#/paths");
    }

    #[test]
    fn resolves_through_refs() {
        let spec = json!({
            "components": { "schemas": {
                "A": { "$ref": "#/components/schemas/B" },
                "B": { "type": "string" },
                "C": { "$ref": "#/components/schemas/C" },
            } }
        });
        assert_eq!(
            resolve(&spec, "#/components/schemas/A"),
            Some(&json!({ "type": "string" }))
        );
        assert_eq!(resolve(&spec, "#/components/schemas/C"), None);
        assert_eq!(resolve(&spec, "#/components/schemas/D"), None);
    }
}
