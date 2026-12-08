use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn session(path: &Path, commands: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rusqlite"))
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(commands.as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn reopen_after_exit_and_eof() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("table");
    assert_eq!(
        session(&path, "insert 7 Ada ada@example.org\n.exit\n"),
        "db > Executed.\ndb > "
    );
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 4096);
    assert_eq!(
        session(&path, "select\n"),
        "db > (7, Ada, ada@example.org)\nExecuted.\ndb > "
    );
}

#[test]
fn keys_are_unique_and_ordered() {
    let dir = tempfile::tempdir().unwrap();
    let out = session(
        &dir.path().join("table"),
        "insert 9 nine n\ninsert 0 zero z\ninsert 9 repeated r\n.btree\nselect\n.constants\n",
    );
    assert!(out.contains("Error: Duplicate key."));
    assert!(out.contains("Tree:\n- leaf (size 2)\n  - 0\n  - 9\n"));
    assert!(out.contains("(0, zero, z)\n(9, nine, n)\nExecuted."));
    assert!(out.contains("LEAF_NODE_MAX_CELLS: 13"));
}

#[test]
fn scans_across_leaf_splits_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("table");
    let inserts: String = (0..30).rev().map(|i| format!("insert {i} u e\n")).collect();
    assert!(!session(&path, &inserts).contains("Error"));
    let scan: String = (0..30).map(|i| format!("({i}, u, e)\n")).collect();
    let out = session(&path, "insert 8 x x\nselect\n.btree\n");
    assert!(out.contains("Error: Duplicate key."));
    assert!(out.contains(&scan));
    assert!(out.contains("- internal (size 3)"));
}
