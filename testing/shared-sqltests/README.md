# Shared SQL tests

The `.sqltest` files in this directory run on every sqltest backend.

## Where the tests run

The targets of the conformance Makefile that run all tests also run this
directory:

| Target | Backend |
|--------|---------|
| `make -C sqlite/conformance run-rust` | `rust` |
| `make -C sqlite/conformance run-cli` | `cli` with `zefirdb` |
| `make -C sqlite/conformance run-js` | `js` |
| `make -C sqlite/conformance test-sqlite` | `cli` with `sqlite3` (SQLite itself) |

The `check` target also checks the syntax of these files.

## Writing a shared test

- Use `@database :memory:` or `@database :temp:`.
- If SQLite does not support a feature, skip the file or the test on SQLite
  with `@skip-file-if sqlite "reason"` or `@skip-if sqlite "reason"`.

## Results that differ between backends

The default `expect` block applies to each backend that has no block of its
own. If a backend gives a different result, add an `expect @<backend>` block
for that backend.
