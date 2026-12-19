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
        };
        insta::assert_snapshot!(generate(&spec, &options).unwrap());
    });
}

fn error(spec: &str) -> String {
    generate(spec, &Options::default()).unwrap_err().to_string()
}

#[test]
fn empty_spec_has_every_root() {
    let output = generate(r#"{"openapi":"3.1.0"}"#, &Options::default()).unwrap();
    insta::assert_snapshot!(output, @r"
    export type paths = Record<string, never>;
    export type webhooks = Record<string, never>;
    export type components = Record<string, never>;
    export type $defs = Record<string, never>;
    export type operations = Record<string, never>;
    export type Routes = Record<string, never>;
    ");
}

#[test]
fn refuses_discriminators() {
    let spec =
        r#"{"components":{"schemas":{"A":{"oneOf":[],"discriminator":{"propertyName":"kind"}}}}}"#;
    assert!(matches!(
        generate(spec, &Options::default()),
        Err(Error::Unsupported {
            feature: "discriminator",
            ..
        })
    ));
    insta::assert_snapshot!(error(spec), @"#/components/schemas/A: discriminator is not supported yet");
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
