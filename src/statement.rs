use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: u32,
    pub username: String,
    pub email: String,
}

impl fmt::Display for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}, {}, {})", self.id, self.username, self.email)
    }
}

pub enum Statement {
    Insert(Row),
    Select,
}

pub fn prepare(line: &str) -> Result<Statement, String> {
    let fields: Vec<_> = line.split_whitespace().collect();
    match fields.as_slice() {
        ["select"] => Ok(Statement::Select),
        ["insert", id, username, email] => {
            if id.starts_with('-') {
                return Err("ID must be positive.".into());
            }
            let id = id.parse().map_err(|_| "Invalid ID.")?;
            if username.len() > 32 || email.len() > 255 {
                return Err("String is too long.".into());
            }
            if username.contains('\0') || email.contains('\0') {
                return Err("Text contains a null byte.".into());
            }
            Ok(Statement::Insert(Row {
                id,
                username: username.to_string(),
                email: email.to_string(),
            }))
        }
        ["insert" | "select", ..] => Err("Syntax error. Could not parse statement.".into()),
        _ => Err(format!("Unrecognized keyword at start of '{line}'.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_ids_and_byte_lengths() {
        assert!(prepare(&format!("insert 0 {} {}", "é".repeat(16), "a".repeat(255))).is_ok());
        for cmd in [
            "insert -1 a b",
            "insert 4294967296 a b",
            "insert 1 a",
            "select extra",
        ] {
            assert!(prepare(cmd).is_err());
        }
        assert!(prepare(&format!("insert 1 {} b", "é".repeat(17))).is_err());
    }
}
