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
    let mut input = child.stdin.take().unwrap();
    let result = std::thread::scope(|scope| {
        scope.spawn(move || input.write_all(commands.as_bytes()).unwrap());
        child.wait_with_output().unwrap()
    });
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
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 8192);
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
    assert!(out.contains("- internal (size 2)"));
}

#[test]
fn recursive_splits_survive_reopen_and_later_inserts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree");
    // Multiplication by 53 permutes all residues modulo the prime 401.
    for batch in 0..4 {
        let commands: String = (batch * 100..(batch + 1) * 100)
            .map(|i| format!("insert {} row{i} e\n", i * 53 % 401))
            .collect();
        assert_eq!(session(&path, &commands).matches("Executed.").count(), 100);
    }
    let mut expected: Vec<_> = (0..400).map(|i| (i * 53 % 401, i)).collect();
    expected.sort_unstable();
    let rows: String = expected
        .iter()
        .map(|(key, i)| format!("({key}, row{i}, e)\n"))
        .collect();
    assert_eq!(
        session(&path, "select\n"),
        format!("db > {rows}Executed.\ndb > ")
    );
}

#[test]
fn rejected_split_preserves_existing_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree");
    let inserts: String = (0..1500).map(|i| format!("insert {i} u e\n")).collect();
    let out = session(&path, &inserts);
    let accepted = out.matches("Executed.").count();
    assert!(accepted > 100 && accepted < 1500);
    assert_eq!(out.matches("Error: Table full.").count(), 1500 - accepted);
    let rows: String = (0..accepted).map(|i| format!("({i}, u, e)\n")).collect();
    assert_eq!(
        session(&path, "select\n"),
        format!("db > {rows}Executed.\ndb > ")
    );
}

#[test]
fn malformed_file_is_rejected_without_overwriting_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tree");
    for bytes in [vec![0; 17], vec![0xff; 4096]] {
        std::fs::write(&path, &bytes).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_rusqlite"))
            .arg(&path)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn legacy_files_upgrade_only_after_a_successful_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy");
    let mut leaf = vec![0; 4096];
    leaf[..2].copy_from_slice(&[1, 1]);
    leaf[6] = 1;
    leaf[14] = 9;
    leaf[18] = 9;
    leaf[22] = b'u';
    leaf[55] = b'e';
    std::fs::write(&path, &leaf).unwrap();
    assert!(session(&path, "select\n.dbinfo\n").contains("Database format: legacy"));
    assert_eq!(std::fs::read(&path).unwrap(), leaf);
    session(&path, "insert 10 new e\n");
    let upgraded = std::fs::read(&path).unwrap();
    assert!(upgraded.starts_with(b"RUSQLDB\0"));
    let scan = session(&path, "select\n.dbinfo\n");
    assert!(scan.contains("(9, u, e)\n(10, new, e)"));
    assert!(scan.contains("Change counter: 1"));
    assert_eq!(upgraded, std::fs::read(&path).unwrap());
}

#[test]
fn corrupted_payload_fails_before_the_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("damaged");
    session(&path, "insert 3 name mail\n");
    let mut data = std::fs::read(&path).unwrap();
    data[4096 + 22] ^= 1;
    std::fs::write(&path, &data).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rusqlite"))
        .arg(&path)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("checksum mismatch on page 1"));
    assert_eq!(data, std::fs::read(&path).unwrap());
}

#[test]
fn monotonic_insert_fill_factor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ascending");
    let commands: String = (0..1009).map(|id| format!("insert {id} u e\n")).collect();
    let out = session(&path, &commands);
    let (successes, _) = out.split_once("db > Error: Table full.\n").unwrap();
    let accepted = successes.matches("db > Executed.\n").count();
    assert_eq!(successes, "db > Executed.\n".repeat(accepted));
    // At the old limit, 53 completed leaves each had six unused slots.
    assert!(accepted >= 384 + 53 * 6, "accepted {accepted} rows");
    let tree = session(&path, ".btree\n");
    assert_eq!(tree.matches("- leaf (size 13)").count() * 13, accepted);
}

