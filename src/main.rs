mod page;
mod pager;
mod table;
use table::Table;
mod statement;
use statement::{Statement, prepare};
use std::io::{self, BufRead, Write};

fn run(input: impl BufRead, mut output: impl Write, table: &mut Table) -> io::Result<()> {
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
                table.print_tree(&mut output)?;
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
                        if let Err(message) = table.insert(row) {
                            writeln!(output, "{message}")?;
                            continue;
                        }
                    }
                    Ok(Statement::Select) => {
                        for row in table.scan() {
                            writeln!(output, "{row}")?;
                        }
                    }
                    Err(message) => {
                        writeln!(output, "{message}")?;
                        continue;
                    }
                }
                writeln!(output, "Executed.")?;
            }
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args
        .next()
        .filter(|_| args.next().is_none())
        .ok_or_else(|| io::Error::other("Usage: rusqlite <database>"))?;
    let (pager, bytes) = pager::Pager::open(path.as_ref())?;
    let mut table = Table::load(&bytes)?;
    run(io::stdin().lock(), io::stdout().lock(), &mut table)?;
    pager.save(table.pages())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_after_unknown_command() {
        let mut out = Vec::new();
        run(
            &b".unknown\n.exit\nignored\n"[..],
            &mut out,
            &mut Table::default(),
        )
        .unwrap();
        assert_eq!(out, b"db > Unrecognized command '.unknown'.\ndb > ");
    }
}
