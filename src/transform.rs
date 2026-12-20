//! A port of openapi-typescript 7's transforms (`src/transform/*`). Each function names the
//! one it mirrors; the quirks are kept on purpose, since the goal is the same output.

use rustc_hash::FxHashSet;
use serde_json::{Map, Value};

use crate::discriminator::Discriminators;
use crate::error::Error;
use crate::js;
use crate::pointer::{self, truthy};
use crate::ts::{self, Key, Member, MemberKind, Ty};

pub const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];
const COMPONENT_KINDS: [&str; 6] = [
    "schemas",
    "responses",
    "parameters",
    "requestBodies",
    "headers",
    "pathItems",
];
const PARAMETER_LOCATIONS: [&str; 4] = ["query", "header", "path", "cookie"];

/// What openapi-typescript appends after the roots (`ctx.injectFooter`), in insertion order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Footer {
    Operations,
    WithRequired,
}

pub struct Ctx<'a> {
    pub root: &'a Value,
    pub default_non_nullable: bool,
    pub footer: Vec<Footer>,
    pub operations: Vec<Member>,
    operation_ids: FxHashSet<String>,
    discriminators: Discriminators,
}

type Result<T> = std::result::Result<T, Error>;

impl<'a> Ctx<'a> {
    pub fn new(root: &'a Value, default_non_nullable: bool) -> Self {
        Ctx {
            root,
            default_non_nullable,
            footer: Vec::new(),
            operations: Vec::new(),
            operation_ids: FxHashSet::default(),
            discriminators: Discriminators::default(),
        }
    }

    /// The result of `discriminator::scan` over `root`.
    pub fn with_discriminators(mut self, discriminators: Discriminators) -> Self {
        self.discriminators = discriminators;
        self
    }

    fn inject(&mut self, item: Footer) {
        if !self.footer.contains(&item) {
            self.footer.push(item);
        }
    }

