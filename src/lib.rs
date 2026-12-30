//! OpenAPI 3.x to TypeScript. The output is openapi-typescript 7's, byte for byte
//! (`paths`, `webhooks`, `components`, `$defs`, `operations`), followed by a `Routes` map
//! that lets the openapi-react client type a call with plain indexed access.

mod discriminator;
mod error;
pub mod js;
mod pointer;
mod routes;
mod shapes;
mod transform;
mod ts;

use serde_json::{Map, Value};

use crate::discriminator::Discriminators;
use crate::transform::{Ctx, Footer};
use crate::ts::{Member, Ty, Writer};

pub use error::Error;

#[derive(Debug, Clone)]
pub struct Options {
    /// openapi-typescript `defaultNonNullable`: a property with a `default` is required,
    /// outside parameters and request bodies. openapi-typescript defaults it to `true`.
    pub default_non_nullable: bool,
    /// Append `export interface Routes`, which openapi-react types its calls with.
    pub routes: bool,
    /// Print the same types without comments (except `@deprecated`), line breaks or unneeded
    /// spaces.
    pub minify: bool,
    /// Write object types that repeat once, as `type S1 = { … }`, and refer to them.
    pub shared_shapes: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            default_non_nullable: true,
            routes: true,
            minify: false,
            shared_shapes: false,
        }
    }
}

/// Generates the `.d.ts` text for a spec given as JSON text.
pub fn generate(spec: &str, options: &Options) -> Result<String, Error> {
    let root: Value = serde_json::from_str(spec)?;
    generate_value(&root, options)
}

pub fn generate_value(root: &Value, options: &Options) -> Result<String, Error> {
    if !root.is_object() {
        return Err(Error::NotAnObject);
    }
    // openapi-typescript bundles the spec with Redocly first, which resolves every local $ref
    // in the document, used or not, and fails on one that points nowhere.
    let dangling = |map: &Map<String, Value>| {
        map.get("$ref")
            .and_then(Value::as_str)
            .is_some_and(|r| r.starts_with('#') && pointer::resolve(root, r).is_none())
    };
    if let Some(path) = find(root, &dangling) {
        return Err(Error::invalid(&path, "can't resolve $ref"));
    }
    if let Some(error) = bad_discriminator_mapping(root) {
        return Err(error);
    }
    // openapi-typescript then scans the discriminators, patching enum properties into the
    // spec. Only a spec that has one needs the copy.
    let discriminator = |map: &Map<String, Value>| {
        map.get("discriminator")
            .and_then(|d| d.get("propertyName"))
            .is_some_and(pointer::truthy)
    };
    if find(root, &discriminator).is_some() {
        let mut patched = root.clone();
        let discriminators = discriminator::scan(&mut patched);
        return transform(&patched, discriminators, options);
    }
    transform(root, Discriminators::default(), options)
}

fn transform(
    root: &Value,
    discriminators: Discriminators,
    options: &Options,
) -> Result<String, Error> {
    let spec = root.as_object().ok_or(Error::NotAnObject)?;
    let mut ctx = Ctx::new(root, options.default_non_nullable).with_discriminators(discriminators);
    let mut statements = Vec::new();

    let paths = match spec.get("paths") {
        Some(Value::Object(paths)) => Some(ctx.paths(paths)?),
        _ => None,
    };
    statements.push(Statement::root("paths", paths));
    let webhooks = match spec.get("webhooks") {
        Some(Value::Object(webhooks)) => Some(ctx.webhooks(webhooks)?),
        _ => None,
    };
    statements.push(Statement::root("webhooks", webhooks));
    // Redocly's bundle step replaces a missing or falsy `components` with `{}`, so
    // openapi-typescript prints the components interface, with `never` sections. An array is
    // an object to it too; only a truthy primitive gives `Record<string, never>`.
    let components = match spec.get("components") {
        Some(Value::Object(components)) => Some(ctx.components(components)?),
        Some(Value::Array(_)) => Some(ctx.components(&Map::new())?),
        Some(value) if pointer::truthy(value) => None,
        _ => Some(ctx.components(&Map::new())?),
    };
    statements.push(Statement::root("components", components));
    let defs = match spec.get("$defs") {
        Some(defs @ Value::Object(_)) => match ctx.schema(defs, "#/$defs")? {
            Ty::Object(members) => Some(members),
            _ => Some(Vec::new()),
        },
        _ => None,
    };
    statements.push(Statement::root("$defs", defs));

    for item in &ctx.footer {
        statements.push(match item {
            Footer::Operations => {
                Statement::Interface("operations", std::mem::take(&mut ctx.operations))
            }
            Footer::WithRequired if options.minify => Statement::Raw(WITH_REQUIRED_MINIFIED),
            Footer::WithRequired => Statement::Raw(WITH_REQUIRED),
        });
    }
    if !ctx.footer.contains(&Footer::Operations) {
        statements.push(Statement::root("operations", None));
    }

    if options.routes {
        let routes = match spec.get("paths") {
            Some(Value::Object(paths)) => Some(routes::routes(&ctx, paths)?),
            _ => None,
        };
        statements.push(Statement::root("Routes", routes));
    }

    if options.shared_shapes {
        let roots = statements
            .iter_mut()
            .filter_map(|statement| match statement {
                Statement::Interface(_, members) => Some(members),
                _ => None,
            })
            .collect();
        let shared = shapes::share(roots, options.minify);
        let any = !shared.is_empty();
        statements.extend((1..).zip(shared).map(|(n, ty)| Statement::Shape(n, ty)));
        if any {
            // A .d.ts exports every declaration, `S1` too, unless it has an export list.
            statements.push(Statement::Raw(if options.minify {
                "export{};"
            } else {
                "export {};"
            }));
        }
    }

    let mut writer = Writer::new(options.minify);
    for statement in &statements {
        statement.write(&mut writer);
        writer.line();
    }
    Ok(writer.finish())
}

