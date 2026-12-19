// Compares openapi-tsgen against openapi-typescript on the same specs, byte for byte.
// Writes nothing: both outputs are compared in memory.
//
//   node compat/compat.mjs [--default-non-nullable=false] <spec.json | -> ...
//
// OPENAPI_TYPESCRIPT: the openapi-typescript package dir to compare against.
// OPENAPI_TSGEN_BIN: the openapi-tsgen binary (default: target/release/openapi-tsgen).
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const reference = process.env.OPENAPI_TYPESCRIPT;
if (!reference) {
  console.error("set OPENAPI_TYPESCRIPT to an openapi-typescript package dir");
  process.exit(2);
}
const bin = process.env.OPENAPI_TSGEN_BIN ?? join(ROOT, "target/release/openapi-tsgen");
// 7.8 and later ship dist/index.mjs; earlier releases dist/index.js.
const entry = ["dist/index.mjs", "dist/index.js"].map((f) => join(reference, f)).find(existsSync);
const { default: openapiTS, astToString } = await import(pathToFileURL(entry).href);

const args = process.argv.slice(2);
const defaultNonNullable = !args.includes("--default-non-nullable=false");
const specs = args.filter((a) => !a.startsWith("--"));

let failed = 0;
for (const file of specs) {
  const text = file === "-" ? await readStdin() : readFileSync(file, "utf8");
  const label = file === "-" ? "<stdin>" : file;

  let t = performance.now();
  let expected;
  let refused;
  try {
    expected = astToString(await openapiTS(JSON.parse(text), { defaultNonNullable, silent: true }));
  } catch (error) {
    refused = error.message;
  }
  const referenceMs = performance.now() - t;

  t = performance.now();
  const run = spawnSync(bin, ["-", "--no-routes", "--no-banner", `--default-non-nullable=${defaultNonNullable}`], {
    input: text,
    encoding: "utf8",
    maxBuffer: 1 << 30,
  });
  const oursMs = performance.now() - t;
  if (refused !== undefined) {
    // A spec openapi-typescript refuses must be refused here too, not turned into types.
    const ok = run.status !== 0;
    if (!ok) failed++;
    console.log(`${ok ? "ok  " : "FAIL"} ${label}: openapi-typescript refuses it (${refused.split("\n")[0]}); openapi-tsgen ${ok ? `refuses it too (${run.stderr.trim()})` : "does not"}`);
    continue;
  }
  if (run.status !== 0) {
    console.log(`FAIL ${label}: openapi-tsgen exited ${run.status}: ${run.stderr.trim()}`);
    failed++;
    continue;
  }

  const timing = `openapi-typescript ${referenceMs.toFixed(0)}ms, openapi-tsgen ${oursMs.toFixed(0)}ms`;
  if (run.stdout === expected) {
    console.log(`ok   ${label} (${expected.length} bytes; ${timing})`);
    continue;
  }
  failed++;
  console.log(`FAIL ${label} (${timing})`);
  printFirstDifference(expected, run.stdout);
}
process.exit(failed ? 1 : 0);

// `readFileSync(0)` fails with EAGAIN when stdin is a non-blocking pipe.
async function readStdin() {
  const chunks = [];
  for await (const chunk of process.stdin) chunks.push(chunk);
  return Buffer.concat(chunks).toString("utf8");
}

function printFirstDifference(expected, actual) {
  const a = expected.split("\n");
  const b = actual.split("\n");
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
  const from = Math.max(0, i - 4);
  console.log(`  first difference at line ${i + 1} (expected ${a.length} lines, got ${b.length})`);
  for (let j = from; j < i; j++) console.log(`    ${a[j]}`);
  for (let j = i; j < Math.min(i + 6, a.length); j++) console.log(`  - ${a[j]}`);
  for (let j = i; j < Math.min(i + 6, b.length); j++) console.log(`  + ${b[j]}`);
}
