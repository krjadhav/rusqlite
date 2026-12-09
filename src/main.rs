use rusqlite_engine::statement::{Statement, prepare};
use rusqlite_engine::table::{Table, TableReader};
use rusqlite_engine::{page, pager};
use std::io::{self, BufRead, Write};

fn run(
    input: impl BufRead,
    mut output: impl Write,
    pager: &pager::Pager,
    table: &mut Option<Table>,
) -> io::Result<bool> {
    let reader = TableReader::new(pager);
    let mut dirty = false;
    let mut lines = input.lines();
    loop {
        write!(output, "db > ")?;
        output.flush()?;
        let Some(line) = lines.next().transpose()? else {
            break;
        };
        match line.trim() {
            ".exit" => break,
            ".btree" => {
                writeln!(output, "Tree:")?;
                match table {
                    Some(table) => table.print_tree(&mut output)?,
                    None => reader.print_tree(&mut output)?,
                }
            }
            ".dbinfo" => {
                let data_pages = match table {
                    Some(table) => table.page_count() - 1,
                    None => reader.page_count() as usize,
                };
                let disk_format = if pager.legacy { "legacy" } else { "3.0" };
                writeln!(output, "Database format: {disk_format}")?;
                writeln!(output, "Page size: {}", page::PAGE_SIZE)?;
                writeln!(output, "Data pages: {data_pages}")?;
                writeln!(output, "Root page: {}", if pager.legacy { 0 } else { 1 })?;
                writeln!(output, "Free pages: 0")?;
                writeln!(output, "Schema version: 1")?;
                writeln!(output, "User version: {}", pager.header.user_version)?;
                writeln!(output, "Change counter: {}", pager.header.changes)?;
            }
            ".constants" => {
                use page::*;
                writeln!(output, "Constants:")?;
                writeln!(output, "ROW_SIZE: {ROW_SIZE}")?;
                writeln!(output, "COMMON_NODE_HEADER_SIZE: {COMMON_HEADER}")?;
                writeln!(output, "LEAF_NODE_HEADER_SIZE: {LEAF_HEADER}")?;
                writeln!(output, "LEAF_NODE_CELL_SIZE: {CELL_SIZE}")?;
                writeln!(
                    output,
                    "LEAF_NODE_SPACE_FOR_CELLS: {}",
                    PAGE_SIZE - LEAF_HEADER
                )?;
                writeln!(output, "LEAF_NODE_MAX_CELLS: {LEAF_LIMIT}")?;
            }
            cmd if cmd.starts_with('.') => writeln!(output, "Unrecognized command '{cmd}'.")?,
            sql => {
                match prepare(sql) {
                    Ok(Statement::Insert(row)) => {
                        if table.is_none() {
                            *table = Some(Table::load_from(pager)?);
                        }
                        let table = table.as_mut().expect("write buffer just loaded");
                        if let Err(message) = table.insert(row) {
                            writeln!(output, "{message}")?;
                            continue;
                        }
                        dirty = true;
                    }
                    Ok(Statement::Select) => match table {
                        Some(table) => {
                            for row in table.scan() {
                                writeln!(output, "{row}")?;
                            }
                        }
                        None => {
                            for row in reader.scan() {
                                writeln!(output, "{row}")?;
                            }
                        }
                    },
                    Err(message) => {
                        writeln!(output, "{message}")?;
                        continue;
                    }
                }
                writeln!(output, "Executed.")?;
            }
        }
    }
    Ok(dirty)
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .filter(|_| args.next().is_none())
        .ok_or_else(|| io::Error::other("Usage: rusqlite <database>"))?;
    let mut pager = pager::Pager::open(path.as_ref())?;
    // A damaged file must fail before the first prompt, so the CLI validates
    // the whole tree up front; page bytes stay cached for the reads below.
    TableReader::new(&pager).structural_check()?;
    // A fresh file has no pages to read; the default table doubles as the
    // write buffer so the first save publishes the header page.
    let mut table = (pager.data_pages() == 0).then(Table::default);
    let dirty = run(io::stdin().lock(), io::stdout().lock(), &pager, &mut table)?;
    if dirty || pager.data_pages() == 0 {
        let table = table.unwrap_or_default();
        pager.save(table.pages())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_after_unknown_command() {
        let dir = tempfile::tempdir().unwrap();
        let pager = pager::Pager::open(&dir.path().join("db")).unwrap();
        let mut table = Some(Table::default());
        let mut out = Vec::new();
        run(
            &b".unknown\n.exit\nignored\n"[..],
            &mut out,
            &pager,
            &mut table,
        )
        .unwrap();
        assert_eq!(out, b"db > Unrecognized command '.unknown'.\ndb > ");
    }
}
