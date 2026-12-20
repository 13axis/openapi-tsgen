// Copies package.json's version, which changesets bumps, to Cargo.toml and Cargo.lock.
// Runs after `changeset version` in the release workflow's version job; Node standard
// library only.
import { readFileSync, writeFileSync } from "node:fs";

const root = new URL("..", import.meta.url).pathname;
const { version } = JSON.parse(readFileSync(`${root}package.json`, "utf8"));

function replace(file, pattern) {
  const text = readFileSync(`${root}${file}`, "utf8");
  if (!pattern.test(text)) throw new Error(`no openapi-tsgen version in ${file}`);
  writeFileSync(`${root}${file}`, text.replace(pattern, `$1${version}$2`));
}

replace("Cargo.toml", /(\[package\][^[]*?^version = ")[^"]+(")/m);
replace("Cargo.lock", /(\[\[package\]\]\nname = "openapi-tsgen"\nversion = ")[^"]+(")/);
console.log(`Cargo.toml and Cargo.lock set to ${version}`);