    pub fn resolve(&self, reference: &str) -> Option<&'a Value> {
        pointer::resolve(self.root, reference)
    }

    // ---- schema-object.ts ------------------------------------------------------------------

    /// `transformSchemaObject` / `transformSchemaObjectWithComposition`.
    pub fn schema(&mut self, node: &Value, path: &str) -> Result<Ty> {
        if !truthy(node) {
            return Ok(Ty::Never);
        }
        let obj = match node {
            Value::Bool(true) => return Ok(Ty::Unknown),
            Value::Object(obj) => obj,
            Value::Array(_) => {
                return Err(Error::invalid(
                    path,
                    "Expected SchemaObject, received Array",
                ));
            }
            _ => return Err(Error::invalid(path, "Expected SchemaObject")),
        };
        if let Some(reference) = obj.get("$ref") {
            return reference_type(reference, None, path);
        }
        if let Some(value) = obj.get("const").filter(|value| !value.is_null()) {
            return Ok(literal(value));
        }
        if let Some(Value::Array(values)) = obj.get("enum") {
            let object_type = obj.get("type").is_some_and(|t| t == "object");
            if !object_type
                && !obj.contains_key("properties")
                && !obj.contains_key("additionalProperties")
            {
                let mut types: Vec<Ty> = values.iter().map(literal).collect();
                let null_type = matches!(obj.get("type"), Some(Value::Array(types)) if types.iter().any(|t| t == "null"));
                if null_type || obj.get("nullable").is_some_and(truthy) {
                    types.push(Ty::Null);
                }
                return Ok(ts::union(types));
            }
        }

        let core = self.schema_core(obj, path)?;
        let all_of = self.all_of(items(obj, "allOf", path)?, obj.get("required"), path)?;
        let mut final_type = None;
        if core.is_some() || !all_of.is_empty() {
            let all_of = if all_of.is_empty() {
                None
            } else {
                Some(ts::intersection(all_of))
            };
            final_type = Some(ts::intersection(core.into_iter().chain(all_of).collect()));
        }
        let any_of = self.compositions(items(obj, "anyOf", path)?, "anyOf", path)?;
        if !any_of.is_empty() {
            final_type = Some(ts::union(final_type.into_iter().chain(any_of).collect()));
        }
        let one_of_source = match obj.get("oneOf") {
            Some(one_of) if truthy(one_of) => items_of(one_of, path)?,
            _ if obj.get("type").is_some_and(|t| t == "object") => match obj.get("enum") {
                Some(values) if truthy(values) => items_of(values, path)?,
                _ => &[],
            },
            _ => &[],
        };
        let one_of = self.compositions(one_of_source, "oneOf", path)?;
        if !one_of.is_empty() {
            final_type = Some(if one_of.iter().all(Ty::is_primitive) {
                ts::union(final_type.into_iter().chain(one_of).collect())
            } else {
                ts::intersection(final_type.into_iter().chain([ts::union(one_of)]).collect())
            });
        }
        let final_type = final_type.unwrap_or_else(|| {
            if obj.contains_key("type") {
                Ty::record(Ty::String, Ty::Never)
            } else {
                Ty::Unknown
            }
        });
        if final_type != Ty::Unknown && obj.get("nullable").is_some_and(truthy) {
            // `tsNullable`: a plain union node, not deduped.
            return Ok(Ty::Union(vec![final_type, Ty::Null]));
        }
        Ok(final_type)
    }

    /// `collectUnionCompositions`.
    fn compositions(&mut self, items: &[Value], key: &str, path: &str) -> Result<Vec<Ty>> {
        let mut out = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let item_path = pointer::join(&pointer::join(path, key), &index.to_string());
            out.push(self.schema(item, &item_path)?);
        }
        Ok(out)
    }

    /// `collectAllOfCompositions`: a discriminated item is `Omit<>`ed of its discriminator
    /// property, which the child declares itself.
    fn all_of(&mut self, items: &[Value], required: Option<&Value>, path: &str) -> Result<Vec<Ty>> {
        let required = string_array(required);
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let reference = item.get("$ref").filter(|_| item.is_object());
            let ty = match reference {
                Some(reference) => {
                    let mut ty = self.schema(item, path)?;
                    let resolved = reference.as_str().and_then(|r| self.resolve(r));
                    if let Some(Value::Object(resolved)) = resolved
                        && resolved.contains_key("properties")
                        // Its discriminator property was already added as required.
                        && !self.discriminators.handled(&js::to_string(reference))
                    {
                        let properties = resolved.get("properties");
                        let valid: Vec<&str> = required
                            .iter()
                            .copied()
                            .filter(|key| properties.and_then(|p| p.get(*key)).is_some_and(truthy))
                            .collect();
                        if !valid.is_empty() {
                            let keys = valid
                                .iter()
                                .map(|key| Ty::Literal(js::quote_json(key)))
                                .collect();
                            ty = Ty::Ref("WithRequired".to_owned(), vec![ty, ts::union(keys)]);
                            self.inject(Footer::WithRequired);
                        }
                    }
                    ty
                }
                None => {
                    let mut item_required: Vec<Value> =
                        required.iter().map(|key| Value::from(*key)).collect();
                    if let Some(Value::Array(own)) = item.get("required") {
                        item_required.extend(own.iter().cloned());
                    }
                    let mut copy = item.as_object().cloned().unwrap_or_default();
                    copy.insert("required".to_owned(), Value::Array(item_required));
                    self.schema(&Value::Object(copy), path)?
                }
            };
            let discriminator = reference
                .and_then(|r| self.discriminators.get(&js::to_string(r)))
                .or_else(|| item.get("discriminator").filter(|d| truthy(d)));
            out.push(match discriminator {
                // `tsOmit(type, [propertyName])`
                Some(discriminator) => {
                    let key = discriminator
                        .get("propertyName")
                        .map_or(Ty::Undefined, literal);
                    Ty::Ref("Omit".to_owned(), vec![ty, ts::union(vec![key])])
                }
                None => ty,
            });
        }
        Ok(out)
    }

    /// `transformSchemaObjectCore`.
    fn schema_core(&mut self, obj: &Map<String, Value>, path: &str) -> Result<Option<Ty>> {
        if let Some(schema_type) = obj.get("type").filter(|t| truthy(t)) {
            match schema_type {
                Value::String(name) => match name.as_str() {
                    "null" => return Ok(Some(Ty::Null)),
                    "string" => return Ok(Some(Ty::String)),
                    "number" | "integer" => return Ok(Some(Ty::Number)),
                    "boolean" => return Ok(Some(Ty::Boolean)),
                    "array" => return self.array(obj, path).map(Some),
                    _ => {}
                },
                Value::Array(types) => return self.type_array(obj, types, path).map(Some),
                _ => {}
            }
        }

        let mut members = Vec::new();
        // A schema composed with allOf/anyOf that inherits a discriminator declares its value,
        // unless the scan already patched it in or the discriminator is its own (for children).
        let composed = ["allOf", "anyOf"]
            .iter()
            .any(|k| obj.get(*k).is_some_and(truthy));
        if composed
            && !obj.get("discriminator").is_some_and(truthy)
            && !self.discriminators.handled(path)
            && let Some(discriminator) = self.discriminators.get(path)
        {
            members.push(discriminator_property(discriminator, path));
        }
        let properties = obj
            .get("properties")
            .and_then(Value::as_object)
            .filter(|p| !p.is_empty());
        let additional = obj.get("additionalProperties");
        let pattern = obj.get("patternProperties");
        let defs = obj.get("$defs");
        if properties.is_none()
            && !additional.is_some_and(truthy)
            && !pattern.is_some_and(truthy)
            && !defs.is_some_and(truthy)
        {
            return Ok((!members.is_empty()).then_some(Ty::Object(members)));
        }

        if let Some(properties) = properties {
            for (key, value) in js::entries(properties) {
                if !(value.is_object() || value.is_boolean() || value.is_null()) {
                    return Err(Error::invalid(
                        path,
                        format!("invalid property {key}. Expected Schema Object or boolean"),
                    ));
                }
                let reference = value.get("$ref").filter(|r| truthy(r));
                let read_only = value.get("readOnly").is_some_and(truthy);
                let has_default = value.get("default").is_some();
                let required = includes(obj.get("required"), key);
                let default_required = has_default
                    && self.default_non_nullable
                    && !path.contains("parameters")
                    && !path.contains("requestBody")
                    && !path.contains("requestBodies");
                let ty = match reference {
                    Some(reference) => reference_type(reference, None, path)?,
                    None => self.schema(value, &pointer::join(path, key))?,
                };
                members.push(Member {
                    doc: doc(value),
                    kind: MemberKind::Property {
                        readonly: read_only,
                        name: Key::new(key),
                        optional: !(required || default_required),
                        ty,
                    },
                });
            }
        }

        if let Some(Value::Object(defs)) = defs
            && !defs.is_empty()
        {
            let mut def_members = Vec::with_capacity(defs.len());
            for (key, value) in js::entries(defs) {
                let read_only = value.get("readOnly").is_some_and(truthy);
                let ty = self.schema(value, &pointer::join(&pointer::join(path, "$defs"), key))?;
                def_members.push(
                    Member::property(key, false, ty)
                        .readonly(read_only)
                        .with_doc(doc(value)),
                );
            }
            members.push(Member::property("$defs", false, Ty::Object(def_members)));
        }

        let (explicit, implicit) = match additional {
            Some(Value::Object(map)) => (!map.is_empty(), map.is_empty()),
            Some(Value::Array(list)) => (!list.is_empty(), list.is_empty()),
            Some(Value::Bool(true)) => (false, true),
            _ => (false, false),
        };
        let mut index_types = Vec::new();
        if explicit {
            index_types.push(self.schema(additional.unwrap(), path)?);
        }
        if implicit {
            index_types.push(Ty::Unknown);
        }
        if let Some(Value::Object(patterns)) = pattern
            && !patterns.is_empty()
        {
            for (_, value) in js::entries(patterns) {
                index_types.push(self.schema(value, path)?);
            }
        }
        if index_types.is_empty() {
            return Ok((!members.is_empty()).then_some(Ty::Object(members)));
        }
        let index = Member {
            doc: None,
            kind: MemberKind::Index {
                readonly: false,
                param: "key",
                key: Ty::String,
                ty: ts::union(index_types),
            },
        };
        let mut parts = Vec::with_capacity(2);
        if !members.is_empty() {
            parts.push(Ty::Object(members));
        }
        parts.push(Ty::Object(vec![index]));
        Ok(Some(ts::intersection(parts)))
    }

    fn array(&mut self, obj: &Map<String, Value>, path: &str) -> Result<Ty> {
        let prefix = obj.get("prefixItems");
        let items = obj.get("items");
        let mut item_type = Ty::Unknown;
        if prefix.is_some_and(truthy) || items.is_some_and(Value::is_array) {
            let list = match prefix {
                Some(prefix) if !prefix.is_null() => prefix,
                _ => items.unwrap_or(&Value::Null),
            };
            let mut elements = Vec::new();
            for item in items_of(list, path)? {
                elements.push(self.schema(item, path)?);
            }
            item_type = Ty::Tuple(elements);
        } else if let Some(items) = items.filter(|items| truthy(items)) {
            item_type = if items.get("type").is_some_and(|t| t == "array") {
                Ty::Array(Box::new(self.schema(items, path)?))
            } else {
                self.schema(items, path)?
            };
        }
        Ok(match item_type {
            Ty::Tuple(_) | Ty::Array(_) => item_type,
            other => Ty::Array(Box::new(other)),
        })
    }

    fn type_array(&mut self, obj: &Map<String, Value>, types: &[Value], path: &str) -> Result<Ty> {
        let one_of = match obj.get("oneOf") {
            Some(Value::Array(one_of)) => Some(one_of),
            _ => None,
        };
        let mut out = Vec::with_capacity(types.len());
        for t in types {
            if let Some(one_of) = one_of {
                let primitive = matches!(
                    t.as_str(),
                    Some("boolean" | "string" | "number" | "integer" | "null")
                );
                if primitive
                    && one_of
                        .iter()
                        .any(|o| o.is_object() && o.get("type") == Some(t))
                {
                    continue;
                }
            }
            if t == "null" || t.is_null() {
                out.push(Ty::Null);
                continue;
            }
            let mut copy = obj.clone();
            copy.insert("type".to_owned(), t.clone());
            if one_of.is_some() {
                // `{ ...schema, type, oneOf: undefined }`: don't stack oneOf transforms
                copy.shift_remove("oneOf");
            }
            out.push(self.schema(&Value::Object(copy), path)?);
        }
        Ok(ts::union(out))
    }

    // ---- paths-object.ts, path-item-object.ts ------------------------------------------------

    pub fn paths(&mut self, paths: &Map<String, Value>) -> Result<Vec<Member>> {
        let mut members = Vec::with_capacity(paths.len());
        for (url, item) in js::entries(paths) {
            if !item.is_object() {
                continue;
            }
            if let Some(reference) = item.get("$ref") {
                members.push(
                    Member::property(url, false, reference_type(reference, None, url)?)
                        .with_doc(doc(item)),
                );
                continue;
            }
            let ty = self.path_item(item, &pointer::join("#/paths", url))?;
            members.push(Member::property(url, false, ty));
        }
        Ok(members)
    }

    pub fn webhooks(&mut self, webhooks: &Map<String, Value>) -> Result<Vec<Member>> {
        let mut members = Vec::with_capacity(webhooks.len());
        for (name, item) in js::entries(webhooks) {
            let ty = self.path_item(item, &pointer::join("#/webhooks", name))?;
            members.push(Member::property(name, false, ty));
        }
        Ok(members)
    }

    /// `transformPathItemObject`.
    pub(crate) fn path_item(&mut self, item: &Value, path: &str) -> Result<Ty> {
        let shared = field_items(item, "parameters", path)?;
        let mut members = vec![self.parameters(shared, &pointer::join(path, "parameters"))?];
        for method in METHODS {
            let operation = match item.get(method) {
                Some(operation) if truthy(operation) => operation,
                _ => {
                    members.push(Member::property(method, true, Ty::Never));
                    continue;
                }
            };
            let operation_path = pointer::join(path, method);
            let ty = if let Some(reference) = operation.get("$ref") {
                reference_type(reference, None, &operation_path)?
            } else {
                let parameters = self.merged_parameters(shared, operation, &operation_path)?;
                match operation.get("operationId").filter(|id| truthy(id)) {
                    Some(id) => {
                        let id = js::to_string(id).replace('#', "/");
                        let ty = reference_type(
                            &Value::from(pointer::join("#/operations", &id)),
                            None,
                            &operation_path,
                        )?;
                        self.inject_operation(&id, operation, &parameters, &operation_path)?;
                        ty
                    }
                    None => Ty::Object(self.operation(operation, &parameters, &operation_path)?),
                }
            };
            members.push(Member::property(method, false, ty).with_doc(doc(operation)));
        }
        Ok(Ty::Object(members))
    }

    /// Path-level and operation-level parameters keyed by `{in}-{name}`; an operation's own
    /// parameter replaces a shared one in place.
    fn merged_parameters(
        &self,
        shared: &[Value],
        operation: &Value,
        path: &str,
    ) -> Result<Vec<Value>> {
        let own = field_items(operation, "parameters", path)?;
        let mut keyed: Vec<(String, &Value)> = Vec::with_capacity(shared.len() + own.len());
        for parameter in shared.iter().chain(own) {
            let resolved = match parameter.get("$ref") {
                Some(reference) => reference.as_str().and_then(|r| self.resolve(r)),
                None => Some(parameter),
            };
            let field = |name: &str| {
                resolved
                    .and_then(|p| p.get(name))
                    .map_or_else(|| "undefined".to_owned(), js::to_string)
            };
            let key = format!("{}-{}", field("in"), field("name"));
            match keyed.iter_mut().find(|(existing, _)| *existing == key) {
                Some(slot) => slot.1 = parameter,
                None => keyed.push((key, parameter)),
            }
        }
        Ok(keyed
            .into_iter()
            .map(|(_, parameter)| parameter.clone())
            .collect())
    }

    /// `injectOperationObject`.
    fn inject_operation(
        &mut self,
        id: &str,
        operation: &Value,
        parameters: &[Value],
        path: &str,
    ) -> Result<()> {
        if !self.operation_ids.insert(id.to_owned()) {
            return Err(Error::DuplicateOperationId(id.to_owned()));
        }
        self.inject(Footer::Operations);
        let members = self.operation(operation, parameters, path)?;
        self.operations
            .push(Member::property(id, false, Ty::Object(members)));
        Ok(())
    }

    // ---- operation-object.ts, parameters-array.ts ----------------------------------------------

    /// `transformOperationObject`.
    pub(crate) fn operation(
        &mut self,
        operation: &Value,
        parameters: &[Value],
        path: &str,
    ) -> Result<Vec<Member>> {
        let mut members = vec![self.parameters(parameters, path)?];
        match operation.get("requestBody").filter(|body| truthy(body)) {
            Some(body) => {
                let (ty, resolved) = match body.get("$ref") {
                    Some(reference) => (
                        reference_type(reference, None, path)?,
                        reference.as_str().and_then(|r| self.resolve(r)),
                    ),
                    None => (
                        self.request_body(body, &pointer::join(path, "requestBody"))?,
                        Some(body),
                    ),
                };
                let required = resolved.and_then(|b| b.get("required")).is_some_and(truthy);
                members.push(Member::property("requestBody", !required, ty).with_doc(doc(body)));
            }
            None => members.push(Member::property("requestBody", true, Ty::Never)),
        }
        let responses = match operation.get("responses") {
            Some(Value::Object(responses)) => self.responses(responses, path)?,
            _ => Ty::Never,
        };
        members.push(Member::property("responses", false, responses));
        Ok(members)
    }

    /// `transformParametersArray`: always one `parameters` member.
    fn parameters(&mut self, parameters: &[Value], path: &str) -> Result<Member> {
        let resolved: Vec<(&Value, Option<&Value>)> = parameters
            .iter()
            .map(|original| match original.get("$ref") {
                Some(reference) => (original, reference.as_str().and_then(|r| self.resolve(r))),
                None => (original, Some(original)),
            })
            .collect();
        let mut locations = Vec::with_capacity(PARAMETER_LOCATIONS.len());
        for location in PARAMETER_LOCATIONS {
            let mut members = Vec::new();
            for (original, resolved) in &resolved {
                let Some(resolved) = resolved else { continue };
                if resolved.get("in").and_then(Value::as_str) != Some(location) {
                    continue;
                }
                let name = resolved
                    .get("name")
                    .map(js::to_string)
                    .unwrap_or_else(|| "undefined".to_owned());
                let optional = location != "path" && !resolved.get("required").is_some_and(truthy);
                let ty = match original.get("$ref") {
                    Some(reference) => reference_type(reference, Some(resolved), path)?,
                    None => {
                        let parameter_path = pointer::join(
                            &pointer::join(&pointer::join(path, "parameters"), location),
                            &name,
                        );
                        self.parameter(resolved, &parameter_path)?
                    }
                };
                members.push(Member::property(&name, optional, ty).with_doc(doc(resolved)));
            }
            let optional = members.iter().all(Member::is_optional);
            let ty = if members.is_empty() {
                Ty::Never
            } else {
                Ty::Object(members)
            };
            locations.push(Member::property(location, optional, ty));
        }
        Ok(Member::property("parameters", false, Ty::Object(locations)))
    }

    /// `transformParameterObject`.
    fn parameter(&mut self, parameter: &Value, path: &str) -> Result<Ty> {
        match parameter.get("schema") {
            Some(schema) if truthy(schema) => self.schema(schema, path),
            _ => Ok(Ty::String),
        }
    }

    // ---- request-body-object.ts, responses-object.ts, response-object.ts ----------------------

    /// `transformRequestBodyObject`.
    pub(crate) fn request_body(&mut self, body: &Value, path: &str) -> Result<Ty> {
        let mut members = Vec::new();
        if let Some(Value::Object(content)) = body.get("content") {
            for (content_type, media) in js::entries(content) {
                let media_path = pointer::join(&pointer::join(path, "content"), content_type);
                let ty = if media.get("$ref").is_some() {
                    self.schema(media, &media_path)?
                } else {
                    self.media_type(media, &media_path)?
                };
                members.push(Member::property(content_type, false, ty).with_doc(doc(media)));
            }
        }
        if members.is_empty() {
            members.push(Member::property("*/*", true, Ty::Never));
        }
        Ok(Ty::Object(vec![Member::property(
            "content",
            false,
            Ty::Object(members),
        )]))
    }

    /// `transformMediaTypeObject`.
    fn media_type(&mut self, media: &Value, path: &str) -> Result<Ty> {
        match media.get("schema") {
            Some(schema) if truthy(schema) => self.schema(schema, path),
            _ => Ok(Ty::Unknown),
        }
    }

    /// `transformResponsesObject`.
    fn responses(&mut self, responses: &Map<String, Value>, path: &str) -> Result<Ty> {
        let mut members = Vec::with_capacity(responses.len());
        for (code, response) in js::entries(responses) {
            let ty = match response.get("$ref") {
                Some(reference) => reference_type(reference, None, path)?,
                None => self.response(
                    response,
                    &pointer::join(&pointer::join(path, "responses"), code),
                )?,
            };
            members.push(Member::property(code, false, ty).with_doc(doc(response)));
        }
        Ok(if members.is_empty() {
            Ty::Never
        } else {
            Ty::Object(members)
        })
    }

    /// `transformResponseObject`.
    pub(crate) fn response(&mut self, response: &Value, path: &str) -> Result<Ty> {
        let mut headers = Vec::new();
        if let Some(Value::Object(declared)) = response.get("headers") {
            for (name, header) in js::entries(declared) {
                let optional =
                    !(header.get("$ref").is_some() || header.get("required").is_some_and(truthy));
                let ty = match header.get("$ref") {
                    Some(reference) => reference_type(reference, None, path)?,
                    None => self.header(
                        header,
                        &pointer::join(&pointer::join(path, "headers"), name),
                    )?,
                };
                headers.push(Member::property(name, optional, ty).with_doc(doc(header)));
            }
        }
        headers.push(Member {
            doc: None,
            kind: MemberKind::Index {
                readonly: false,
                param: "name",
                key: Ty::String,
                ty: Ty::Unknown,
            },
        });
        let mut members = vec![Member::property("headers", false, Ty::Object(headers))];

        let mut content = Vec::new();
        if let Some(Value::Object(declared)) = response.get("content") {
            for (content_type, media) in js::entries(declared) {
                let media_path = pointer::join(&pointer::join(path, "content"), content_type);
                let ty = self.media_type(media, &media_path)?;
                content.push(Member::property(content_type, false, ty).with_doc(doc(media)));
            }
        }
        members.push(if content.is_empty() {
            Member::property("content", true, Ty::Never)
        } else {
            Member::property("content", false, Ty::Object(content))
        });
        Ok(Ty::Object(members))
    }

    /// `transformHeaderObject`.
    pub(crate) fn header(&mut self, header: &Value, path: &str) -> Result<Ty> {
        if let Some(schema) = header.get("schema").filter(|s| truthy(s)) {
            return self.schema(schema, path);
        }
        if let Some(Value::Object(content)) = header.get("content").filter(|c| truthy(c)) {
            let mut members = Vec::new();
            for (content_type, media) in js::entries(content) {
                let media_path = format!("{path}/{}", pointer::escape(content_type));
                let ty = if media.get("$ref").is_some() {
                    self.schema(media, &media_path)?
                } else {
                    self.media_type(media, &media_path)?
                };
                members.push(Member::property(content_type, false, ty).with_doc(doc(media)));
            }
            return Ok(Ty::Object(members));
        }
        Ok(Ty::Unknown)
    }

    // ---- components-object.ts -------------------------------------------------------------------

    pub fn components(&mut self, components: &Map<String, Value>) -> Result<Vec<Member>> {
        let mut members = Vec::with_capacity(COMPONENT_KINDS.len());
        for kind in COMPONENT_KINDS {
            let mut items = Vec::new();
            if let Some(Value::Object(entries)) = components.get(kind).filter(|v| truthy(v)) {
                for (name, item) in js::entries(entries) {
                    let path = pointer::join(&pointer::join("#/components", kind), name);
                    let ty = match kind {
                        "schemas" => self.schema(item, &path)?,
                        "responses" => self.response(item, &path)?,
                        "parameters" => self.parameter(item, &path)?,
                        "requestBodies" => self.request_body(item, &path)?,
                        "headers" => self.header(item, &path)?,
                        _ => self.path_item(item, &path)?,
                    };
                    items.push(Member::property(name, false, ty).with_doc(doc(item)));
                }
            }
            let ty = if items.is_empty() {
                Ty::Never
            } else {
                Ty::Object(items)
            };
            members.push(Member::property(kind, false, ty));
        }
        Ok(members)
    }
}