#[test]
fn full_table_can_fill_other_leaves() {
    // 1009 is prime, so the stride visits every even key exactly once.
    let domain = 1009;
    let orders = [
        ("ascending", (0..domain).collect::<Vec<_>>()),
        ("descending", (0..domain).rev().collect()),
        ("stride 53", (0..domain).map(|i| i * 53 % domain).collect()),
    ];
    for (name, order) in orders {
        let dir = tempfile::tempdir().unwrap();
        let keys: Vec<_> = order.iter().map(|i| 2 * i).collect();
        let insert = |key: &usize| format!("insert {key} u e\n");
        let commands: String = keys.iter().map(insert).collect();
        let probe = session(&dir.path().join("probe"), &commands);
        let first_full = probe
            .split("db > ")
            .skip(1)
            .position(|reply| reply == "Error: Table full.\n")
            .expect("even-key workload should exhaust the page budget");

        // Replay only through the first refusal so later even inserts in the
        // probe cannot affect how much room the odd keys find.
        let path = dir.path().join("replay");
        let commands: String = keys[..=first_full].iter().map(insert).collect();
        assert_eq!(
            session(&path, &commands),
            format!(
                "{}db > Error: Table full.\ndb > ",
                "db > Executed.\n".repeat(first_full)
            )
        );
        let before = session(&path, ".btree\n");
        let leaves = before.matches("- leaf (size ").count();

        let odds: Vec<_> = (0..domain).map(|i| 2 * i + 1).collect();
        let commands: String = odds.iter().map(insert).collect();
        let out = session(&path, &commands);
        let mut replies = out.split("db > ").skip(1);
        let mut accepted = keys[..first_full].to_vec();
        for key in odds {
            match replies.next() {
                Some("Executed.\n") => accepted.push(key),
                Some("Error: Table full.\n") => {}
                reply => panic!("unexpected reply to insert {key}: {reply:?}"),
            }
        }
        assert_eq!(replies.collect::<Vec<_>>(), [""]);

        println!(
            "{name}: {first_full} before refusal, {leaves} leaves, {} more rows",
            accepted.len() - first_full
        );

        accepted.sort_unstable();
        let rows: String = accepted.iter().map(|k| format!("({k}, u, e)\n")).collect();
        assert_eq!(
            session(&path, "select\n"),
            format!("db > {rows}Executed.\ndb > ")
        );
        let internal = before.matches("- internal (size ").count();
        let expected = match name {
            "ascending" => (949, 73, 27, 0),
            "descending" => (949, 73, 27, 0),
            "stride 53" => (628, 70, 29, 295),
            _ => unreachable!(),
        };
        assert_eq!(
            (first_full, leaves, internal, accepted.len() - first_full),
            expected,
            "{name}"
        );
        let after = session(&path, ".dbinfo\n.btree\n");
        let final_leaves = after.matches("- leaf (size ").count();
        assert_eq!(accepted.len(), final_leaves * 13, "{name}");
        assert!(after.contains("Data pages: 100\n"));
    }
}

const PAGE: usize = 4096;

