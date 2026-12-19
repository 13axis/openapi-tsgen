// Checks that each `Routes[method][path]` entry is the type openapi-fetch computes for that
// call, field by field, with the TypeScript checker. Writes nothing: the program is in memory.
//
//   node compat/routes-check.mjs [--types=<api-types.d.ts>] <spec.json | ->
//
// --types: check this file instead of a fresh generation, for apps that post-process the output
// (it must have been generated from the same spec, with Routes).
//
// TYPESCRIPT: a typescript 5.x package dir (it has the compiler API; 7 does not).
// OPENAPI_FETCH, OPENAPI_TYPESCRIPT_HELPERS: the package dirs to check against.
// OPENAPI_TSGEN_BIN: the openapi-tsgen binary (default: target/release/openapi-tsgen).
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
for (const name of ["TYPESCRIPT", "OPENAPI_FETCH", "OPENAPI_TYPESCRIPT_HELPERS"]) {
  if (!process.env[name]) {
    console.error(`set ${name}`);
    process.exit(2);
  }
}
const ts = createRequire(import.meta.url)(process.env.TYPESCRIPT);
const bin = process.env.OPENAPI_TSGEN_BIN ?? join(ROOT, "target/release/openapi-tsgen");
const METHODS = ["get", "put", "post", "delete", "options", "head", "patch", "trace"];

const args = process.argv.slice(2);
const typesFile = args.find((a) => a.startsWith("--types="))?.slice("--types=".length);
const file = args.find((a) => !a.startsWith("--")) ?? "-";
const text = file === "-" ? await readStdin() : readFileSync(file, "utf8");
const spec = JSON.parse(text);

let types;
if (typesFile) {
  types = readFileSync(typesFile, "utf8");
} else {
  const run = spawnSync(bin, ["-", "--default-non-nullable=false"], { input: text, encoding: "utf8", maxBuffer: 1 << 30 });
  if (run.status !== 0) {
    console.error(run.stderr);
    process.exit(2);
  }
  types = run.stdout;
}

// [field, ours, theirs, relation]: one assertion per line, so a failing line names its route
// and field. `Eq` is the checker's identity; `Mutual` is assignability both ways, for
// openapi-fetch 0.17's `Readable`/`Writable` wrappers, which rebuild types without changing
// what they accept.
const FIELDS = [
  ["data (identical to SuccessResponse)", (r) => `${r}["data"]`, (op) => `SuccessResponse<ResponseObjectMap<${op}>, MediaType>`, "Eq"],
  ["error (identical to ErrorResponse)", (r) => `${r}["error"]`, (op) => `ErrorResponse<ResponseObjectMap<${op}>, MediaType>`, "Eq"],
  ["params (identical to ParamsOption)", (r) => `Pick<${r}["init"], "params">`, (op) => `ParamsOption<${op}>`, "Eq"],
  // 0.17's Writable adds `& {}` to object bodies, so identity fails where nothing differs;
  // mutual assignability still pins optionality: `{ body?: X }` is not a `{ body: X }`.
  ["body (mutually assignable to RequestBodyOption)", (r) => `Pick<${r}["init"], "body">`, (op) => `RequestBodyOption<${op}>`, "Mutual"],
  ["initRequired (as MaybeOptionalInit decides)", (r) => `${r}["initRequired"]`, (op) => `RequiredKeysOf<FetchOptions<${op}>> extends never ? false : true`, "Eq"],
  // What FetchResponse puts in `data` and `error` when no parseAs is given.
  ["data (mutually assignable to Readable data)", (r) => `${r}["data"]`, (op) => `Readable<SuccessResponse<ResponseObjectMap<${op}>, MediaType>>`, "Mutual"],
  ["error (mutually assignable to Readable error)", (r) => `${r}["error"]`, (op) => `Readable<ErrorResponse<ResponseObjectMap<${op}>, MediaType>>`, "Mutual"],
];
const EXPLAIN = Number(process.env.EXPLAIN ?? 2);
// openapi-fetch before 0.15 (helpers before 0.1) returns data unwrapped: no `Readable`.
const helpersTypes = typesOf(process.env.OPENAPI_TYPESCRIPT_HELPERS);
const hasReadable = /\btype Readable</.test(readFileSync(helpersTypes, "utf8"));
const header = [
  `import type { paths, Routes } from "./api";`,
  `import type { FetchOptions, ParamsOption, RequestBodyOption } from "openapi-fetch";`,
  `import type { ErrorResponse, MediaType, RequiredKeysOf, ResponseObjectMap, SuccessResponse } from "openapi-typescript-helpers";`,
  hasReadable ? `import type { Readable } from "openapi-typescript-helpers";` : `type Readable<T> = T;`,
  `type Eq<A, B> = (<T>() => T extends A ? 1 : 2) extends (<T>() => T extends B ? 1 : 2) ? true : false;`,
  `type Mutual<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;`,
];
// The canary must fail: if it passes, the types resolved to `any` and every check is vacuous.
const CANARY = `export const _canary: true = null! as Eq<Routes, unknown>;`;
const lines = [...header, CANARY];
const canaryLine = lines.length - 1;
const where = [];
for (const [path, item] of Object.entries(spec.paths ?? {})) {
  for (const method of METHODS) {
    if (!item?.[method]) continue;
    const key = JSON.stringify(path);
    const r = `Routes["${method}"][${key}]`;
    const op = `paths[${key}]["${method}"]`;
    for (const [field, ours, theirs, relation] of FIELDS) {
      lines.push(`export const _${lines.length}: true = null! as ${relation}<${ours(r)}, ${theirs(op)}>;`);
      where.push({ line: lines.length - 1, route: `${method.toUpperCase()} ${path}`, field, ours: ours(r), theirs: theirs(op) });
    }
  }
}

