# Changesets

Every pull request that changes the generator adds a changeset:

```sh
pnpm install
pnpm changeset
```

It asks for the bump (patch, minor, major) and a one-line summary for the changelog, and
writes a Markdown file here. Commit it with the change.

## Releasing

Versioning is done by hand: no workflow in this repository can push branches or open pull
requests. When `main` has the changesets you want to release:

```sh
git switch main && git pull
git switch -c release
GITHUB_TOKEN="$(gh auth token)" pnpm run version   # package.json, Cargo.toml, Cargo.lock, CHANGELOG.md
git commit -am "chore: version packages"
git push -u origin release
gh pr create --title "chore: version packages" --fill
```

(The token lets the changelog link each entry to its pull request and author; it is only
used to read from GitHub.)

Merging that pull request leaves `main` with no pending changesets and a version npm doesn't
have yet. The Release workflow then builds the binaries, stages the npm packages and creates
the GitHub release. The new version goes live on npm once a maintainer approves each staged
package with 2FA (`npm stage list`, `npm stage approve <stage-id>`, or on npmjs.com): the
five platform packages first, @axisma/openapi-tsgen last.

## A version on npm without a GitHub release

The workflow skips a version npm already has, so if its GitHub release job didn't run (as
for 0.1.0), create the release by hand. npm's provenance names the commit and the workflow
run that built the version: the tag goes on that commit, and the binaries come from that
run, so they are the attested build.

```sh
V=0.1.0
read -r SHA RUN < <(curl -fsS "https://registry.npmjs.org/-/npm/v1/attestations/@axisma%2fopenapi-tsgen@$V" |
  node -e 'const a = JSON.parse(require("fs").readFileSync(0)).attestations.find((a) => a.predicateType.includes("slsa"));
    const p = JSON.parse(Buffer.from(a.bundle.dsseEnvelope.payload, "base64")).predicate;
    console.log(p.buildDefinition.resolvedDependencies[0].digest.gitCommit, p.runDetails.metadata.invocationId.split("/").at(-3))')
gh run download "$RUN" --repo 13axis/openapi-tsgen --name release --dir "release-$V"
(cd "release-$V" && sha256sum -c SHA256SUMS)
gh release create "v$V" --repo 13axis/openapi-tsgen --target "$SHA" --title "v$V" --generate-notes \
  "release-$V"/binaries/* "release-$V"/SHA256SUMS
```

The run's files are kept for 7 days. After that, create the release without them (drop the
download and the file arguments): the npm packages still carry every binary.