fn put_word(page: &mut [u8], offset: usize, value: u32) {
    page[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn get_word(page: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(page[offset..offset + 4].try_into().unwrap())
}

// Page builders mirroring the on-disk layout, for hand-crafted legacy files
// (no header page, no checksums) that drive the loader directly.
fn leaf_page(parent: u32, rows: &[(u32, &str, &str)], next: u32) -> [u8; PAGE] {
    let mut page = [0; PAGE];
    page[0] = 1;
    put_word(&mut page, 2, parent);
    put_word(&mut page, 6, rows.len() as u32);
    put_word(&mut page, 10, next);
    for (index, &(id, name, email)) in rows.iter().enumerate() {
        let start = 14 + index * 297;
        put_word(&mut page, start, id);
        put_word(&mut page, start + 4, id);
        page[start + 8..start + 8 + name.len()].copy_from_slice(name.as_bytes());
        page[start + 41..start + 41 + email.len()].copy_from_slice(email.as_bytes());
    }
    page
}

fn branch_page(root: bool, parent: u32, keys: &[u32], children: &[u32]) -> [u8; PAGE] {
    assert_eq!(children.len(), keys.len() + 1);
    let mut page = [0; PAGE];
    page[1] = root.into();
    put_word(&mut page, 2, parent);
    put_word(&mut page, 6, keys.len() as u32);
    put_word(&mut page, 10, children[keys.len()]);
    for (index, (&key, &child)) in keys.iter().zip(children).enumerate() {
        put_word(&mut page, 14 + 8 * index, child);
        put_word(&mut page, 18 + 8 * index, key);
    }
    page
}

fn assert_rejected(path: &Path, bytes: &[u8], needle: &str) {
    std::fs::write(path, bytes).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_rusqlite"))
        .arg(path)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "crafted file loaded: {stderr}");
    assert!(stderr.contains(needle), "stderr: {stderr}");
    assert!(!stderr.contains("panicked"), "stderr: {stderr}");
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn unary_branch_from_monotonic_cascade_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ascending");
    // 949 ascending rows pack the file to its 100-page budget: 73 leaves and
    // 27 internal pages, two of them unary branches left by rightmost splits.
    let inserts: String = (0..949).map(|i| format!("insert {i} u e\n")).collect();
    assert_eq!(session(&path, &inserts).matches("Executed.").count(), 949);
    let tree = session(&path, ".btree\n");
    assert_eq!(tree.matches("- internal (size 0)").count(), 2, "{tree}");
    // The write path never persists a unary root: a fresh root is only
    // created with two children, so the first tree line has at least one key.
    let root_line = tree.lines().nth(1).unwrap();
    assert!(root_line.starts_with("- internal (size "), "{tree}");
    assert!(!root_line.ends_with("(size 0)"), "{tree}");
    let data = std::fs::read(&path).unwrap();
    assert!(get_word(&data[PAGE..2 * PAGE], 6) > 0);
    let rows: String = (0..949).map(|i| format!("({i}, u, e)\n")).collect();
    assert_eq!(
        session(&path, "select\n"),
        format!("db > {rows}Executed.\ndb > ")
    );
}

#[test]
fn zero_key_branch_with_stray_child_pointers_is_rejected() {
    // A branch stores its child count implicitly: n keys mean n slot children
    // plus the rightmost pointer. With zero keys the slot area is dead bytes,
    // so the two stray pointers below are never followed; the pages they
    // reference must instead fail the reachability check at load.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crafted");
    let mut unary = branch_page(false, 0, &[], &[5]);
    put_word(&mut unary, 14, 6);
    put_word(&mut unary, 22, 7);
    let pages = [
        branch_page(true, 0, &[5], &[1, 2]),
        branch_page(false, 0, &[1], &[3, 4]),
        unary,
        leaf_page(1, &[(1, "a", "b")], 4),
        leaf_page(1, &[(5, "c", "d")], 5),
        leaf_page(2, &[(9, "e", "f")], 0),
        leaf_page(2, &[(11, "g", "h")], 0),
        leaf_page(2, &[(13, "i", "j")], 0),
    ];
    assert_rejected(&path, pages.as_flattened(), "unreachable page");
}

#[test]
fn one_key_branch_with_a_hidden_third_child_is_rejected() {
    // One key encodes exactly two children. A file that also stores a pointer
    // in the next slot is claiming a third child its key count disowns.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crafted");
    let mut root = branch_page(true, 0, &[1], &[1, 2]);
    put_word(&mut root, 22, 3);
    let pages = [
        root,
        leaf_page(0, &[(1, "a", "b")], 2),
        leaf_page(0, &[(5, "c", "d")], 0),
        leaf_page(0, &[(9, "e", "f")], 0),
    ];
    assert_rejected(&path, pages.as_flattened(), "unreachable page");

    // A child reference outside the page budget fails just as cleanly.
    let pages = [
        branch_page(true, 0, &[1], &[99, 1]),
        leaf_page(0, &[(1, "a", "b")], 0),
    ];
    assert_rejected(&path, pages.as_flattened(), "invalid child reference");
}

#[test]
fn unary_root_is_rejected() {
    // A root branch with zero keys is only a transient in memory; on disk the
    // decoder refuses it outright.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crafted");
    let pages = [
        branch_page(true, 0, &[], &[1]),
        leaf_page(0, &[(1, "a", "b")], 0),
    ];
    assert_rejected(&path, pages.as_flattened(), "invalid branch size");
}

#[test]
fn bit_flips_near_a_unary_branch_never_panic() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ascending");
    let inserts: String = (0..949).map(|i| format!("insert {i} u e\n")).collect();
    session(&path, &inserts);
    let good = std::fs::read(&path).unwrap();
    let id = (1..good.len() / PAGE)
        .find(|&id| {
            let page = &good[id * PAGE..(id + 1) * PAGE];
            page[0] == 0 && page[1] == 0 && get_word(page, 6) == 0
        })
        .expect("the packed tree persists a unary branch");
    let flipped = dir.path().join("flipped");
    let (mut loaded, mut rejected) = (0, 0);
    for offset in 0..128 {
        for reseal in [false, true] {
            let mut data = good.clone();
            data[id * PAGE + offset] ^= 1;
            if reseal {
                // Re-sealing the flipped page with a valid checksum lets the
                // mutation past Pager::open so the decoder itself is probed.
                let page = &mut data[id * PAGE..(id + 1) * PAGE];
                let crc = crc32c::crc32c_append(
                    crc32c::crc32c(&(id as u32).to_le_bytes()),
                    &page[..PAGE - 4],
                );
                page[PAGE - 4..].copy_from_slice(&crc.to_le_bytes());
            }
            std::fs::write(&flipped, &data).unwrap();
            let output = Command::new(env!("CARGO_BIN_EXE_rusqlite"))
                .arg(&flipped)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.code().is_some() && !stderr.contains("panicked"),
                "crash at offset {offset} reseal={reseal}: {stderr}"
            );
            if output.status.success() {
                loaded += 1;
            } else {
                rejected += 1;
            }
            assert_eq!(std::fs::read(&flipped).unwrap(), data);
        }
    }
    // Resealed flips that landed in live fields must have been rejected;
    // ones in dead slot bytes may legitimately still load.
    assert!(rejected >= 128, "checksum-only rejections: {rejected}");
    println!("page {id}: {loaded} loaded, {rejected} rejected, 0 panics");
}
