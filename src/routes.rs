//! The `Routes` map: per method and path, what openapi-fetch's helper types compute at every
//! call site (`MaybeOptionalInit`, `SuccessResponse`, `ErrorResponse`), computed once here.
//! Each entry points into `operations`/`paths`, so no type is written twice.

use serde_json::{Map, Value};

use crate::error::Error;
use crate::js;
use crate::pointer::{self, truthy};
use crate::transform::{Ctx, METHODS, reference_type};
use crate::ts::{self, Member, Ty};

/// openapi-typescript-helpers `OkStatus`.
const OK_STATUS: &[&str] = &["200", "201", "202", "203", "204", "206", "207", "2XX"];

/// openapi-typescript-helpers `ErrorStatus`.
const ERROR_STATUS: &[&str] = &[
    "500", "501", "502", "503", "504", "505", "506", "507", "508", "510", "511", "5XX", "400",
    "401", "402", "403", "404", "405", "406", "407", "408", "409", "410", "411", "412", "413",
    "414", "415", "416", "417", "418", "420", "421", "422", "423", "424", "425", "426", "427",
    "428", "429", "430", "431", "444", "450", "451", "497", "498", "499", "4XX", "default",
];

type Result<T> = std::result::Result<T, Error>;

/// One `export interface Routes` member per HTTP method that has an operation.
pub fn routes(ctx: &Ctx, paths: &Map<String, Value>) -> Result<Vec<Member>> {
    let mut by_method: Vec<Vec<Member>> = vec![Vec::new(); METHODS.len()];
    for (url, item) in js::entries(paths) {
        if !item.is_object() {
            continue;
        }
        let path_ref = item.get("$ref");
        let item = match path_ref.and_then(Value::as_str) {
            Some(reference) => match ctx.resolve(reference) {
                Some(resolved) => resolved,
                None => continue,
            },
            None => item,
        };
        let shared = array(item.get("parameters"));
        for (slot, method) in METHODS.iter().enumerate() {
            let Some(operation) = item.get(*method).filter(|op| truthy(op)) else {
                continue;
            };
            let by_path = Ty::named("paths").index([url, *method]);
            let (operation, base, parameters) = match operation.get("$ref").and_then(Value::as_str)
            {
                Some(reference) => match ctx.resolve(reference) {
                    Some(resolved) => (
                        resolved,
                        by_path,
                        array(resolved.get("parameters")).to_vec(),
                    ),
                    None => continue,
                },
                None => {
                    let parameters: Vec<Value> = shared
                        .iter()
                        .chain(array(operation.get("parameters")))
                        .cloned()
                        .collect();
                    let base = match operation.get("operationId").filter(|id| truthy(id)) {
                        Some(_) if path_ref.is_none() => {
                            let id = js::to_string(&operation["operationId"]).replace('#', "/");
                            reference_type(
                                &Value::from(pointer::join("#/operations", &id)),
                                None,
                                url,
                            )?
                        }
                        _ => by_path,
                    };
                    (operation, base, parameters)
                }
            };
            by_method[slot].push(Member::property(
                url,
                false,
                route(ctx, operation, &parameters, &base),
            ));
        }
    }
    Ok(METHODS
        .iter()
        .zip(by_method)
        .filter(|(_, members)| !members.is_empty())
        .map(|(method, members)| Member::property(method, false, Ty::Object(members)))
        .collect())
}

fn route(ctx: &Ctx, operation: &Value, parameters: &[Value], base: &Ty) -> Ty {
    let params_required = parameters.iter().any(|parameter| {
        let resolved = match parameter.get("$ref").and_then(Value::as_str) {
            Some(reference) => ctx.resolve(reference),
            None => Some(parameter),
        };
        resolved.is_some_and(|p| match p.get("in").and_then(Value::as_str) {
            Some("path") => true,
            Some("query" | "header" | "cookie") => p.get("required").is_some_and(truthy),
            _ => false,
        })
    });
    let params = Member::property(
        "params",
        !params_required,
        base.clone().index(["parameters"]),
    );

    let (body, body_required) = match operation.get("requestBody").filter(|body| truthy(body)) {
        None => (Member::property("body", true, Ty::Undefined), false),
        Some(body) => {
            let resolved = match body.get("$ref").and_then(Value::as_str) {
                Some(reference) => ctx.resolve(reference),
                None => Some(body),
            };
            let required = resolved.and_then(|b| b.get("required")).is_some_and(truthy);
            let request_body = base.clone().index(["requestBody"]);
            let content = if required {
                request_body.index(["content"])
            } else {
                Ty::Ref("NonNullable".to_owned(), vec![request_body]).index(["content"])
            };
            let media = media_types(resolved.and_then(|b| b.get("content")));
            let ty = if media.is_empty() {
                Ty::Undefined
            } else {
                ts::union(
                    media
                        .into_iter()
                        .map(|media| content.clone().index([media]))
                        .collect(),
                )
            };
            (Member::property("body", !required, ty), required)
        }
    };

    let (mut data, mut error) = (Vec::new(), Vec::new());
    if let Some(Value::Object(responses)) = operation.get("responses") {
        for (code, response) in js::entries(responses) {
            let target = if OK_STATUS.contains(&code) {
                &mut data
            } else if ERROR_STATUS.contains(&code) {
                &mut error
            } else {
                continue;
            };
            let resolved = match response.get("$ref").and_then(Value::as_str) {
                Some(reference) => ctx.resolve(reference),
                None => Some(response),
            };
            target.push(response_content(
                resolved,
                base.clone().index(["responses", code, "content"]),
            ));
        }
    }

    Ty::Object(vec![
        Member::property("init", false, Ty::Object(vec![params, body])),
        Member::property(
            "initRequired",
            false,
            Ty::Literal((params_required || body_required).to_string()),
        ),
        Member::property("data", false, ts::union(data)),
        Member::property("error", false, ts::union(error)),
    ])
}

/// openapi-typescript-helpers `GetResponseContent` for one status: the media types matching
/// `${string}/${string}`, else the whole content object; `undefined` when there is none.
fn response_content(response: Option<&Value>, content: Ty) -> Ty {
    let declared = response
        .and_then(|r| r.get("content"))
        .filter(|c| truthy(c));
    let has_members = matches!(declared, Some(Value::Object(map)) if !map.is_empty());
    if !has_members {
        return Ty::Undefined;
    }
    let media = media_types(declared);
    if media.is_empty() {
        return content;
    }
    ts::union(
        media
            .into_iter()
            .map(|media| content.clone().index([media]))
            .collect(),
    )
}

/// Content keys matching openapi-fetch's `MediaType` (`${string}/${string}`).
fn media_types(content: Option<&Value>) -> Vec<String> {
    match content {
        Some(Value::Object(map)) => js::entries(map)
            .into_iter()
            .map(|(key, _)| key)
            .filter(|key| key.contains('/'))
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

fn array(value: Option<&Value>) -> &[Value] {
    match value {
        Some(Value::Array(items)) => items,
        _ => &[],
    }
}
