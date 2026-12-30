# @axisma/openapi-tsgen

## 0.2.1

### Patch Changes

- [`63d6dc0`](https://github.com/13axis/openapi-tsgen/commit/63d6dc0e5d44dfac8b70e397605f87cf1405fbb1) Thanks [@abellaismail7](https://github.com/abellaismail7)! - `--shared-shapes` no longer exports `S1`, `S2`…: the output ends with `export {};`.

## 0.2.0

### Minor Changes

- [`c79664c`](https://github.com/13axis/openapi-tsgen/commit/c79664c88b91e50ce8c5e67c3ddcc5500b1156a3) Thanks [@abellaismail7](https://github.com/abellaismail7)! - Add `--minify`: the same types on one line, without comments (except `@deprecated`), line breaks or unneeded spaces.

- [`c79664c`](https://github.com/13axis/openapi-tsgen/commit/c79664c88b91e50ce8c5e67c3ddcc5500b1156a3) Thanks [@abellaismail7](https://github.com/abellaismail7)! - Add `--shared-shapes`: object types that repeat are written once, as `type S1 = { … }`, and referred to by name.
