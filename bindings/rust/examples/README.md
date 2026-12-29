# Rust Examples

```bash
cargo run --package turso --example example
cargo run --package turso --example example_struct
cargo run --package turso --example concurrent_writes
```

## Examples

| Example | Description |
|---------|-------------|
| `example` | Basic queries, prepared statements, and pragma usage |
| `example_struct` | Mapping rows to structs using transactions |
| `concurrent_writes` | MVCC mode: 16 concurrent writers using `BEGIN CONCURRENT` |