/// `oapiRef`: a `$ref` as an indexed access type. Refs into a parameter end on its location
/// and name when the resolved parameter is given.
pub fn reference_type(reference: &Value, resolved: Option<&Value>, path: &str) -> Result<Ty> {
    let reference = reference
        .as_str()
        .ok_or_else(|| Error::invalid(path, "$ref must be a string"))?;
    if !reference.starts_with('#') {
        return Err(Error::Unsupported {
            path: path.to_owned(),
            feature: "an external $ref",
        });
    }
    let segments = pointer::parse_ref(reference);
    let Some((root, rest)) = segments.split_first() else {
        return Err(Error::invalid(
            path,
            format!("Error parsing $ref: {reference}. Is this a valid $ref?"),
        ));
    };
    let parameter = resolved.filter(|p| p.get("$ref").is_none() && p.get("in").is_some_and(truthy));
    let leading = rest.len().min(2);
    let mut index: Vec<String> = rest[..leading].to_vec();
    let tail = &rest[leading..];
    for (i, segment) in tail.iter().enumerate() {
        if segment == "properties" {
            continue;
        }
        match parameter {
            Some(parameter) if i + 1 == tail.len() => {
                index.push(parameter.get("in").map(js::to_string).unwrap_or_default());
                index.push(parameter.get("name").map(js::to_string).unwrap_or_default());
            }
            _ => index.push(segment.clone()),
        }
    }
    let base = Ty::named(root);
    Ok(if index.is_empty() {
        base
    } else {
        base.index(index)
    })
}

