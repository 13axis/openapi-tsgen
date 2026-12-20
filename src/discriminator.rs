//! openapi-typescript's `scanDiscriminators` (`src/lib/utils.ts`). It runs on the bundled spec
//! before any transform, collects every discriminator by the pointer of the schema that owns
//! or inherits it, and patches the spec itself: each mapped schema gets the discriminator
//! property as a required single-value enum.
//!
//! The walk goes by path, re-reading each node from the root, because a patch made while
//! walking is seen by the rest of the walk in JavaScript, which walks the live object.

use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Map, Value};

use crate::js;
use crate::pointer::{self, truthy};

#[derive(Debug, Default)]
pub struct Discriminators {
    /// `ctx.discriminators.objects`: the discriminator object for a schema pointer.
    pub objects: FxHashMap<String, Value>,
    /// `ctx.discriminators.refsHandled`: schemas already given their discriminator property.
    pub refs_handled: FxHashSet<String>,
}

impl Discriminators {
    pub fn get(&self, reference: &str) -> Option<&Value> {
        self.objects.get(reference)
    }

    pub fn handled(&self, reference: &str) -> bool {
        self.refs_handled.contains(reference)
    }
}

/// `scanDiscriminators`: two walks over `root`, patching it.
pub fn scan(root: &mut Value) -> Discriminators {
    let mut found = Discriminators::default();
    // refsHandled is an array upstream; the order it is filled in never shows, only membership.
    walk(root, &mut Vec::new(), &mut |root, path| {
        collect(root, path, &mut found)
    });
    walk(root, &mut Vec::new(), &mut |root, path| {
        inherit(root, path, &mut found)
    });
    found
}

/// The first walk: record each discriminator, and patch the schemas a `oneOf` + discriminator
/// maps to, by the `oneOf` refs' names or by the explicit `mapping`.
fn collect(root: &mut Value, path: &[String], found: &mut Discriminators) {
    let node = get(root, path).expect("walked node");
    let Some(discriminator) = node.get("discriminator").cloned() else {
        return;
    };
    if !discriminator.get("propertyName").is_some_and(truthy) {
        return;
    }
    let reference = create_ref(path);
    found
        .objects
        .insert(reference.clone(), discriminator.clone());

    let Some(Value::Array(one_of)) = node.get("oneOf") else {
        return;
    };
    // `InternalDiscriminatorMapping`, keyed by the mapped schema's ref in insertion order.
    let mut mapping: Vec<Mapped> = Vec::new();
    for item in one_of {
        if let Some(Value::String(target)) = item.get("$ref") {
            // `$ref.split("/").pop()`: the last segment as written, not unescaped.
            let value = target.rsplit('/').next().unwrap_or_default();
            if !value.is_empty() {
                Mapped::slot(&mut mapping, target).inferred = Some(value.to_owned());
            }
        }
    }
    if let Some(Value::Object(explicit)) = discriminator.get("mapping") {
        for (value, target) in js::entries(explicit) {
            if !truthy(target) {
                continue;
            }
            let slot = Mapped::slot(&mut mapping, &js::to_string(target));
            if slot.defined.is_none() {
                // A defined value replaces the inferred one.
                slot.inferred = None;
                slot.defined = Some(Vec::new());
            }
            slot.defined.as_mut().unwrap().push(value.to_owned());
        }
    }
    let property = property_name(&discriminator);
    for Mapped {
        target,
        inferred,
        defined,
    } in mapping
    {
        if found.handled(&target) {
            continue;
        }
        let values = match (defined, inferred) {
            (Some(defined), _) => defined,
            (None, Some(inferred)) => vec![inferred],
            (None, None) => continue,
        };
        if patch_enum(root, &target, &values, &property) {
            found.refs_handled.insert(target);
        }
    }
}

/// One entry of `InternalDiscriminatorMapping`: the values a mapped schema gets.
struct Mapped {
    target: String,
    /// From the `oneOf` ref's last segment.
    inferred: Option<String>,
    /// From the discriminator's `mapping`, which wins.
    defined: Option<Vec<String>>,
}

impl Mapped {
    fn slot<'a>(mapping: &'a mut Vec<Mapped>, target: &str) -> &'a mut Mapped {
        let i = match mapping.iter().position(|m| m.target == target) {
            Some(i) => i,
            None => {
                mapping.push(Mapped {
                    target: target.to_owned(),
                    inferred: None,
                    defined: None,
                });
                mapping.len() - 1
            }
        };
        &mut mapping[i]
    }
}

/// The second walk: a schema whose `allOf` refs a discriminated schema inherits its
/// discriminator, and gets its enum patched in when the parent's mapping names it.
fn inherit(root: &mut Value, path: &[String], found: &mut Discriminators) {
    let node = get(root, path).expect("walked node");
    let Some(Value::Array(all_of)) = node.get("allOf") else {
        return;
    };
    let all_of = all_of.clone();
    let reference = create_ref(path);
    // A for..of over the live array also visits items a patch appends; those carry no $ref
    // or discriminator, so the snapshot taken here behaves the same.
    for item in &all_of {
        if !item.is_object() {
            continue;
        }
        if let Some(target) = item.get("$ref") {
            let target = js::to_string(target);
            // An unknown parent ends the whole allOf, not just this item.
            let Some(discriminator) = found.get(&target).cloned() else {
                return;
            };
            if let Some(Value::Object(mapping)) = discriminator.get("mapping") {
                let values: Vec<String> = js::entries(mapping)
                    .into_iter()
                    .filter(|(_, mapped)| mapped.as_str() == Some(reference.as_str()))
                    .map(|(value, _)| value.to_owned())
                    .collect();
                if !values.is_empty()
                    && patch_enum(root, &reference, &values, &property_name(&discriminator))
                {
                    found.refs_handled.insert(reference.clone());
                }
            }
            found.objects.insert(reference.clone(), discriminator);
        } else if let Some(discriminator) = item.get("discriminator")
            && discriminator.get("propertyName").is_some_and(truthy)
        {
            found
                .objects
                .insert(reference.clone(), discriminator.clone());
        }
    }
}