/// Runs one openapi-typescript transform on a fragment of a spec and prints the result the way
/// its tests do (`astToString`), for the conformance tests ported from its test suite
/// (tests/upstream.rs). `kind` names the upstream transform; `root` is the document `$ref`s
/// resolve against; `discriminators` is a `ctx.discriminators` (`{ objects, refsHandled }`)
/// or null. Not a stable API.
#[doc(hidden)]
pub fn upstream_transform(
    kind: &str,
    given: &Value,
    path: &str,
    root: &Value,
    discriminators: &Value,
    default_non_nullable: bool,
) -> Result<String, Error> {
    let mut found = Discriminators::default();
    if let Some(Value::Object(objects)) = discriminators.get("objects") {
        found.objects = objects
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
    }
    if let Some(Value::Array(handled)) = discriminators.get("refsHandled") {
        found.refs_handled = handled.iter().map(js::to_string).collect();
    }
    let mut ctx = Ctx::new(root, default_non_nullable).with_discriminators(found);
    let map = || given.as_object().ok_or(Error::NotAnObject);
    let ty = match kind {
        "schema" => ctx.schema(given, path)?,
        "header" => ctx.header(given, path)?,
        "path-item" => ctx.path_item(given, path)?,
        "request-body" => ctx.request_body(given, path)?,
        "response" => ctx.response(given, path)?,
        "paths" => Ty::Object(ctx.paths(map()?)?),
        "webhooks" => Ty::Object(ctx.webhooks(map()?)?),
        "components" => Ty::Object(ctx.components(map()?)?),
        // transformOperationObject returns its members, printed one per line, and reads the
        // operation's own parameters as they are.
        "operation" => {
            let parameters = given
                .get("parameters")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            let mut writer = Writer::default();
            for member in ctx.operation(given, parameters, path)? {
                writer.line();
                writer.member(&member);
            }
            writer.line();
            return Ok(writer.finish());
        }
        _ => panic!("unknown upstream transform {kind:?}"),
    };
    let mut writer = Writer::default();
    writer.ty(&ty);
    writer.line();
    Ok(writer.finish())
}

/// openapi-typescript's `WithRequired` helper, as its printer writes it.
const WITH_REQUIRED: &str =
    "type WithRequired<T, K extends keyof T> = T & {\n    [P in K]-?: T[P];\n};";

const WITH_REQUIRED_MINIFIED: &str = "type WithRequired<T,K extends keyof T>=T&{[P in K]-?:T[P];};";

