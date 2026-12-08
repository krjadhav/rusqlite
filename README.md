# rusqlite

A small, single-table database engine written in Rust. Insert rows out of order, scan them by primary key, and inspect the B+ tree that keeps them sorted. The CLI uses its own command language and file format.

## Run your first session

From the repository root, use Cargo to open a new database file.

```sh
cargo run --locked -- example.db
```

At the prompt, enter one command per line.

```text
db > insert 9 grace grace@example.org
Executed.
db > insert 2 ada ada@example.org
Executed.
db > select
(2, ada, ada@example.org)
(9, grace, grace@example.org)
Executed.
db > .exit
```

Run the same Cargo command again and enter `select` to see both rows. The engine buffers inserts in memory until you enter `.exit` or the input reaches EOF. A process killed before then loses that session’s inserts.

## Commands

| Command | What it does |
| --- | --- |
| `insert <id> <username> <email>` | Adds one row. The ID must be a unique unsigned 32-bit integer. Username and email are single tokens limited to 32 and 255 UTF-8 bytes respectively. |
| `select` | Prints every row in ascending ID order. |
| `.btree` | Prints the tree, including the keys that divide child pages. |
| `.constants` | Prints row, cell, and leaf page sizes. |
| `.dbinfo` | Shows the file format, page count, root page, and change counter. |
| `.exit` | Saves pending inserts and closes the database. |

## Inspect a page split

Start with an empty database and insert 14 distinct IDs. A leaf holds 13 rows, so the 14th insert splits it into two leaves. Run `.btree` to see the new root and its separator key. Run `select` to see how the scan follows the linked leaves in order.

The engine loads the whole tree into memory and supports up to 100 data pages of 4,096 bytes each. Format 3.0 adds a header page and verifies a CRC32C checksum on every page when opening the file. One process can open a database at a time.

## Run the tests

```sh
cargo test --locked
```
