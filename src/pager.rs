use crate::page::{PAGE_LIMIT, PAGE_SIZE, invalid};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub struct Pager {
    path: PathBuf,
    _lock: File,
}

fn companion(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

impl Pager {
    pub fn open(path: &Path) -> io::Result<(Self, Vec<u8>)> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(companion(path, ".lock"))?;
        lock.try_lock().map_err(io::Error::from)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let mut bytes = Vec::new();
        let limit = PAGE_LIMIT * PAGE_SIZE;
        file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > limit || !bytes.len().is_multiple_of(PAGE_SIZE) {
            return Err(invalid("invalid database file size"));
        }
        Ok((
            Self {
                path: path.into(),
                _lock: lock,
            },
            bytes,
        ))
    }

    pub fn save(&self, pages: impl Iterator<Item = [u8; PAGE_SIZE]>) -> io::Result<()> {
        // Publish the entire bounded page cache together after a clean exit.
        let temp = tempfile::NamedTempFile::new_in(
            self.path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
        let mut file = temp.as_file();
        for page in pages {
            file.write_all(&page)?;
        }
        file.sync_all()?;
        temp.persist(&self.path)?;
        Ok(())
    }
}
