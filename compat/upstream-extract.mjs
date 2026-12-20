// Extracts openapi-typescript's table-driven test cases into JSON fixtures for tests/upstream.rs.
// The upstream test files are parsed with the TypeScript compiler and only their literal data
// (`given`, `want`, `options`) is evaluated; no upstream code runs.
//
//   TYPESCRIPT=<typescript pkg dir> node compat/upstream-extract.mjs <openapi-typescript repo>
//
// Writes tests/upstream/<test file>.json (one per upstream file) and nothing else.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const OUT = join(ROOT, "tests/upstream");
const REPO = process.argv[2];
if (!REPO || !process.env.TYPESCRIPT) {
  console.error("usage: TYPESCRIPT=<typescript pkg dir> node compat/upstream-extract.mjs <openapi-typescript repo>");
  process.exit(2);
}
const ts = createRequire(import.meta.url)(process.env.TYPESCRIPT);
const PKG = join(REPO, "packages/openapi-typescript");
const TESTS = join(PKG, "test");
const VERSION = JSON.parse(readFileSync(join(PKG, "package.json"), "utf8")).version;

// Which transform each file's runner calls. Files left out test the CLI, YAML loading or
// internal helpers, which have no equivalent here.
const KINDS = {
  "index.test.ts": "document",
  "node-api.test.ts": "document",
  "discriminators.test.ts": "document",
  "transform/schema-object/enum.test.ts": "document",
  "transform/components-object.test.ts": "components",
  "transform/header-object.test.ts": "header",
  "transform/operation-object.test.ts": "operation",
  "transform/path-item-object.test.ts": "path-item",
  "transform/paths-object.test.ts": "paths",
  "transform/paths-enum.test.ts": "paths-enum",
  "transform/request-body-object.test.ts": "request-body",
  "transform/response-object.test.ts": "response",
  "transform/webhooks-object.test.ts": "webhooks",
  "transform/schema-object/array.test.ts": "schema",
  "transform/schema-object/boolean.test.ts": "schema",
  "transform/schema-object/composition.test.ts": "schema",
  "transform/schema-object/empty.test.ts": "schema",
  "transform/schema-object/number.test.ts": "schema",
  "transform/schema-object/object.test.ts": "schema",
  "transform/schema-object/string.test.ts": "schema",
};

// test-helpers.ts DEFAULT_CTX, without its non-data members (redoc config, resolve function).
const DEFAULT_CTX = {
  additionalProperties: false,
  alphabetize: false,
  arrayLength: false,
  defaultNonNullable: true,
  discriminators: { objects: {}, refsHandled: [] },
  emptyObjectsUnknown: false,
  enum: false,
  enumValues: false,
  conditionalEnums: false,
  dedupeEnums: false,
  excludeDeprecated: false,
  exportType: false,
  immutable: false,
  injectFooter: [],
  pathParamsAsTypes: false,
  postTransform: undefined,
  propertiesRequiredByDefault: false,
  rootTypes: false,
  rootTypesNoSchemaPrefix: false,
  rootTypesKeepCasing: false,
  silent: true,
  transform: undefined,
  transformProperty: undefined,
  makePathsEnum: false,
  generatePathParams: false,
  readWriteMarkers: false,
};
// What openapiTS() options default to, for document cases.
const DEFAULT_DOCUMENT_OPTIONS = { ...DEFAULT_CTX };

class Unsupported extends Error {}

