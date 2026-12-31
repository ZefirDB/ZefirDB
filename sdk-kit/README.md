# ZefirDB SDK kit

> **Building a Rust application?** Use the [`zefirdb`](https://crates.io/crates/zefirdb) crate instead. This crate is the low-level C ABI used to build language bindings; it is not the Rust SDK for end users.

Low-level, SQLite-compatible ZefirDB API to make building SDKs in any language simple and predictable. The core logic is implemented in Rust and exposed through a small, portable C ABI (zefirdb.h), so you can generate language bindings (e.g. via rust-bindgen) without re-implementing database semantics.

Key ideas:
- Async I/O: opt-in caller-driven I/O (ideal for event loops or io_uring), or library-driven I/O.
- Clear status codes: Done/Row/Io/Error/etc. No hidden blocking or exceptions.
- Minimal surface: open database, connect, prepare, bind, step/execute, read rows, finalize.
- Ownership model and lifetimes are explicit for C consumers.
- Optional page codecs: callers can provide a synchronous page transform callback table to decode/encode legacy encrypted database pages without linking that crypto into ZefirDB core.

Note: zefirdb.h is the single C header exported by the crate and can be translated to bindings.rs with rust-bindgen.

## External page codecs

`zefirdb_database_config_t.page_codec` accepts a versioned `zefirdb_page_codec_v1_t` callback table. The callbacks transform complete page images between on-disk bytes and plaintext SQLite pages. They are intended for compatibility layers such as legacy SQLite codec formats where the application supplies the crypto implementation.

Codec rules:

- callbacks are synchronous and must not perform ZefirDB I/O or re-enter the same database;
- `probe_header` may inspect the raw first 512 bytes and report page size/reserved bytes before ZefirDB parses page 1;
- `decode_page` and `encode_page` receive a page number and location (`DATABASE` or `WAL`) and must write exactly one page to the output buffer;
- `codec_id` must be a stable, non-secret identifier for the codec configuration and must change whenever the page transform could produce different bytes;
- the callback context and function pointers must remain valid until the codec `destroy` callback is invoked;
- callback failures are surfaced as database open/read/write errors.

Language bindings can expose this generic surface by wrapping `zefirdb_page_codec_v1_t`
with binding-specific lifetime management for the callback context.

## Rust example

The example also depends on the `zefirdb_core` crate for `Value` and `OpenFlags`.

```rust
use zefirdb_core::{OpenFlags, Value};
use zefirdb_sdk_kit::{
    rsapi::{ZefirDatabase, ZefirDatabaseConfig, ZefirDBError, ZefirStatusCode},
    IoBackend,
};

fn main() -> Result<(), ZefirDBError> {
    // Create the database holder (not opened yet).
    let db = ZefirDatabase::new(ZefirDatabaseConfig {
        path: ":memory:".to_string(),
        experimental_features: None,
        // When true, step/execute may return Io and you should call run_io() to progress.
        async_io: true,
        encryption: None,
        vfs: IoBackend::Default,
        io: None,
        db_file: None,
        page_codec: None,
        open_flags: OpenFlags::default(),
    });

    // Open and connect.
    while db.open()?.is_io() {
        db.io()?.step()?;
    }
    let conn = db.connect()?;

    // Prepare, bind, and step a simple query.
    let mut stmt = conn.prepare_single("SELECT :greet || ' ZefirDB'")?;
    // The parameter name includes its prefix; positions are 1-based.
    let position = stmt.named_position(":greet")?;
    stmt.bind_positional(position, Value::from_text("Hello"))?;

    loop {
        match stmt.step(None)? {
            ZefirStatusCode::Row => {
                // Read the current row value.
                match stmt.row_value(0)? {
                    Value::Text(t) => println!("{}", t.as_str()),
                    other => println!("row[0] = {other:?}"),
                }
            }
            ZefirStatusCode::Io => {
                // Drive one iteration of the I/O backend.
                stmt.run_io()?;
            }
            ZefirStatusCode::Done => break,
        }
    }

    // Finalize to complete the statement cleanly (may also return Io).
    match stmt.finalize(None)? {
        ZefirStatusCode::Io => {
            // If needed, drive IO and finalize again.
            stmt.run_io()?;
            let _ = stmt.finalize(None)?;
        }
        _ => {}
    }

    Ok(())
}
```

## C example

```c
#include <stdio.h>
#include <string.h>
#include <stdbool.h>
#include "zefirdb.h"

// Print the error message returned through an error_opt_out parameter and free it.
static void report_error(const char *what, zefirdb_status_code_t code, const char *error) {
    fprintf(stderr, "%s failed (code %d): %s\n", what, (int)code, error ? error : "(no message)");
    zefirdb_str_deinit(error);
}

int main(void) {
    const zefirdb_database_t *db = NULL;
    zefirdb_connection_t *conn = NULL;
    zefirdb_statement_t *stmt = NULL;
    const char *error = NULL;
    zefirdb_status_code_t rc;
    int exit_code = 1;

    // Optional: initialize logging (stdout example) and/or set log level via environment.
    // zefirdb_setup(&(zefirdb_config_t){ .logger = NULL, .log_level = "info" }, NULL);

    // Create database holder (not opened yet). Enable caller-driven async I/O.
    zefirdb_database_config_t config = {
        .path = ":memory:",
        .experimental_features = NULL,
        .async_io = true,
    };
    rc = zefirdb_database_new(&config, &db, &error);
    if (rc != ZEFIRDB_OK) { report_error("zefirdb_database_new", rc, error); return 1; }

    rc = zefirdb_database_open(db, &error);
    if (rc != ZEFIRDB_OK) { report_error("zefirdb_database_open", rc, error); goto cleanup; }

    rc = zefirdb_database_connect(db, &conn, &error);
    if (rc != ZEFIRDB_OK) { report_error("zefirdb_database_connect", rc, error); goto cleanup; }

    rc = zefirdb_connection_prepare_single(conn, "SELECT :greet || ' ZefirDB'", &stmt, &error);
    if (rc != ZEFIRDB_OK) { report_error("zefirdb_connection_prepare_single", rc, error); goto cleanup; }

    // Look up the 1-based position of a named parameter (the name includes its prefix),
    // then bind a value at that position.
    int64_t position = zefirdb_statement_named_position(stmt, ":greet");
    if (position < 0) { fprintf(stderr, "parameter :greet not found\n"); goto cleanup; }
    const char *greet = "Hello";
    rc = zefirdb_statement_bind_positional_text(stmt, (size_t)position, greet, strlen(greet));
    if (rc != ZEFIRDB_OK) { report_error("zefirdb_statement_bind_positional_text", rc, NULL); goto cleanup; }

    // Drive the statement: handle ROW/IO/DONE.
    for (;;) {
        rc = zefirdb_statement_step(stmt, &error);
        if (rc == ZEFIRDB_IO) {
            // Run one iteration of the IO backend and continue.
            rc = zefirdb_statement_run_io(stmt, &error);
            if (rc != ZEFIRDB_OK) { report_error("zefirdb_statement_run_io", rc, error); goto cleanup; }
            continue;
        }
        if (rc == ZEFIRDB_ROW) {
            // Row values are valid only until the next operation on the statement.
            if (zefirdb_statement_row_value_kind(stmt, 0) == ZEFIRDB_TYPE_TEXT) {
                const char *text = zefirdb_statement_row_value_bytes_ptr(stmt, 0);
                int64_t len = zefirdb_statement_row_value_bytes_count(stmt, 0);
                fwrite(text, 1, (size_t)len, stdout);
                fputc('\n', stdout);
            }
            continue;
        }
        if (rc == ZEFIRDB_DONE) break;
        report_error("zefirdb_statement_step", rc, error);
        goto cleanup;
    }

    // Finalize returns ZEFIRDB_DONE when complete; with async_io it may return ZEFIRDB_IO first.
    for (;;) {
        rc = zefirdb_statement_finalize(stmt, &error);
        if (rc == ZEFIRDB_DONE) break;
        if (rc == ZEFIRDB_IO) {
            rc = zefirdb_statement_run_io(stmt, &error);
            if (rc != ZEFIRDB_OK) { report_error("zefirdb_statement_run_io", rc, error); goto cleanup; }
            continue;
        }
        report_error("zefirdb_statement_finalize", rc, error);
        goto cleanup;
    }
    exit_code = 0;

cleanup:
    // Clean up handles.
    zefirdb_statement_deinit(stmt);
    zefirdb_connection_deinit(conn);
    zefirdb_database_deinit(db);
    return exit_code;
}
```
