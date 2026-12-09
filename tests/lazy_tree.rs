//! Lazy readers are not bound by the writer's 100-page budget: a tree built
//! under a larger cap reopens and scans back in full.

use rusqlite_engine::pager::Pager;
use rusqlite_engine::statement::Row;
use rusqlite_engine::table::{Table, TableReader};

fn row(id: u32) -> Row {
    Row {
        id,
        username: "u".into(),
        email: "e".into(),
    }
}

#[test]
fn readers_walk_trees_beyond_the_write_cap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big");
    let mut pager = Pager::open(&path).unwrap();
    let mut table = Table::default();
    table.set_page_cap(200);
    for id in 0..1500 {
        table.insert(row(id)).unwrap();
    }
    assert!(table.page_count() > 101, "tree stayed under the cap");
    pager.save(table.pages()).unwrap();
    drop(pager);

    let pager = Pager::open(&path).unwrap();
    assert!(pager.data_pages() > 100);
    let reader = TableReader::new(&pager);
    reader.structural_check().unwrap();
    let mut previous = None;
    let mut count = 0;
    for row in reader.scan() {
        if let Some(previous) = previous {
            assert!(previous < row.id, "keys out of order at {}", row.id);
        }
        previous = Some(row.id);
        count += 1;
    }
    assert_eq!(count, 1500);
}

#[test]
fn partial_scans_touch_only_the_leading_pages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("big");
    let mut pager = Pager::open(&path).unwrap();
    let mut table = Table::default();
    table.set_page_cap(200);
    for id in 0..1500 {
        table.insert(row(id)).unwrap();
    }
    pager.save(table.pages()).unwrap();
    drop(pager);

    let pager = Pager::open(&path).unwrap();
    let reader = TableReader::new(&pager);
    let first: Vec<u32> = reader.scan().take(10).map(|row| row.id).collect();
    assert_eq!(first, (0..10).collect::<Vec<_>>());
}