/// `createDiscriminatorProperty`: `propertyName: "Value"`, the value being the schema's name
/// (the path's last segment), or the mapping key that points at it.
fn discriminator_property(discriminator: &Value, path: &str) -> Member {
    let mut value = pointer::parse_ref(path).pop().unwrap_or_default();
    if let Some(Value::Object(mapping)) = discriminator.get("mapping") {
        let matched = js::entries(mapping).into_iter().find(|(_, target)| {
            let target = js::to_string(target);
            match target.strip_prefix('#') {
                None => target == value,
                Some(_) => pointer::parse_ref(&target).pop().as_deref() == Some(value.as_str()),
            }
        });
        if let Some((key, _)) = matched {
            value = key.to_owned();
        }
    }
    let name = discriminator
        .get("propertyName")
        .map(js::to_string)
        .unwrap_or_default();
    Member::property(&name, false, literal(&Value::from(value)))
}

/// `tsLiteral`.
pub fn literal(value: &Value) -> Ty {
    match value {
        Value::String(s) => Ty::Literal(js::quote_json(s)),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(f64::NAN);
            if f < 0.0 {
                Ty::Literal(format!("-{}", js::float(-f)))
            } else {
                Ty::Literal(js::float(f))
            }
        }
        Value::Bool(b) => Ty::Literal(b.to_string()),
        Value::Null => Ty::Null,
        Value::Array(items) if items.is_empty() => Ty::Array(Box::new(Ty::Never)),
        Value::Array(items) => Ty::Tuple(items.iter().map(literal).collect()),
        Value::Object(map) if map.is_empty() => Ty::record(Ty::String, Ty::Never),
        Value::Object(map) => Ty::Object(
            js::entries(map)
                .into_iter()
                .map(|(key, item)| Member::property(key, false, literal(item)))
                .collect(),
        ),
    }
}

