//! OpenAPI 3.x to TypeScript. The output is openapi-typescript 7's, byte for byte
//! (`paths`, `webhooks`, `components`, `$defs`, `operations`), followed by a `Routes` map
//! that lets the openapi-react client type a call with plain indexed access.

mod error;
pub mod js;
mod pointer;
mod routes;
mod transform;
mod ts;

use serde_json::{Map, Value};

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
}

impl Default for Options {
    fn default() -> Self {
        Options {
            default_non_nullable: true,
            routes: true,
        }
    }
}

/// Generates the `.d.ts` text for a spec given as JSON text.
pub fn generate(spec: &str, options: &Options) -> Result<String, Error> {
    let root: Value = serde_json::from_str(spec)?;
    generate_value(&root, options)
}

pub fn generate_value(root: &Value, options: &Options) -> Result<String, Error> {
    let spec = root.as_object().ok_or(Error::NotAnObject)?;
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
    let discriminator = |map: &Map<String, Value>| {
        map.get("discriminator")
            .and_then(|d| d.get("propertyName"))
            .is_some_and(pointer::truthy)
    };
    if let Some(path) = find(root, &discriminator) {
        return Err(Error::Unsupported {
            path,
            feature: "discriminator",
        });
    }

    let mut ctx = Ctx::new(root, options.default_non_nullable);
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
    let components = match spec.get("components") {
        Some(Value::Object(components)) => Some(ctx.components(components)?),
        _ => None,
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

    let mut writer = Writer::default();
    for statement in &statements {
        statement.write(&mut writer);
        writer.line();
    }
    Ok(writer.finish())
}

/// openapi-typescript's `WithRequired` helper, as its printer writes it.
const WITH_REQUIRED: &str =
    "type WithRequired<T, K extends keyof T> = T & {\n    [P in K]-?: T[P];\n};";

enum Statement {
    Interface(&'static str, Vec<Member>),
    Alias(&'static str, Ty),
    Raw(&'static str),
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
                writer.write(" {");
                writer.members(members);
                writer.write("}");
            }
            Statement::Alias(name, ty) => {
                writer.write("export type ");
                writer.write(name);
                writer.write(" = ");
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

/// The JSON pointer of the first object, in document order, that `matches`. Used to refuse
/// specs before transforming them: `discriminator`, which openapi-typescript rewrites schemas
/// around (it patches enums into the mapped schemas and wraps refs in `Omit`) and which is not
/// ported yet, and $refs that resolve to nothing.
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