/// `patchDiscriminatorEnum`: append an object with the enum to an `allOf`, or set the enum
/// property on an object schema. False, and nothing changed, for anything else.
fn patch_enum(root: &mut Value, target: &str, values: &[String], property: &str) -> bool {
    let Some(path) = resolve_path(root, target) else {
        return false;
    };
    let Some(Value::Object(schema)) = get_mut(root, &path) else {
        return false;
    };
    let values: Vec<Value> = values.iter().map(|v| Value::from(v.as_str())).collect();
    match schema.get_mut("allOf") {
        Some(Value::Array(all_of)) => {
            let mut properties = Map::new();
            properties.insert(property.to_owned(), discriminator_enum(values, None));
            let mut added = Map::new();
            added.insert("type".to_owned(), Value::from("object"));
            added.insert("required".to_owned(), Value::from(vec![property]));
            added.insert("properties".to_owned(), Value::Object(properties));
            all_of.push(Value::Object(added));
            return true;
        }
        Some(all_of) if truthy(all_of) => return false, // `.push` would throw upstream
        _ => {}
    }
    if schema.get("type").and_then(Value::as_str) != Some("object") {
        return false;
    }
    if !schema.get("properties").is_some_and(truthy) {
        schema.insert("properties".to_owned(), Value::Object(Map::new()));
    }
    match schema.get_mut("required") {
        Some(Value::Array(required)) => {
            if !required.iter().any(|r| r.as_str() == Some(property)) {
                required.push(Value::from(property));
            }
        }
        Some(required) if truthy(required) => {}
        _ => {
            schema.insert("required".to_owned(), Value::from(vec![property]));
        }
    }
    let Some(Value::Object(properties)) = schema.get_mut("properties") else {
        return true;
    };
    let previous = properties.get(property);
    let replaced = discriminator_enum(values, previous);
    properties.insert(property.to_owned(), replaced);
    true
}

/// `createDiscriminatorEnum`.
fn discriminator_enum(values: Vec<Value>, previous: Option<&Value>) -> Value {
    let description = match previous
        .and_then(|p| p.get("description"))
        .filter(|d| truthy(d))
    {
        Some(description) => format!(
            "{} (enum property replaced by openapi-typescript)",
            js::to_string(description)
        ),
        None => "discriminator enum property added by openapi-typescript".to_owned(),
    };
    let mut schema = Map::new();
    schema.insert("type".to_owned(), Value::from("string"));
    schema.insert("enum".to_owned(), Value::Array(values));
    schema.insert("description".to_owned(), Value::from(description));
    Value::Object(schema)
}

fn property_name(discriminator: &Value) -> String {
    discriminator
        .get("propertyName")
        .map(js::to_string)
        .unwrap_or_default()
}

/// `createRef(path)` for a walk path.
fn create_ref(path: &[String]) -> String {
    path.iter().fold("#".to_owned(), |base, segment| {
        pointer::join(&base, segment)
    })
}

/// The path of the node `resolveRef` lands on, following `$ref` chains.
fn resolve_path(root: &Value, reference: &str) -> Option<Vec<String>> {
    let mut visited: Vec<String> = Vec::new();
    let mut reference = reference.to_owned();
    loop {
        let segments = pointer::parse_ref(&reference);
        if segments.is_empty() {
            return None;
        }
        // Every step must be truthy, as `node[key]` is tested upstream.
        let node = segments.iter().try_fold(root, |node, segment| {
            get(node, std::slice::from_ref(segment)).filter(|next| truthy(next))
        })?;
        match node.get("$ref").and_then(Value::as_str) {
            Some(next) if node.is_object() => {
                if visited.iter().any(|seen| seen == next) {
                    return None;
                }
                visited.push(next.to_owned());
                reference = next.to_owned();
            }
            _ => return Some(segments),
        }
    }
}

fn get<'a>(root: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(root, |node, segment| match node {
        Value::Object(map) => map.get(segment),
        Value::Array(items) => segment.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    })
}

fn get_mut<'a>(root: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    path.iter().try_fold(root, |node, segment| match node {
        Value::Object(map) => map.get_mut(segment),
        Value::Array(items) => segment
            .parse::<usize>()
            .ok()
            .and_then(move |i| items.get_mut(i)),
        _ => None,
    })
}

/// openapi-typescript's `walk`: the callback sees every object (not arrays) before its
/// children; keys are read after the callback, in `Object.keys` order.
fn walk(root: &mut Value, path: &mut Vec<String>, visit: &mut dyn FnMut(&mut Value, &[String])) {
    match get(root, path) {
        Some(Value::Array(_)) => {
            let mut i = 0;
            // `i < obj.length` is read on every turn.
            while matches!(get(root, path), Some(Value::Array(items)) if i < items.len()) {
                path.push(i.to_string());
                walk(root, path, visit);
                path.pop();
                i += 1;
            }
        }
        Some(Value::Object(_)) => {
            visit(root, path);
            let keys: Vec<String> = match get(root, path) {
                Some(Value::Object(map)) => js::entries(map)
                    .into_iter()
                    .map(|(key, _)| key.to_owned())
                    .collect(),
                _ => return,
            };
            for key in keys {
                path.push(key);
                walk(root, path, visit);
                path.pop();
            }
        }
        _ => {}
    }
}
