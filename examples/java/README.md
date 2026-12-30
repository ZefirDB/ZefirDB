# Java Examples

## Prerequisites

1. Java 8 or higher
2. Build the native library:
   ```bash
   cd /path/to/zefirdb
   cargo build --release -p zefirdb-java
   ```

## Encryption

From the `bindings/java` directory:

```bash
cd bindings/java
./gradlew runEncryptionExample
```