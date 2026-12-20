// Builds the npm packages from release binaries. Uses only Node's standard library, so the
// release jobs that run it install nothing.
//
//   node npm/assemble.mjs <binaries dir> <out dir>
//
// <binaries dir>/<platform>/openapi-tsgen[.exe] for each platform below; <out dir> receives
// one directory per package, ready for `npm pack`. The version comes from Cargo.toml.
import { chmodSync, copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

// npm `os` and `cpu` values, which are Node's process.platform and process.arch.
// The Linux binaries are static (musl), so they run on glibc and musl distributions alike.
const PLATFORMS = [
  { platform: "linux-x64", os: "linux", cpu: "x64", target: "x86_64-unknown-linux-musl" },
  { platform: "linux-arm64", os: "linux", cpu: "arm64", target: "aarch64-unknown-linux-musl" },
  { platform: "darwin-arm64", os: "darwin", cpu: "arm64", target: "aarch64-apple-darwin" },
  { platform: "darwin-x64", os: "darwin", cpu: "x64", target: "x86_64-apple-darwin" },
  { platform: "win32-x64", os: "win32", cpu: "x64", target: "x86_64-pc-windows-msvc" },
];

const root = new URL("..", import.meta.url).pathname;

function cargoVersion() {
  const cargo = readFileSync(join(root, "Cargo.toml"), "utf8");
  const match = /^\[package\][^[]*?^version\s*=\s*"([^"]+)"/m.exec(cargo);
  if (!match) throw new Error("no [package] version in Cargo.toml");
  return match[1];
}

// Fields every package shares. npm provenance requires repository.url to name the
// repository the workflow ran in.
const common = (version) => ({
  version,
  license: "MIT",
  repository: { type: "git", url: "git+https://github.com/13axis/openapi-tsgen.git" },
  homepage: "https://github.com/13axis/openapi-tsgen#readme",
  publishConfig: { access: "public", provenance: true },
});

function write(dir, pkg) {
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "package.json"), `${JSON.stringify(pkg, null, 2)}\n`);
  copyFileSync(join(root, "LICENSE"), join(dir, "LICENSE"));
}

function main([binaries, out]) {
  if (!binaries || !out) {
    console.error("usage: node npm/assemble.mjs <binaries dir> <out dir>");
    process.exit(2);
  }
  const version = cargoVersion();

  for (const p of PLATFORMS) {
    const exe = p.os === "win32" ? "openapi-tsgen.exe" : "openapi-tsgen";
    const dir = join(out, `openapi-tsgen-${p.platform}`);
    write(dir, {
      name: `@axisma/openapi-tsgen-${p.platform}`,
      ...common(version),
      description: `The ${p.platform} binary of @axisma/openapi-tsgen (${p.target})`,
      os: [p.os],
      cpu: [p.cpu],
      files: ["bin"],
      preferUnplugged: true,
    });
    mkdirSync(join(dir, "bin"));
    copyFileSync(join(binaries, p.platform, exe), join(dir, "bin", exe));
    chmodSync(join(dir, "bin", exe), 0o755);
    writeFileSync(
      join(dir, "README.md"),
      `# @axisma/openapi-tsgen-${p.platform}\n\nThe ${p.platform} binary of ` +
        "[@axisma/openapi-tsgen](https://www.npmjs.com/package/@axisma/openapi-tsgen). " +
        "Install that package instead; it picks this one on this platform.\n",
    );
  }

  const dir = join(out, "openapi-tsgen");
  write(dir, {
    name: "@axisma/openapi-tsgen",
    ...common(version),
    description:
      "OpenAPI 3.x to TypeScript generator, drop-in for openapi-typescript, with a precomputed Routes map",
    type: "module",
    bin: { "openapi-tsgen": "bin/openapi-tsgen.js" },
    files: ["bin"],
    engines: { node: ">=18" },
    optionalDependencies: Object.fromEntries(
      PLATFORMS.map((p) => [`@axisma/openapi-tsgen-${p.platform}`, version]),
    ),
  });
  mkdirSync(join(dir, "bin"));
  copyFileSync(join(root, "npm", "openapi-tsgen.js"), join(dir, "bin", "openapi-tsgen.js"));
  chmodSync(join(dir, "bin", "openapi-tsgen.js"), 0o755);
  copyFileSync(join(root, "README.md"), join(dir, "README.md"));

  console.log(`assembled ${PLATFORMS.length + 1} packages at version ${version} in ${out}`);
}

main(process.argv.slice(2));
