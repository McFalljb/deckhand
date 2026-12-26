//! The memory's databases, `v2/memory.db` and `v2/memory-index.db`: opened when a job first asks for them, and kept open for the next.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::Duration,
};

use deckhand_files::sqlite::{OpenError, is_full, memory::Index};
use deckhand_os::places::data_v2;
use deckhand_protocol::error::{ErrorCode, Refusal};

/// Nobody else writes to them, so whoever has them for a moment is another program that looks into them.
const WAIT: Duration = Duration::from_secs(5);

pub struct Memory {
    folder: PathBuf,
    /// Not there while a job has it.
    open: Mutex<Option<Index>>,
}
impl Memory {
    pub fn of(data: &Path) -> Self {
        Self { folder: data_v2(data), open: Mutex::default() }
    }
    pub fn take(&self) -> Result<Index, Refusal> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner).take();
        open.map_or_else(|| Index::open(&self.folder, WAIT).map_err(|why| refusal(&why)), Ok)
    }
    /// One that is lost isn't kept: the next job opens it anew.
    pub fn put_back(&self, index: Index) {
        if index.is_lost() {
            return;
        }
        let before = self.open.lock().unwrap_or_else(PoisonError::into_inner).replace(index);
        assert!(before.is_none(), "one job at a time has the memory's databases");
    }
}
fn refusal(why: &OpenError) -> Refusal {
    let code = match why {
        OpenError::Sql(error) if is_full(error) => ErrorCode::DiskFull,
        OpenError::Newer => ErrorCode::CoreOutdated,
        _ => ErrorCode::NotReadable,
    };
    Refusal::new(code, format!("The memory's database can't be opened: {why}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_opened_once_and_the_next_job_has_the_same() {
        let data = tempfile::tempdir().unwrap();
        std::fs::create_dir(data_v2(data.path())).unwrap();
        let memory = Memory::of(data.path());
        assert!(!data_v2(data.path()).join("memory.db").exists(), "nobody has asked for it");
        let index = memory.take().unwrap();
        assert!(["memory.db", "memory-index.db"].iter().all(|name| data_v2(data.path()).join(name).exists()));
        memory.put_back(index);
        // (a file that is there no more: one that was opened anew would make it)
        std::fs::remove_file(data_v2(data.path()).join("memory.db")).unwrap();
        memory.put_back(memory.take().unwrap());
        assert!(!data_v2(data.path()).join("memory.db").exists());
    }

    #[test]
    fn one_that_is_not_ours_is_left_alone() {
        let data = tempfile::tempdir().unwrap();
        std::fs::create_dir(data_v2(data.path())).unwrap();
        let file = data_v2(data.path()).join("memory.db");
        std::fs::write(&file, "somebody else's").unwrap();
        assert_eq!(Memory::of(data.path()).take().err().unwrap().code(), ErrorCode::NotReadable);
        assert_eq!(std::fs::read(&file).unwrap(), b"somebody else's");
    }
}
