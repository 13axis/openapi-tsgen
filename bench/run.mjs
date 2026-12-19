// Runs tsc on every fixture in ./.out and prints the results as JSON (writes nothing).
// Instantiations/types are deterministic; check time is the best of RUNS runs.
//
//   BENCH_NODE_MODULES=<dir> node bench/run.mjs
//
// Uses the tsc in BENCH_NODE_MODULES (TypeScript 7, for --singleThreaded), as gen.mjs does.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const OUT = path.join(HERE, ".out");
if (!process.env.BENCH_NODE_MODULES) {
  console.error("set BENCH_NODE_MODULES to the node_modules dir gen.mjs used");
  process.exit(2);
}
const TSC = path.join(process.env.BENCH_NODE_MODULES, ".bin/tsc");
const RUNS = 3;

function diag(dir) {
  let text;
  try {
    text = execFileSync(TSC, ["-p", dir, "--extendedDiagnostics", "--singleThreaded"], {
      encoding: "utf8",
    });
  } catch (err) {
    text = err.stdout; // tsc exits 1/2 on type errors; diagnostics are still printed
  }
  const num = (label) => Number(text.match(new RegExp(`^${label}:\\s+([\\d.]+)`, "m"))?.[1]);
  return {
    types: num("Types"),
    instantiations: num("Instantiations"),
    memoryKB: num("Memory used"),
    checkMs: num("Check time") * 1000,
    errors: (text.match(/error TS\d+/g) ?? []).length,
    firstError: text.split("\n").find((l) => l.includes("error TS"))?.slice(0, 240),
  };
}

const results = [];
for (const name of fs.readdirSync(OUT).sort()) {
  const [variant, n] = name.split("-");
  const runs = Array.from({ length: RUNS }, () => diag(path.join(OUT, name)));
  const best = runs.reduce((a, b) => (b.checkMs < a.checkMs ? b : a));
  const lines = fs.readFileSync(path.join(OUT, name, "api-types.d.ts"), "utf8").split("\n").length;
  results.push({ variant, paths: Number(n), dtsLines: lines, ...best });
  process.stderr.write(`${name}: ${best.instantiations} inst, ${best.checkMs.toFixed(0)}ms, ${best.errors} err\n`);
}
results.sort((a, b) => a.variant.localeCompare(b.variant) || a.paths - b.paths);
console.log(JSON.stringify(results, null, 2));
