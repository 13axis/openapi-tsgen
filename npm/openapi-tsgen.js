#!/usr/bin/env node
// Runs the openapi-tsgen binary for this platform. The package manager installs exactly one
// platform package through optionalDependencies (matched on `os` and `cpu`); nothing is
// downloaded and no install script runs.
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";

const require = createRequire(import.meta.url);
const platform = `${process.platform}-${process.arch}`;
const name = `@axisma/openapi-tsgen-${platform}`;
const exe = process.platform === "win32" ? "openapi-tsgen.exe" : "openapi-tsgen";

let binary;
try {
  binary = require.resolve(`${name}/bin/${exe}`);
} catch {
  console.error(
    `openapi-tsgen: no binary for ${platform}. ${name} was not installed: either this ` +
      "platform isn't supported, or optional dependencies were skipped " +
      "(--no-optional, --omit=optional). Binaries for every supported platform are on " +
      "https://github.com/13axis/openapi-tsgen/releases",
  );
  process.exit(1);
}

const result = spawnSync(binary, process.argv.slice(2), { stdio: "inherit" });
if (result.error) {
  console.error(`openapi-tsgen: could not run ${binary}: ${result.error.message}`);
  process.exit(1);
}
if (result.signal) {
  process.kill(process.pid, result.signal);
}
process.exit(result.status ?? 1);
