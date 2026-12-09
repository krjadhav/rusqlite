use crate::format::{self, Header};
use crate::page::{PAGE_SIZE, invalid};
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Write},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
};

pub struct Pager {
    path: PathBuf,
    _lock: File,
    file: File,
    data_pages: u32,
    pub header: Header,
    pub legacy: bool,
    // Pages are verified and cached on first touch. An LRU eviction policy
    // is a follow-up; at the current write cap the whole file fits comfortably.
    cache: RefCell<HashMap<u32, Box<[u8]>>>,
}

fn companion(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

impl Pager {
    pub fn open(path: &Path) -> io::Result<Self> {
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
        let len = file.metadata()?.len();
        if !len.is_multiple_of(PAGE_SIZE as u64) {
            return Err(invalid("invalid database file size"));
        }
        let total_pages = (len / PAGE_SIZE as u64) as u32;
        let mut first = [0; PAGE_SIZE];
        let (legacy, header, data_pages) = if total_pages == 0 {
            (false, Header::default(), 0)
        } else {
            file.read_exact_at(&mut first, 0)?;
            if first.starts_with(format::MAGIC) {
                let header = Header::decode(&first, total_pages)?;
                (false, header, total_pages - 1)
            } else {
                (true, Header::default(), total_pages)
            }
        };
        Ok(Self {
            path: path.into(),
            _lock: lock,
            file,
            data_pages,
            header,
            legacy,
            cache: RefCell::new(HashMap::new()),
        })
    }

    pub fn data_pages(&self) -> u32 {
        self.data_pages
    }

    // Data pages are zero-based; the v3 header page shifts the physical
    // offset and seeds the checksum. Legacy pages carry no checksum.
    pub fn page(&self, n: u32) -> io::Result<std::cell::Ref<'_, [u8]>> {
        if n >= self.data_pages {
            return Err(invalid("page out of range"));
        }
        if !self.cache.borrow().contains_key(&n) {
            let physical = if self.legacy { n } else { n + 1 };
            let mut page = vec![0; PAGE_SIZE].into_boxed_slice();
            self.file
                .read_exact_at(&mut page, physical as u64 * PAGE_SIZE as u64)?;
            if !self.legacy {
                format::verify(physical, &page)?;
            }
            self.cache.borrow_mut().insert(n, page);
        }
        Ok(std::cell::Ref::map(self.cache.borrow(), |pages| {
            pages[&n].as_ref()
        }))
    }

    pub fn save(
        &mut self,
        pages: impl ExactSizeIterator<Item = [u8; PAGE_SIZE]>,
    ) -> io::Result<()> {
        // Publish the entire bounded page cache together after a clean exit.
        let temp = tempfile::NamedTempFile::new_in(
            self.path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new(".")),
        )?;
        let data_pages = pages.len() as u32;
        let mut file = temp.as_file();
        let mut header = self.header;
        header.changes = header.changes.wrapping_add(1);
        file.write_all(&header.encode(data_pages + 1))?;
        for (id, mut page) in pages.enumerate() {
            format::seal(id as u32 + 1, &mut page);
            file.write_all(&page)?;
        }
        file.sync_all()?;
        temp.persist(&self.path)?;
        self.data_pages = data_pages;
        self.cache.get_mut().clear();
        self.file = OpenOptions::new().read(true).write(true).open(&self.path)?;
        Ok(())
    }
}
