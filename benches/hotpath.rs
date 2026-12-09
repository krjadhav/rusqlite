//! Wall-clock baselines for the three hot paths: `insert`, `scan` (full
//! `select`), and `open+load`. Each group runs the identical workload
//! against the bundled SQLite so the criterion output shows the delta.
//! Timings are reported, never asserted. Keep iterations short: the suite
//! is meant to fit a dev loop.

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use rusqlite::Connection;
use rusqlite_engine::pager::Pager;
use rusqlite_engine::statement::Row;
use rusqlite_engine::table::Table;
use std::hint::black_box;
use std::path::Path;
use std::time::Duration;

const SIZES: [u32; 4] = [10, 100, 500, 900];
// Random insertion splits mid-leaf, so leaves stay ~half full and the
// 100-page cap bites earlier: this permutation first overflows the table
// between 575 and 600 rows.
const RANDOM_SIZES: [u32; 4] = [10, 100, 500, 550];
const SCAN_ROWS: u32 = 900;

const SCHEMA: &str = "CREATE TABLE t (id INTEGER PRIMARY KEY, username TEXT, email TEXT);";

fn row(id: u32) -> Row {
    Row {
        id,
        username: "u".into(),
        email: "e".into(),
    }
}

// Ascending workload doubles the index to mirror the session tests' even
// keys; the random workload permutes those same keys.
fn keys_ascending(n: u32) -> Vec<u32> {
    (0..n).map(|i| 2 * i).collect()
}

fn keys_random(n: u32) -> Vec<u32> {
    let mut keys = keys_ascending(n);
    // Inline xorshift64 so the permutation is deterministic without a
    // dev-dependency on a RNG crate.
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    for i in (1..keys.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        keys.swap(i, seed as usize % (i + 1));
    }
    keys
}

fn insert_engine(keys: &[u32]) -> Table {
    let mut table = Table::default();
    for &key in keys {
        table.insert(row(key)).unwrap();
    }
    table
}

fn insert_sqlite(keys: &[u32]) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA).unwrap();
    let mut stmt = db.prepare("INSERT INTO t VALUES (?1, 'u', 'e')").unwrap();
    for &key in keys {
        stmt.execute([key]).unwrap();
    }
    drop(stmt);
    db
}

fn insert_group(c: &mut Criterion, name: &str, keys: fn(u32) -> Vec<u32>, sizes: [u32; 4]) {
    let mut group = c.benchmark_group(name);
    for n in sizes {
        let keys = keys(n);
        group.bench_with_input(
            criterion::BenchmarkId::new("engine", n),
            &keys,
            |b, keys| {
                b.iter_batched(
                    || (),
                    |_| black_box(insert_engine(keys)),
                    BatchSize::SmallInput,
                )
            },
        );
        group.bench_with_input(
            criterion::BenchmarkId::new("sqlite", n),
            &keys,
            |b, keys| {
                b.iter_batched(
                    || (),
                    |_| black_box(insert_sqlite(keys)),
                    BatchSize::SmallInput,
                )
            },
        );
    }
    group.finish();
}

fn scan_group(c: &mut Criterion) {
    let keys = keys_ascending(SCAN_ROWS);
    let table = insert_engine(&keys);
    let db = insert_sqlite(&keys);
    let mut select = db
        .prepare("SELECT id, username, email FROM t ORDER BY id")
        .unwrap();
    let mut group = c.benchmark_group("scan");
    group.bench_function("engine", |b| {
        b.iter(|| {
            let mut sum = 0_u64;
            for row in table.scan() {
                sum += black_box(row.id) as u64;
            }
            black_box(sum)
        })
    });
    group.bench_function("sqlite", |b| {
        b.iter(|| {
            let mut sum = 0_u64;
            {
                let mut rows = select.query([]).unwrap();
                while let Some(row) = rows.next().unwrap() {
                    sum += black_box(row.get::<_, u32>(0).unwrap()) as u64;
                }
            }
            black_box(sum)
        })
    });
    group.finish();
}

fn build_engine_db(path: &Path) {
    let (pager, bytes) = Pager::open(path).unwrap();
    assert!(bytes.is_empty());
    let table = insert_engine(&keys_ascending(SCAN_ROWS));
    pager.save(table.pages()).unwrap();
}

fn build_sqlite_db(path: &Path) {
    let db = Connection::open(path).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    let mut stmt = db.prepare("INSERT INTO t VALUES (?1, 'u', 'e')").unwrap();
    for key in keys_ascending(SCAN_ROWS) {
        stmt.execute([key]).unwrap();
    }
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
}

fn open_and_load_group(c: &mut Criterion) {
    let dir = tempfile::tempdir().unwrap();
    let engine_path = dir.path().join("engine.db");
    let sqlite_path = dir.path().join("sqlite.db");
    build_engine_db(&engine_path);
    build_sqlite_db(&sqlite_path);
    let mut group = c.benchmark_group("open_and_load");
    group.bench_function("engine", |b| {
        b.iter(|| {
            let (pager, bytes) = Pager::open(black_box(&engine_path)).unwrap();
            let table = Table::load(black_box(&bytes), pager.legacy).unwrap();
            black_box(table.page_count())
        })
    });
    group.bench_function("sqlite", |b| {
        b.iter(|| {
            // SQLite opens lazily; the count query forces the schema root
            // and every interior page of `t` to be read and decoded.
            let db = Connection::open(black_box(&sqlite_path)).unwrap();
            black_box(
                db.query_row("SELECT count(*) FROM t", [], |r| r.get::<_, u64>(0))
                    .unwrap(),
            )
        })
    });
    group.finish();
}

fn hotpath(c: &mut Criterion) {
    insert_group(c, "insert_ascending", keys_ascending, SIZES);
    insert_group(c, "insert_random", keys_random, RANDOM_SIZES);
    scan_group(c);
    open_and_load_group(c);
}

criterion_group! {
    name = benches;
    config = Criterion::default()
        .warm_up_time(Duration::from_millis(300))
        .measurement_time(Duration::from_secs(1))
        .sample_size(10);
    targets = hotpath
}
criterion_main!(benches);
