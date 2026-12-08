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