function evaluate(node, scope) {
  const k = ts.SyntaxKind;
  switch (node.kind) {
    case k.StringLiteral:
    case k.NoSubstitutionTemplateLiteral:
      return node.text;
    case k.NumericLiteral:
      return Number(node.text);
    case k.TrueKeyword:
      return true;
    case k.FalseKeyword:
      return false;
    case k.NullKeyword:
      return null;
    case k.TemplateExpression: {
      let text = node.head.text;
      for (const span of node.templateSpans) text += String(evaluate(span.expression, scope)) + span.literal.text;
      return text;
    }
    case k.PrefixUnaryExpression: {
      const value = evaluate(node.operand, scope);
      if (node.operator === k.MinusToken) return -value;
      if (node.operator === k.PlusToken) return +value;
      if (node.operator === k.ExclamationToken) return !value;
      throw new Unsupported(`operator ${k[node.operator]}`);
    }
    case k.ParenthesizedExpression:
    case k.AsExpression:
    case k.SatisfiesExpression:
    case k.TypeAssertionExpression:
    case k.NonNullExpression:
      return evaluate(node.expression, scope);
    case k.ArrayLiteralExpression: {
      const out = [];
      for (const element of node.elements) {
        if (ts.isSpreadElement(element)) out.push(...evaluate(element.expression, scope));
        else out.push(evaluate(element, scope));
      }
      return out;
    }
    case k.ObjectLiteralExpression: {
      const out = {};
      for (const property of node.properties) {
        if (ts.isSpreadAssignment(property)) Object.assign(out, evaluate(property.expression, scope));
        else if (ts.isPropertyAssignment(property)) out[propertyName(property.name, scope)] = evaluate(property.initializer, scope);
        else if (ts.isShorthandPropertyAssignment(property)) out[property.name.text] = lookup(property.name.text, scope);
        else if (ts.isMethodDeclaration(property) && property.name.text === "resolve") out.resolve = resolveTable(property, scope);
        else if (ts.isMethodDeclaration(property)) throw new Unsupported(`option ${property.name.text}`);
        else throw new Unsupported(`a ${k[property.kind]} in an object`);
      }
      return out;
    }
    case k.Identifier:
      if (node.text === "undefined") return undefined;
      return lookup(node.text, scope);
    case k.PropertyAccessExpression:
      return evaluate(node.expression, scope)?.[node.name.text];
    case k.CallExpression: {
      const callee = node.expression;
      // JSON.stringify(spec): the same spec as JSON text, which is what generate() reads.
      if (ts.isPropertyAccessExpression(callee) && callee.getText() === "JSON.stringify" && node.arguments.length === 1) {
        return evaluate(node.arguments[0], scope);
      }
      // A helper like `function mockSchema() { return {...}; }`.
      const fn = ts.isIdentifier(callee) ? scope.functions.get(callee.text) : undefined;
      const returned = fn?.parameters.length === 0 && node.arguments.length === 0 ? fn.body?.statements.find((s) => ts.isReturnStatement(s)) : undefined;
      if (returned?.expression) return evaluate(returned.expression, scope);
      throw new Unsupported(`a call to ${callee.getText()}`);
    }
    case k.NewExpression:
      if (ts.isIdentifier(node.expression) && node.expression.text === "URL") {
        return { $file: evaluate(node.arguments[0], scope) };
      }
      throw new Unsupported("a constructor call");
    case k.ArrowFunction:
    case k.FunctionExpression:
    case k.MethodDeclaration:
      throw new Unsupported("a function option");
    default:
      throw new Unsupported(`a ${k[node.kind]}`);
  }
}

// A `resolve($ref) { switch ($ref) { case "#/a": return {...}; ... } }` option, as the
// `{ $ref: value }` table it is. The runner places each value at its pointer in an otherwise
// empty root document, which is all such a function can answer.
function resolveTable(method, scope) {
  const statements = method.body?.statements ?? [];
  const block = statements.find((s) => ts.isSwitchStatement(s));
  if (!block) throw new Unsupported("a resolve function");
  const table = {};
  let labels = [];
  for (const clause of block.caseBlock.clauses) {
    if (!ts.isCaseClause(clause)) continue;
    labels.push(evaluate(clause.expression, scope));
    // An empty case falls through to the next one's return.
    if (clause.statements.length === 0) continue;
    const body = clause.statements.length === 1 && ts.isBlock(clause.statements[0]) ? clause.statements[0].statements : clause.statements;
    const returned = body.find((s) => ts.isReturnStatement(s));
    if (!returned?.expression) throw new Unsupported("a resolve function");
    const value = evaluate(returned.expression, scope);
    for (const label of labels) table[label] = value;
    labels = [];
  }
  return { $refs: table };
}

