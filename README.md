# rusqlite

A small, single-table database engine written in Rust. Insert rows out of order, scan them by primary key, and inspect the B+ tree that keeps them sorted. The CLI uses its own command language and file format.

## Run your first session

With a Rust toolchain that supports the 2024 edition, run this command from the repository root. Choose a fresh filename for the example.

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

A leaf page holds 13 rows. To watch the first split, run the example against a fresh file. It inserts IDs 1 through 14, prints the tree with `.btree`, then scans the rows with `select`.

```sh
cargo run --locked -- split.db < examples/first-split.txt
```

```mermaid
flowchart TD
    root["Root · separator key 13"]
    left["Leaf · IDs 1–13"]
    right["Leaf · ID 14"]
    root --> left
    root --> right
    left -. next leaf .-> right
```

The root stores 13, the largest key in its left child. A scan starts at the leftmost leaf and follows the next-leaf link to read the final row, ID 14. [View the example commands](examples/first-split.txt).

## How the engine opens and saves files

Each data page occupies 4,096 bytes. Format 3.0 reserves a separate header page and protects pages with CRC32C checksums. One process can open a database at a time.

The library reader fetches and caches pages as it visits them. The CLI checks the entire tree before showing its first prompt. On the first insert into an existing database, it loads the tree into a write buffer. The default writer supports up to 100 data pages. The reader can scan larger trees.

## Run the tests

```sh
cargo test --locked
```
