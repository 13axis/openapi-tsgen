//! openapi-typescript's own test cases, run against this generator. The cases are the
//! upstream tables of `given` (a spec or a fragment) and `want` (the exact TypeScript),
//! extracted into tests/upstream/*.json by compat/upstream-extract.mjs.
//!
//! Every runnable case must match byte for byte, except those listed in
//! tests/upstream/expected-failures.txt with a reason. A listed case that passes fails the
//! test too, so the list stays true. Cases that need an option or input this generator does
//! not have are skipped, and counted by reason.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use openapi_tsgen::{Options, generate_value, upstream_transform};
use serde_json::Value;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/upstream");

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            json_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "json") {
            out.push(path);
        }
    }
}

/// `id  # reason` lines; blank lines and `#` comments are ignored.
fn expected_failures() -> BTreeMap<String, String> {
    let text = fs::read_to_string(Path::new(DIR).join("expected-failures.txt")).unwrap();
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| match line.split_once("  # ") {
            Some((id, reason)) => (id.trim().to_owned(), reason.trim().to_owned()),
            None => panic!("expected-failures.txt: no `  # reason` on {line:?}"),
        })
        .collect()
}

fn run(kind: &str, case: &Value) -> Result<String, String> {
    let given = &case["given"];
    let default_non_nullable = case["defaultNonNullable"].as_bool().unwrap_or(true);
    let result = if kind == "document" {
        let options = Options {
            default_non_nullable,
            routes: false,
            ..Options::default()
        };
        generate_value(given, &options)
    } else {
        let empty = Value::Object(Default::default());
        let root = case.get("root").unwrap_or(&empty);
        let path = case["path"].as_str().unwrap_or("#");
        let discriminators = case.get("discriminators").unwrap_or(&Value::Null);
        upstream_transform(
            kind,
            given,
            path,
            root,
            discriminators,
            default_non_nullable,
        )
    };
    result.map_err(|error| format!("error: {error}"))
}

/// The first differing line with a little context, enough to see what is off.
fn diff(want: &str, got: &str) -> String {
    let want: Vec<_> = want.lines().collect();
    let got: Vec<_> = got.lines().collect();
    let at = (0..want.len().max(got.len()))
        .find(|&i| want.get(i) != got.get(i))
        .unwrap_or(0);
    let from = at.saturating_sub(3);
    let mut out = format!("    first difference at line {}:\n", at + 1);
    for (label, lines) in [("want", &want), ("got ", &got)] {
        for (i, line) in lines.iter().enumerate().skip(from).take(at - from + 3) {
            let mark = if i == at { ">" } else { " " };
            out.push_str(&format!("    {label} {mark}{:>4} | {line}\n", i + 1));
        }
    }
    out
}

#[test]
fn upstream_cases() {
    let mut files = Vec::new();
    json_files(Path::new(DIR), &mut files);
    assert!(!files.is_empty(), "no extracted cases in {DIR}");

    let expected = expected_failures();
    let mut seen = BTreeSet::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let (mut passed, mut known) = (0, 0);
    let mut failures = Vec::new();

    for file in &files {
        let document: Value = serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap();
        let kind = document["kind"].as_str().unwrap();
        let name = file.strip_prefix(DIR).unwrap().with_extension("");
        let name = name.to_string_lossy().trim_start_matches('/').to_owned();
        for case in document["cases"].as_array().unwrap() {
            let id = format!("{name} > {}", case["title"].as_str().unwrap());
            assert!(seen.insert(id.clone()), "two cases are named {id:?}");
            if let Some(reason) = case.get("unsupported").and_then(Value::as_str) {
                for reason in reason.split(", ") {
                    *skipped.entry(reason.to_owned()).or_default() += 1;
                }
                continue;
            }
            let want = format!("{}\n", case["want"].as_str().unwrap());
            let got = run(kind, case);
            let ok = got.as_deref() == Ok(want.as_str());
            match (ok, expected.contains_key(&id)) {
                (true, false) => passed += 1,
                (false, true) => known += 1,
                (true, true) => failures.push(format!(
                    "{id}\n    passes now: remove it from expected-failures.txt\n"
                )),
                (false, false) => failures.push(format!(
                    "{id}\n    at {}\n{}",
                    case["at"].as_str().unwrap_or("?"),
                    match &got {
                        Ok(got) => diff(&want, got),
                        Err(error) => format!("    {error}\n"),
                    }
                )),
            }
        }
    }
    for id in expected.keys().filter(|id| !seen.contains(*id)) {
        failures.push(format!(
            "{id}\n    listed in expected-failures.txt but no such case\n"
        ));
    }

    let skipped_total: usize = skipped.values().sum();
    eprintln!(
        "upstream: {passed} pass, {known} expected failures, {} unexpected, {} skipped",
        failures.len(),
        seen.len() - passed - known - failures.len()
    );
    eprintln!("skip reasons ({skipped_total}, a case can have several): {skipped:?}");
    assert!(
        failures.is_empty(),
        "{} upstream case(s) failed:\n\n{}",
        failures.len(),
        failures.join("\n")
    );
}
