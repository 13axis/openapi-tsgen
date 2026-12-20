# Changesets

Every pull request that changes the generator adds a changeset:

```sh
pnpm install
pnpm changeset
```

It asks for the bump (patch, minor, major) and a one-line summary for the changelog, and
writes a Markdown file here. Commit it with the change.

On `main`, the Release workflow collects pending changesets into a "Version Packages" pull
request that bumps the version (package.json, Cargo.toml, Cargo.lock) and updates
CHANGELOG.md. Merging that pull request builds the binaries, publishes the npm packages and
creates the GitHub release.
