//! Differential capacity measurement against real SQLite.
//!
//! Our engine caps a database at one header page plus 100 data pages of
//! 4,096 bytes (413,696 bytes total). SQLite's page 1 doubles as the schema
//! root, so the matching budget is `PRAGMA page_count <= 101`. Each workload
//! first replays the identical 1,009-key sequence from `tests/session.rs`
//! (`u`/`e` payload values included), then extends the same pattern over
//! successive 2,018-wide key bands until the budget refuses the next page.
//! Run with `cargo test --locked differential -- --nocapture` for the table.

use rusqlite::Connection;

const PAGE_CAP: i64 = 101;
const DOMAIN: i64 = 1009;
const BAND: i64 = 2 * DOMAIN;
const IDENTICAL: i64 = 1009;

#[derive(Debug)]
struct Measurement {
    identical_pages: i64,
    rows: u64,
    pages: i64,
    file_bytes: u64,
    leaves: Option<i64>,
    internal: Option<i64>,
    leaf_fill: Option<f64>,
    fullest_leaf: Option<i64>,
}

fn page_count(db: &Connection) -> i64 {
    db.query_row("PRAGMA page_count", [], |row| row.get(0))
        .unwrap()
}

fn measure(name: &str, key: fn(i64) -> i64) -> Measurement {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "PRAGMA page_size = 4096;
         PRAGMA journal_mode = MEMORY;
         PRAGMA synchronous = OFF;
         CREATE TABLE t (id INTEGER PRIMARY KEY, username TEXT, email TEXT);",
    )
    .unwrap();
    let page_size: i64 = db
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .unwrap();
    assert_eq!(page_size, 4096);

    let mut insert = db.prepare("INSERT INTO t VALUES (?1, 'u', 'e')").unwrap();
    let (mut rows, mut identical_pages, mut pages) = (0_u64, 0_i64, 0_i64);
    db.execute_batch("BEGIN").unwrap();
    for i in 0.. {
        insert.execute([key(i)]).unwrap();
        let count = page_count(&db);
        if count > PAGE_CAP {
            // The page-growing insert does not count: undo it and stop. The
            // freed page stays on the freelist, so `page_count` keeps the
            // higher reading; `pages` below stays at the last accepted state.
            db.execute("DELETE FROM t WHERE id = ?1", [key(i)]).unwrap();
            break;
        }
        rows += 1;
        pages = count;
        if i + 1 == IDENTICAL {
            identical_pages = count;
        }
    }
    db.execute_batch("COMMIT").unwrap();
    drop(insert);

    // Leaf/internal breakdown via the dbstat vtab when the build provides it.
    let stats = db
        .prepare(
            "SELECT pagetype, count(*), sum(pgsize - unused), sum(pgsize), max(ncell)
             FROM dbstat WHERE name = 't' GROUP BY pagetype",
        )
        .and_then(|mut stmt| {
            stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()
        })
        .ok();
    let (mut leaves, mut internal, mut leaf_fill, mut fullest_leaf) = (None, None, None, None);
    if let Some(stats) = stats {
        for (pagetype, count, used, size, max_ncell) in stats {
            match pagetype.as_str() {
                "leaf" => {
                    leaves = Some(count);
                    leaf_fill = Some(used as f64 / size as f64);
                    fullest_leaf = Some(max_ncell);
                }
                "internal" => internal = Some(count),
                _ => {}
            }
        }
    }

    Measurement {
        identical_pages,
        rows,
        pages,
        file_bytes: pages as u64 * 4096,
        leaves,
        internal,
        leaf_fill,
        fullest_leaf,
    }
}

#[test]
fn sqlite_capacity_at_identical_budget() {
    type Workload = (&'static str, u64, fn(i64) -> i64);
    let workloads: [Workload; 3] = [
        ("ascending", 949, |i| 2 * i),
        ("descending", 949, |i| {
            2016 - 2 * (i % DOMAIN) + BAND * (i / DOMAIN)
        }),
        ("stride 53", 628, |i| {
            2 * ((i * 53) % DOMAIN) + BAND * (i / DOMAIN)
        }),
    ];
    println!("workload   | ours first-refusal | SQLite rows at <=101 pages | delta");
    for (name, ours, key) in workloads {
        let m = measure(name, key);
        // The identical 1,009-key sequence must fit: tiny variable-length
        // cells cannot exhaust 100 pages on 1,009 rows.
        assert!(m.identical_pages <= PAGE_CAP, "{name}: {m:?} identical");
        assert!(
            m.rows > ours,
            "{name}: SQLite accepted {} rows, ours {ours}",
            m.rows
        );
        assert!(m.pages <= PAGE_CAP, "{name}: {} pages", m.pages);
        println!(
            "{name:<10} | {ours:>18} | {:>26} | +{}",
            m.rows,
            m.rows - ours
        );
        println!(
            "  identical 1,009 rows used {} pages; budget hit at {} pages \
             ({} bytes); leaves {:?}, internal {:?}, leaf byte-fill {:?}, \
             fullest leaf {:?} cells",
            m.identical_pages,
            m.pages,
            m.file_bytes,
            m.leaves,
            m.internal,
            m.leaf_fill,
            m.fullest_leaf
        );
    }
}
