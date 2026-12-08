mod statement;
use statement::{Statement, prepare};
use std::io::{self, BufRead, Write};

fn run(input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut rows = Vec::new();
    let mut lines = input.lines();
    loop {
        write!(output, "db > ")?;
        output.flush()?;
        let Some(line) = lines.next().transpose()? else {
            break;
        };
        match line.trim() {
            ".exit" => break,
            cmd if cmd.starts_with('.') => writeln!(output, "Unrecognized command '{cmd}'.")?,
            sql => {
                match prepare(sql) {
                    Ok(Statement::Insert(row)) => rows.push(row),
                    Ok(Statement::Select) => {
                        for row in &rows {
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
    run(io::stdin().lock(), io::stdout().lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovers_after_unknown_command() {
        let mut out = Vec::new();
        run(&b".unknown\n.exit\nignored\n"[..], &mut out).unwrap();
        assert_eq!(out, b"db > Unrecognized command '.unknown'.\ndb > ");
    }
}