/// `addJSDocComment`: the comment text, or `None` when there is nothing to say.
pub fn doc(node: &Value) -> Option<String> {
    let obj = node.as_object()?;
    let mut lines: Vec<String> = Vec::new();
    for field in ["title", "summary"] {
        if let Some(value) = obj.get(field).filter(|v| truthy(v)) {
            lines.push(line_breaks(js::trim(&js::to_string(value))));
        }
    }
    if let Some(format) = obj.get("format").filter(|v| truthy(v)) {
        lines.push(format!("Format: {}", js::to_string(format)));
    }
    if obj.get("deprecated").is_some_and(truthy) {
        lines.push("@deprecated".to_owned());
    }
    for field in ["description", "default", "example"] {
        let Some(value) = obj.get(field) else {
            continue;
        };
        if field == "description" && value == "" {
            continue;
        }
        lines.push(format!(
            "@{field} {}",
            line_breaks(js::trim(&serialize(value)))
        ));
    }
    if let Some(Value::Array(examples)) = obj.get("examples") {
        for example in examples {
            lines.push(format!(
                "@example {}",
                line_breaks(js::trim(&serialize(example)))
            ));
        }
    }
    if obj.contains_key("const") {
        lines.push("@constant".to_owned());
    }
    if obj.get("enum").is_some_and(truthy) {
        let schema_type = match obj.get("type") {
            // `Array#join` prints null as an empty string.
            Some(Value::Array(types)) => types
                .iter()
                .map(|t| {
                    if t.is_null() {
                        String::new()
                    } else {
                        js::to_string(t)
                    }
                })
                .collect::<Vec<_>>()
                .join("|"),
            Some(Value::String(t)) => t.clone(),
            _ => "unknown".to_owned(),
        };
        let nullable = if obj.get("nullable").is_some_and(truthy) {
            "|null"
        } else {
            ""
        };
        lines.push(format!("@enum {{{schema_type}{nullable}}}"));
    }
    if lines.is_empty() {
        return None;
    }
    let multi_line = lines.iter().any(|line| line.contains('\n'));
    let text = if lines.len() == 1 && !multi_line {
        format!("* {} ", lines[0])
    } else {
        format!("*\n * {}\n ", lines.join("\n * "))
    };
    Some(text.replace("*/", "*\\/"))
}

