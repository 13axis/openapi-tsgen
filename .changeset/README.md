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
