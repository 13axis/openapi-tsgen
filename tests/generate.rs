//! Snapshots of the generated types. Each fixture's output without `Routes` was checked
//! byte for byte against openapi-typescript 7.10.1 and 7.13.0 with `compat/compat.mjs`;
//! rerun that when a snapshot changes.

use openapi_tsgen::{Error, Options, generate};

#[test]
fn fixtures() {
    insta::glob!("fixtures/*.json", |path| {
        let spec = std::fs::read_to_string(path).unwrap();
        let output = generate(&spec, &Options::default()).unwrap();
        insta::assert_snapshot!(output);
    });
}

#[test]
fn fixtures_without_default_non_nullable() {
    insta::glob!("fixtures/*.json", |path| {
        let spec = std::fs::read_to_string(path).unwrap();
        let options = Options {
            default_non_nullable: false,
            routes: false,
            ..Options::default()
        };
        insta::assert_snapshot!(generate(&spec, &options).unwrap());
    });
}

#[test]
fn shared_shapes() {
    // `at` repeats inside a repeated shape and on its own; `D` differs from it in a comment.
    let spec = r#"{"components":{"schemas":{
        "A":{"type":"object","properties":{"at":{"type":"object","properties":{"latitude":{"type":"number"},"longitude":{"type":"number"}}},"name":{"type":"string"}}},
        "B":{"type":"object","properties":{"at":{"type":"object","properties":{"latitude":{"type":"number"},"longitude":{"type":"number"}}},"name":{"type":"string"}}},
        "C":{"type":"array","items":{"type":"object","properties":{"latitude":{"type":"number"},"longitude":{"type":"number"}}}},
        "D":{"type":"object","properties":{"latitude":{"type":"number","description":"North"},"longitude":{"type":"number"}}},
        "E":{"type":"object","properties":{"x":{"type":"number"}}},
        "F":{"type":"object","properties":{"x":{"type":"number"}}}
    }}}"#;
    let output = |minify| {
        let options = Options {
            minify,
            shared_shapes: true,
            ..Options::default()
        };
        let output = generate(spec, &options).unwrap();
        let schemas = output.find("schemas").unwrap()..output.find("responses").unwrap();
        let shapes = output.find("type S1").unwrap()..;
        format!("{}\n{}", output[schemas].trim_end(), &output[shapes])
    };
    insta::assert_snapshot!(output(false), @r"
    schemas: {
            A: S2;
            B: S2;
            C: S1[];
            D: {
                /** @description North */
                latitude?: number;
                longitude?: number;
            };
            E: {
                x?: number;
            };
            F: {
                x?: number;
            };
        };
    type S1 = {
        latitude?: number;
        longitude?: number;
    };
    type S2 = {
        at?: S1;
        name?: string;
    };
    export {};
    ");
    insta::assert_snapshot!(output(true), @r"
    schemas:{A:S2;B:S2;C:S1[];D:S1;E:{x?:number;};F:{x?:number;};};
    type S1={latitude?:number;longitude?:number;};type S2={at?:S1;name?:string;};export{};
    ");
    let options = Options {
        shared_shapes: true,
        ..Options::default()
    };
    let nothing_shared = generate(r#"{"openapi":"3.1.0"}"#, &options).unwrap();
    assert!(!nothing_shared.contains("export {}"), "{nothing_shared}");
}

#[test]
fn minified() {
    let spec = r##"{
        "paths": {"/a b": {"get": {"operationId": "x", "responses": {"200": {
            "description": "OK",
            "content": {"application/json": {"schema": {"$ref": "#/components/schemas/A"}}}
        }}}}},
        "components": {"schemas": {
            "A": {
                "type": "object",
                "description": "Dropped",
                "required": ["id"],
                "properties": {
                    "id": {"type": "string", "readOnly": true},
                    "k": {"enum": ["a: b | c", "/* kept */", 1]}
                },
                "additionalProperties": {"type": "number"}
            },
            "B": {"allOf": [{"$ref": "#/components/schemas/A"}], "required": ["k"]}
        }}
    }"##;
    let options = Options {
        minify: true,
        ..Options::default()
    };
    let output = generate(spec, &options).unwrap();
    assert!(!output.contains('\n'));
    assert!(!output.contains("Dropped"));
    // Spaces and comment markers inside string literals are part of the types.
    assert!(output.contains(r#""a: b | c"|"/* kept */"|1"#), "{output}");
    assert!(output.contains(r#"paths{"/a b":{"#), "{output}");
    assert!(
        output.contains("type WithRequired<T,K extends keyof T>=T&{[P in K]-?:T[P];};"),
        "{output}"
    );
}

#[test]
fn minified_shapes_keep_deprecated_apart() {
    // C differs from A and B only in the deprecation; the descriptions don't matter.
    let spec = r#"{"components":{"schemas":{
        "A":{"type":"object","properties":{"latitude":{"type":"number","description":"North"},"longitude":{"type":"number"}}},
        "B":{"type":"object","properties":{"latitude":{"type":"number"},"longitude":{"type":"number"}}},
        "C":{"type":"object","properties":{"latitude":{"type":"number","deprecated":true,"description":"Old"},"longitude":{"type":"number"}}}
    }}}"#;
    let options = Options {
        minify: true,
        shared_shapes: true,
        ..Options::default()
    };
    let output = generate(spec, &options).unwrap();
    // TypeScript ignores the comment without the line break before it.
    let want = "schemas:{A:S1;B:S1;C:{\n/**@deprecated*/latitude?:number;longitude?:number;};};";
    assert!(output.contains(want), "{output}");
}

fn error(spec: &str) -> String {
    generate(spec, &Options::default()).unwrap_err().to_string()
}

#[test]
fn empty_spec_has_every_root() {
    // openapi-typescript's Redocly bundle step adds `components: {}`.
    let output = generate(r#"{"openapi":"3.1.0"}"#, &Options::default()).unwrap();
    insta::assert_snapshot!(output, @r"
    export type paths = Record<string, never>;
    export type webhooks = Record<string, never>;
    export interface components {
        schemas: never;
        responses: never;
        parameters: never;
        requestBodies: never;
        headers: never;
        pathItems: never;
    }
    export type $defs = Record<string, never>;
    export type operations = Record<string, never>;
    export type Routes = Record<string, never>;
    ");
}

#[test]
fn components_that_are_not_objects() {
    // As openapi-typescript 7.13: falsy and arrays read as `{}`, truthy primitives as absent.
    let components = |value: &str| {
        let spec = format!(r#"{{"openapi":"3.1.0","components":{value}}}"#);
        let output = generate(&spec, &Options::default()).unwrap();
        output.lines().nth(2).unwrap().to_owned()
    };
    for value in ["null", "false", "0", r#""""#, "[]", "[1]", "{}"] {
        assert_eq!(
            components(value),
            "export interface components {",
            "{value}"
        );
    }
    for value in ["true", "1", r#""x""#] {
        let want = "export type components = Record<string, never>;";
        assert_eq!(components(value), want, "{value}");
    }
}

#[test]
fn refuses_unresolvable_discriminator_mappings() {
    // As openapi-typescript 7.13, whose Redocly step resolves mapping values as $refs: a plain
    // schema name fails like a dangling pointer. tests/fixtures/discriminators.json has the
    // supported cases.
    let spec = |target: &str| {
        format!(
            r##"{{"components":{{"schemas":{{
                "A":{{"type":"object","discriminator":{{"propertyName":"t","mapping":{{"b":{target}}}}}}},
                "B":{{"allOf":[{{"$ref":"#/components/schemas/A"}}]}}}}}}}}"##
        )
    };
    let at = "#/components/schemas/A/discriminator/mapping/b";
    for target in [r#""B""#, r#""""#, r##""#/components/schemas/Nope""##] {
        assert_eq!(
            error(&spec(target)),
            format!("{at}: can't resolve $ref"),
            "{target}"
        );
    }
    insta::assert_snapshot!(error(&spec("5")), @"#/components/schemas/A/discriminator/mapping/b: discriminator mapping must be a string");
    assert!(generate(&spec(r##""#/components/schemas/B""##), &Options::default()).is_ok());

    // A property named `discriminator` is a schema, not a discriminator object.
    let property = r#"{"components":{"schemas":{"A":{"type":"object","properties":{"discriminator":{"type":"object","mapping":{"x":"Nope"}}}}}}}"#;
    assert!(generate(property, &Options::default()).is_ok());
}

#[test]
fn refuses_external_refs() {
    let spec = r#"{"components":{"schemas":{"A":{"$ref":"other.json#/A"}}}}"#;
    insta::assert_snapshot!(error(spec), @"#/components/schemas/A: an external $ref is not supported yet");
}

#[test]
fn rejects_dangling_refs() {
    // Unused, as in openapi-typescript, which resolves every $ref before transforming.
    let spec = r##"{"paths":{"/a":{"get":{"responses":{"200":{"content":{"application/json":{"schema":{"$ref":"#/components/schemas/Gone"}}}}}}}}}"##;
    insta::assert_snapshot!(error(spec), @"#/paths/~1a/get/responses/200/content/application~1json/schema: can't resolve $ref");
    let unused = r##"{"components":{"schemas":{"A":{"type":"string"},"B":{"$ref":"#/components/schemas/Nope"}}}}"##;
    insta::assert_snapshot!(error(unused), @"#/components/schemas/B: can't resolve $ref");
}

#[test]
fn refuses_duplicate_operation_ids() {
    let spec = r#"{"paths":{"/a":{"get":{"operationId":"x"}},"/b":{"get":{"operationId":"x"}}}}"#;
    insta::assert_snapshot!(error(spec), @r#"duplicate operationId "x""#);
}

#[test]
fn rejects_non_objects() {
    assert!(matches!(
        generate("[]", &Options::default()),
        Err(Error::NotAnObject)
    ));
    assert!(matches!(
        generate("{", &Options::default()),
        Err(Error::Json(_))
    ));
}
