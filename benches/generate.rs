//! Generation time on a synthetic spec shaped like a large real one (inline item schemas,
//! filter parameters, inline error bodies). `cargo bench`.

use serde_json::{Value, json};

fn main() {
    divan::main();
}

fn spec(resources: usize) -> String {
    let error = json!({
        "description": "Error",
        "content": { "application/json": { "schema": {
            "type": "object",
            "properties": {
                "status": { "type": "number" },
                "code": { "type": "string" },
                "message": { "type": "string" },
                "fields": { "type": "array", "items": { "type": "object", "properties": {
                    "path": { "type": "string" }, "message": { "type": "string" }
                }, "required": ["path", "message"] } }
            },
            "required": ["status", "code", "message"]
        } } }
    });
    let mut paths = serde_json::Map::new();
    for k in 0..resources {
        let item = json!({
            "type": "object",
            "properties": {
                "id": { "type": "string" },
                "name": { "type": "string", "description": "Name" },
                "status": { "type": "string", "enum": ["draft", "active", "archived"] },
                "amount": { "type": ["number", "null"] },
                "tags": { "type": "array", "items": { "type": "string" } }
            },
            "required": ["id", "name", "status", "amount", "tags"]
        });
        let query: Vec<Value> = ["id", "name", "status"]
            .iter()
            .map(|field| json!({ "name": format!("filter[{field}][eq]"), "in": "query", "schema": { "type": "string" } }))
            .collect();
        paths.insert(format!("/r{k}"), json!({
            "get": {
                "operationId": format!("getR{k}"),
                "parameters": query,
                "responses": {
                    "200": { "description": "OK", "content": { "application/json": { "schema": {
                        "type": "object",
                        "properties": { "items": { "type": "array", "items": item } },
                        "required": ["items"]
                    } } } },
                    "401": error, "403": error, "422": error
                }
            },
            "post": {
                "operationId": format!("postR{k}"),
                "requestBody": { "required": true, "content": { "application/json": { "schema": item } } },
                "responses": { "200": { "description": "OK" }, "401": error, "409": error }
            }
        }));
    }
    json!({ "openapi": "3.1.0", "paths": paths }).to_string()
}

#[divan::bench(args = [100, 1000])]
fn generate(bencher: divan::Bencher, resources: usize) {
    let spec = spec(resources);
    let options = openapi_tsgen::Options::default();
    bencher.bench(|| openapi_tsgen::generate(divan::black_box(&spec), &options).unwrap());
}