enum Statement {
    Interface(&'static str, Vec<Member>),
    Alias(&'static str, Ty),
    Raw(&'static str),
    /// A shared object type: `type S1 = { … };`.
    Shape(usize, Ty),
}

impl Statement {
    /// A root: an interface when it has members, else `Record<string, never>`.
    fn root(name: &'static str, members: Option<Vec<Member>>) -> Statement {
        match members {
            Some(members) if !members.is_empty() => Statement::Interface(name, members),
            _ => Statement::Alias(name, Ty::record(Ty::String, Ty::Never)),
        }
    }

    fn write(&self, writer: &mut Writer) {
        match self {
            Statement::Interface(name, members) => {
                writer.write("export interface ");
                writer.write(name);
                writer.punct(" {");
                writer.members(members);
                writer.write("}");
            }
            Statement::Alias(name, ty) => {
                writer.write("export type ");
                writer.write(name);
                writer.punct(" = ");
                writer.ty(ty);
                writer.write(";");
            }
            Statement::Shape(number, ty) => {
                writer.write("type ");
                writer.ty(&Ty::Shape(*number));
                writer.punct(" = ");
                writer.ty(ty);
                writer.write(";");
            }
            Statement::Raw(text) => {
                for (i, line) in text.split('\n').enumerate() {
                    if i > 0 {
                        writer.line();
                    }
                    writer.write(line);
                }
            }
        }
    }
}

/// The JSON pointer of the first object, in document order, that `matches`: a $ref that
/// resolves to nothing, or a discriminator (whether the spec needs the scan at all).
/// Redocly resolves every `discriminator.mapping` value as a `$ref` too, so a value that is not
/// a local pointer to something fails: a plain schema name, an empty string, a dangling
/// pointer. A value that is not a string makes openapi-typescript throw. A map reached as an
/// entry of a name-to-schema map (`properties`, `schemas`, …) is a schema named
/// `discriminator`, not a discriminator object, and is left alone.
fn bad_discriminator_mapping(root: &Value) -> Option<Error> {
    const NAMED: [&str; 5] = [
        "properties",
        "patternProperties",
        "schemas",
        "$defs",
        "definitions",
    ];
    /// The failing value's path segments, innermost first (built only on the way out of a
    /// failure, so the walk itself allocates nothing), and the message.
    fn search(root: &Value, node: &Value, parent_key: &str) -> Option<(Vec<String>, &'static str)> {
        let (key, (mut path, message)) = match node {
            Value::Object(map) => {
                if let Some(Value::Object(mapping)) = map
                    .get("discriminator")
                    .filter(|_| !NAMED.contains(&parent_key))
                    .and_then(|d| d.get("mapping"))
                {
                    for (key, target) in js::entries(mapping) {
                        let message = match target.as_str() {
                            None => "discriminator mapping must be a string",
                            Some(t)
                                if !t.starts_with('#') || pointer::resolve(root, t).is_none() =>
                            {
                                "can't resolve $ref"
                            }
                            Some(_) => continue,
                        };
                        let path = vec![
                            key.to_owned(),
                            "mapping".to_owned(),
                            "discriminator".to_owned(),
                        ];
                        return Some((path, message));
                    }
                }
                map.iter().find_map(|(key, value)| {
                    // A key inside a name-to-schema map is a name, not a parent key.
                    let parent = if NAMED.contains(&parent_key) {
                        ""
                    } else {
                        key.as_str()
                    };
                    Some((key.clone(), search(root, value, parent)?))
                })?
            }
            Value::Array(items) => items
                .iter()
                .enumerate()
                .find_map(|(i, value)| Some((i.to_string(), search(root, value, "")?)))?,
            _ => return None,
        };
        path.push(key);
        Some((path, message))
    }
    let (path, message) = search(root, root, "")?;
    let at = path
        .iter()
        .rev()
        .fold("#".to_owned(), |acc, segment| pointer::join(&acc, segment));
    Some(Error::invalid(&at, message))
}

fn find(root: &Value, matches: &dyn Fn(&Map<String, Value>) -> bool) -> Option<String> {
    fn segments(
        node: &Value,
        matches: &dyn Fn(&Map<String, Value>) -> bool,
    ) -> Option<Vec<String>> {
        let (key, path) = match node {
            Value::Object(map) if matches(map) => return Some(Vec::new()),
            Value::Object(map) => map
                .iter()
                .find_map(|(key, value)| Some((key.clone(), segments(value, matches)?)))?,
            Value::Array(items) => items
                .iter()
                .enumerate()
                .find_map(|(i, value)| Some((i.to_string(), segments(value, matches)?)))?,
            _ => return None,
        };
        let mut path = path;
        path.push(key);
        Some(path)
    }
    let mut path = segments(root, matches)?;
    path.reverse();
    Some(
        path.iter()
            .fold("#".to_owned(), |acc, segment| pointer::join(&acc, segment)),
    )
}
