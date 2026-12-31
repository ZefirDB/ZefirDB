package zefirdb

import (
	"fmt"
	"os"
	"sync"
)

var initLibrary sync.Once

// LibraryConfig says where the native ZefirDB library is.
type LibraryConfig struct {
	// Path to the zefirdb_sdk_kit shared library. When empty, the
	// ZEFIRDB_GO_LIBRARY environment variable is used.
	Path string
}

// InitLibrary loads the native library once. The path is never guessed, so
// that a library planted in the working directory is not picked up.
func InitLibrary(config LibraryConfig) {
	initLibrary.Do(func() {
		path := config.Path
		if path == "" {
			path = os.Getenv("ZEFIRDB_GO_LIBRARY")
		}
		if path == "" {
			panic("unable to load zefirdb library: set ZEFIRDB_GO_LIBRARY to the zefirdb_sdk_kit shared library")
		}
		library, err := openLibrary(path)
		if err != nil {
			panic(fmt.Errorf("unable to load zefirdb library: %w", err))
		}
		registerZefirDb(library)
	})
}