const files = new Map([
  ["/virtual/api.d.ts", types],
  ["/virtual/check.ts", lines.join("\n")],
]);
const options = {
  strict: true,
  noEmit: true,
  skipLibCheck: true,
  target: ts.ScriptTarget.ES2022,
  lib: ["lib.es2022.d.ts", "lib.dom.d.ts"],
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
  baseUrl: "/virtual",
  paths: {
    "openapi-fetch": [typesOf(process.env.OPENAPI_FETCH)],
    "openapi-typescript-helpers": [helpersTypes],
  },
  types: [],
};
const host = ts.createCompilerHost(options);
const { getSourceFile, fileExists, readFile } = host;
host.getSourceFile = (name, version, ...rest) =>
  files.has(name) ? ts.createSourceFile(name, files.get(name), version) : getSourceFile.call(host, name, version, ...rest);
host.fileExists = (name) => files.has(name) || fileExists.call(host, name);
const { directoryExists } = host;
host.directoryExists = (name) => name === "/virtual" || (directoryExists?.call(host, name) ?? true);
host.readFile = (name) => files.get(name) ?? readFile.call(host, name);

let t = performance.now();
const program = ts.createProgram(["/virtual/check.ts"], options, host);
const diagnostics = ts.getPreEmitDiagnostics(program);
const seconds = ((performance.now() - t) / 1000).toFixed(1);

const failures = new Map();
const other = [];
let canaryFailed = false;
for (const d of diagnostics) {
  if (d.file?.fileName !== "/virtual/check.ts") {
    other.push(ts.flattenDiagnosticMessageText(d.messageText, "\n"));
    continue;
  }
  const line = d.file.getLineAndCharacterOfPosition(d.start).line;
  if (line === canaryLine) {
    canaryFailed = true;
    continue;
  }
  const at = where.find((w) => w.line === line);
  if (!at) {
    other.push(`check.ts:${line + 1}: ${ts.flattenDiagnosticMessageText(d.messageText, "\n")}`);
    continue;
  }
  if (!failures.has(at.field)) failures.set(at.field, []);
  failures.get(at.field).push(at);
}

// Both sides of the first failures of each field, printed by a second, small program.
const explained = [...failures.values()].flatMap((failed) => failed.slice(0, EXPLAIN));
const printed = new Map();
if (explained.length) {
  const aliases = explained.flatMap((at, i) => [`export type _O${i} = ${at.ours};`, `export type _T${i} = ${at.theirs};`]);
  files.set("/virtual/check.ts", [...header, ...aliases].join("\n"));
  const explainProgram = ts.createProgram(["/virtual/check.ts"], options, host);
  const checker = explainProgram.getTypeChecker();
  const source = explainProgram.getSourceFile("/virtual/check.ts");
  const flags = ts.TypeFormatFlags.NoTruncation | ts.TypeFormatFlags.InTypeAlias;
  const show = (name) => {
    const alias = source.statements.find((s) => ts.isTypeAliasDeclaration(s) && s.name.text === name);
    const text = checker.typeToString(checker.getTypeFromTypeNode(alias.type), undefined, flags);
    return text.length > 600 ? `${text.slice(0, 600)}…` : text;
  };
  explained.forEach((at, i) => printed.set(at, { ours: show(`_O${i}`), theirs: show(`_T${i}`) }));
}

const routes = where.length / FIELDS.length;
console.log(`${routes} routes, ${where.length} checks, ${seconds}s`);
for (const [field] of FIELDS) {
  const failed = failures.get(field) ?? [];
  console.log(`${failed.length ? "FAIL" : "ok  "} ${field}: ${routes - failed.length}/${routes}`);
  for (const at of failed.slice(0, 5)) {
    console.log(`       ${at.route}`);
    const types = printed.get(at);
    if (types) console.log(`         ours:   ${types.ours}\n         theirs: ${types.theirs}`);
  }
  if (failed.length > 5) console.log(`       … ${failed.length - 5} more`);
}
for (const message of other.slice(0, 10)) console.log(`error: ${message}`);
if (!canaryFailed) console.log("error: the canary passed, so the checks above are vacuous");
process.exit(failures.size || other.length || !canaryFailed ? 1 : 0);

// A package's type entry: older releases ship `index.d.ts`, newer `dist/index.d.mts`.
function typesOf(dir) {
  const candidates = ["dist/index.d.mts", "dist/index.d.ts", "index.d.ts"].map((f) => join(dir, f));
  const found = candidates.find((f) => existsSync(f));
  if (!found) throw new Error(`no type entry in ${dir}`);
  return found;
}

async function readStdin() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  return Buffer.concat(chunks).toString("utf8");
}
