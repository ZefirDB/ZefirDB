<p align="center">
  <h1 align="center">ZefirDB for JavaScript</h1>
</p>


## About

This package is the ZefirDB in-memory database library for JavaScript.

ZefirDB is pre-alpha: not for production. Packages are not published yet; build from this repository.

## Features

- **SQLite compatible:** SQLite query language and file format support ([status](https://github.com/ZefirDB/ZefirDB/blob/main/COMPAT.md)).
- **In-process**: No network overhead, runs directly in your Node.js process
- **TypeScript support**: Full TypeScript definitions included
- **Cross-platform**: Supports Linux (x86 and arm64), macOS, Windows and browsers (through WebAssembly)

## Installation

```bash
npm install zefirdb
```

## Getting Started

### In-Memory Database

```javascript
import { connect } from 'zefirdb';

// Create an in-memory database
const db = await connect(':memory:');

// Create a table
await db.exec(
  'CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, email TEXT)'
);

// Insert data
const insert = db.prepare('INSERT INTO users (name, email) VALUES (?, ?)');
await insert.run('Alice', 'alice@example.com');
await insert.run('Bob', 'bob@example.com');

// Query data
const users = await db.prepare('SELECT * FROM users').all();
console.log(users);
// Output: [
//   { id: 1, name: 'Alice', email: 'alice@example.com' },
//   { id: 2, name: 'Bob', email: 'bob@example.com' }
// ]
```

### File-Based Database

```javascript
import { connect } from 'zefirdb';

// Create or open a database file
const db = await connect('my-database.db');

// Create a table
await db.exec(`
  CREATE TABLE IF NOT EXISTS posts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    content TEXT,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP
  )
`);

// Insert a post
const insertPost = db.prepare('INSERT INTO posts (title, content) VALUES (?, ?)');
const result = await insertPost.run('Hello World', 'This is my first blog post!');

console.log(`Inserted post with ID: ${result.lastInsertRowid}`);
```

### Transactions

```javascript
import { connect } from 'zefirdb';

const db = await connect('transactions.db');

// Using transactions for atomic operations
const transaction = db.transactionAsync(async (txn, users) => {
  const insert = await txn.prepare('INSERT INTO users (name, email) VALUES (?, ?)');
  for (const user of users) {
    await insert.run(user.name, user.email);
  }
});

// Execute transaction
await transaction([
  { name: 'Alice', email: 'alice@example.com' },
  { name: 'Bob', email: 'bob@example.com' }
]);
```

### WebAssembly Support

ZefirDB can run in browsers using WebAssembly. Check the `browser.js` and WASM artifacts for browser usage.

## API Reference

For complete API documentation, see [JavaScript API Reference](https://github.com/ZefirDB/ZefirDB/blob/main/docs/javascript-api-reference.md).

## License

Apache-2.0 AND MIT. See [LICENSE](https://github.com/ZefirDB/ZefirDB/blob/main/LICENSE) and [LICENSE-MIT-TURSO](https://github.com/ZefirDB/ZefirDB/blob/main/LICENSE-MIT-TURSO).

## Support

- [GitHub Issues](https://github.com/ZefirDB/ZefirDB/issues)
