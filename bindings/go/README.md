# ZefirDB for Go

Go driver for [ZefirDB](https://github.com/ZefirDB/ZefirDB), an in-process SQL database. Pre-alpha: not for production.
The driver uses [purego](https://github.com/ebitengine/purego), so it needs no CGO.

## Installation

ZefirDB is pre-alpha: not for production. Packages are not published yet; build from this repository.

No prebuilt native libraries are published. Build the library from this repository and point the driver at it:

```bash
cargo build --release -p zefirdb_sdk_kit --features fts
export ZEFIRDB_GO_LIBRARY="$PWD/target/release/libzefirdb_sdk_kit.so" # .dylib on macOS, zefirdb_sdk_kit.dll on Windows
```

## Get Started

```go
package main

import (
	"database/sql"
	"fmt"
	"os"

	_ "github.com/ZefirDB/ZefirDB/bindings/go"
)

func main() {
	conn, err := sql.Open("zefirdb", ":memory:")
	if err != nil {
		fmt.Printf("Error: %v\n", err)
		os.Exit(1)
	}
	sql := "CREATE table go_zefirdb (foo INTEGER, bar TEXT)"
	_, _ = conn.Exec(sql)

	sql = "INSERT INTO go_zefirdb (foo, bar) values (?, ?)"
	stmt, _ := conn.Prepare(sql)
	defer stmt.Close()
	_, _ = stmt.Exec(42, "zefirdb")
	rows, _ := conn.Query("SELECT * from go_zefirdb")
	defer rows.Close()
	for rows.Next() {
		var a int
		var b string
		_ = rows.Scan(&a, &b)
		fmt.Printf("%d, %s\n", a, b) // 42, zefirdb
	}
}
```

## License

Apache-2.0 AND MIT. See [LICENSE](https://github.com/ZefirDB/ZefirDB/blob/main/LICENSE) and [LICENSE-MIT-TURSO](https://github.com/ZefirDB/ZefirDB/blob/main/LICENSE-MIT-TURSO).
