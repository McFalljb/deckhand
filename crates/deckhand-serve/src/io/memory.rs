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
    pub fn put_back(&self, index: Index) {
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