/// `typeof value === "object" ? JSON.stringify(value, null, 2) : value`, then `String()`.
fn serialize(value: &Value) -> String {
    match value {
        Value::Object(_) | Value::Array(_) | Value::Null => js::stringify_pretty(value),
        other => js::to_string(other),
    }
}

/// `.replace(/\r?\n/g, "\n *     ")`
fn line_breaks(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\n *     ")
}

/// `obj[key] ?? []` as an array.
fn items<'v>(obj: &'v Map<String, Value>, key: &str, path: &str) -> Result<&'v [Value]> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(value) => items_of(value, path),
    }
}

/// `node[key] ?? []` as an array, for a node that may not be an object.
fn field_items<'v>(node: &'v Value, key: &str, path: &str) -> Result<&'v [Value]> {
    match node.as_object() {
        Some(obj) => items(obj, key, path),
        None => Ok(&[]),
    }
}

fn items_of<'v>(value: &'v Value, path: &str) -> Result<&'v [Value]> {
    match value {
        Value::Array(items) => Ok(items),
        Value::Null => Ok(&[]),
        _ => Err(Error::invalid(path, "expected an array")),
    }
}

fn string_array(value: Option<&Value>) -> Vec<&str> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// `schema.required?.includes(key)`: an array holds it, or a string contains it.
fn includes(required: Option<&Value>, key: &str) -> bool {
    match required {
        Some(Value::Array(items)) => items.iter().any(|item| item == key),
        Some(Value::String(text)) => text.contains(key),
        _ => false,
    }
}