// The root document a fragment's refs resolve against: the resolve table's values at their
// pointers, or `{}` like test-helpers.ts's `resolveRef({}, $ref)`.
function rootOf(resolve) {
  const root = {};
  for (const [ref, value] of Object.entries(resolve?.$refs ?? {})) {
    const segments = ref.replace(/^#\/?/, "").split("/").map((s) => s.replace(/~1/g, "/").replace(/~0/g, "~"));
    let node = root;
    for (const segment of segments.slice(0, -1)) node = node[segment] ??= {};
    node[segments.at(-1)] = value;
  }
  return root;
}

function propertyName(name, scope) {
  if (ts.isIdentifier(name) || ts.isStringLiteral(name) || ts.isNumericLiteral(name)) return name.text;
  if (ts.isComputedPropertyName(name)) return String(evaluate(name.expression, scope));
  throw new Unsupported("a property name");
}

function lookup(name, scope) {
  if (name === "DEFAULT_CTX") return DEFAULT_CTX;
  const declaration = scope.consts.get(name);
  if (!declaration) throw new Unsupported(`the identifier ${name}`);
  return evaluate(declaration, scope);
}

// A test case: `[title, { given, want, options?, ci? }]`.
function isCase(node) {
  return (
    ts.isArrayLiteralExpression(node) &&
    node.elements.length === 2 &&
    (ts.isStringLiteral(node.elements[0]) || ts.isNoSubstitutionTemplateLiteral(node.elements[0])) &&
    ts.isObjectLiteralExpression(node.elements[1]) &&
    node.elements[1].properties.some((p) => p.name && ts.isIdentifier(p.name) && p.name.text === "given")
  );
}

// The transforms that take the context itself as their options, rather than `{ path, ctx }`.
const CTX_DIRECT = new Set(["document", "components", "paths", "webhooks"]);

// The context a case runs with: `options.ctx`, or the options themselves for CTX_DIRECT
// kinds (enum.test.ts passes document cases a `{ ctx }` too).
function ctxOf(kind, options) {
  return options?.ctx ?? (CTX_DIRECT.has(kind) ? options : undefined);
}

// Options the transform reads that differ from the defaults; only defaultNonNullable is
// implemented here.
function optionsOf(kind, options) {
  if (options === undefined) return { defaultNonNullable: true };
  const settings = ctxOf(kind, options) ?? DEFAULT_CTX;
  const defaults = kind === "document" ? DEFAULT_DOCUMENT_OPTIONS : DEFAULT_CTX;
  const unsupported = [];
  for (const [key, value] of Object.entries(settings)) {
    if (key === "defaultNonNullable" || key === "silent" || key === "redoc" || key === "resolve") continue;
    if (key === "discriminators") continue;
    if (JSON.stringify(value) !== JSON.stringify(defaults[key])) unsupported.push(`option ${key}`);
  }
  return { defaultNonNullable: settings.defaultNonNullable ?? true, unsupported };
}

mkdirSync(OUT, { recursive: true });
const summary = [];
for (const [file, kind] of Object.entries(KINDS)) {
  const path = join(TESTS, file);
  const source = ts.createSourceFile(path, readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true);
  const scope = { consts: new Map(), functions: new Map() };
  const visitConsts = (node) => {
    if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.initializer) scope.consts.set(node.name.text, node.initializer);
    if (ts.isFunctionDeclaration(node) && node.name) scope.functions.set(node.name.text, node);
    ts.forEachChild(node, visitConsts);
  };
  visitConsts(source);

  let defaultOptions;
  try {
    defaultOptions = scope.consts.has("DEFAULT_OPTIONS") ? lookup("DEFAULT_OPTIONS", scope) : undefined;
  } catch (error) {
    if (!(error instanceof Unsupported)) throw error;
  }

  const cases = [];
  const visit = (node) => {
    if (isCase(node)) {
      const title = node.elements[0].text;
      const at = `${relative(PKG, path)}:${source.getLineAndCharacterOfPosition(node.getStart()).line + 1}`;
      const entry = { title, at };
      try {
        const body = evaluate(node.elements[1], scope);
        if (body.ci?.skipIf) entry.skippedUpstream = true;
        const options = body.options ?? defaultOptions;
        const { defaultNonNullable, unsupported = [] } = optionsOf(kind, options);
        if (kind === "paths-enum") unsupported.push("option makePathsEnum");
        if (body.given?.$file !== undefined) unsupported.push("a spec file (YAML)");
        if (body.want?.$file !== undefined) unsupported.push("a snapshot file");
        if (typeof body.given === "string") unsupported.push("a spec file path");
        if (kind !== "document") {
          entry.path = options?.path ?? defaultOptions?.path;
          const root = rootOf(ctxOf(kind, options)?.resolve);
          if (Object.keys(root).length) entry.root = root;
          // A transform test may hand the context what scanDiscriminators would have found.
          const discriminators = ctxOf(kind, options)?.discriminators;
          if (Object.keys(discriminators?.objects ?? {}).length || discriminators?.refsHandled?.length) {
            entry.discriminators = discriminators;
          }
        }
        entry.defaultNonNullable = defaultNonNullable;
        entry.given = body.given;
        entry.want = body.want;
        if (unsupported.length) entry.unsupported = unsupported.join(", ");
      } catch (error) {
        if (!(error instanceof Unsupported)) throw error;
        entry.unsupported = error.message;
      }
      cases.push(entry);
      return;
    }
    ts.forEachChild(node, visit);
  };
  visit(source);

  const out = join(OUT, file.replace(/\.test\.ts$/, ".json"));
  mkdirSync(dirname(out), { recursive: true });
  const document = {
    source: `openapi-typescript@${VERSION} packages/openapi-typescript/test/${file}`,
    license: "MIT, Copyright (c) 2020 Drew Powers; see tests/upstream/LICENSE",
    kind,
    cases,
  };
  writeFileSync(out, `${JSON.stringify(document, null, 2)}\n`);
  const unsupported = cases.filter((c) => c.unsupported).length;
  summary.push(`${String(cases.length).padStart(4)} cases, ${String(cases.length - unsupported).padStart(4)} runnable  ${file}`);
}
console.log(summary.join("\n"));
