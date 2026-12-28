//! W5-A I6: imports v1's notes (`FORGOTTEN.md`, `USER.md`, `recall/*.md`, `ARCHIVE.md`) and
//! timelines (`memory-timelines.db`) into v2's SQLite rows inside a staging store before publication.
//!
//! Hard invariants:
//! - Never reads or touches the user's real home/data folders (`Places` + `safe()`).
//! - Never writes markdown files for notes: everything goes into SQLite rows via `deckhand_core::memory`.
//! - v1's files stay byte-for-byte untouched.
//! - Previous v2 `Forgotten` fingerprints + `FORGOTTEN.md` ALWAYS come in BEFORE any note, history, or timeline.
//! - If `FORGOTTEN.md` exists and cannot be read cleanly, holds `"notes"` and `"timelines"` and imports zero rows.
//! - Never merges, except: (a) a note whose text changed since the previous v2 store comes in beside the older one
//!   under a deterministic id (`changed_note_id`), and (b) `forgotten` is only ever added to (including `carry_forgotten`).
//! - Checks destination privacy against every resolved v1 search root before writing.
//! - Verifies v1 completeness before & after and per-scope content SHA-256 hashes before & after commit.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use deckhand_core::engine::{
    Core, Setup,
    io::{BeganWith, Chance, Clock, Found, Guarded, Holder, Job, Lasts, LinkId, Log, MessageBus, Now, Process, ProcessId, Sent, Slot, Storage, Watch},
};
use deckhand_core::memory::{self, Archived, Author, Block, Brought, Entry, Forgotten, From as ChatFrom, Note, Owner, Source, Span, Timeline, Whose};
use deckhand_core::model::place::Place;
use deckhand_files::acts::Drive;
use deckhand_files::read::{Links, Of, open};
use deckhand_files::transcript::{Harness, Unpacker};
use deckhand_files::write;
use deckhand_holder_wire::Moment;
use deckhand_os::machine;
use deckhand_protocol::{
    caller::Caller,
    error::{Detail, ErrorCode, Refusal},
    frame::Channel,
    id::{ChangeId, ConversationId, NoteId, TimelineId},
    limits::FRAME_BYTES_MAX,
    memory::MemoryRef,
    text::{Line, Sha256, Wall},
};
use sha2::{Digest, Sha256 as Sha256Hasher};

use crate::import_v1::backup::check_private;
use crate::import_v1::chats::{self, Chat};
use crate::import_v1::read::{
    Lost, Not, V1,
    notes::{self as v1_notes, Note as V1Note, Notes as V1Notes},
    timelines::{self as v1_tl, Timeline as V1Timeline},
};
use crate::import_v1::{Places, safe};
use crate::io::store::{DraftHandle, DraftStore, Store};

/// Maximum text length accepted by `deckhand-memory` (`scan::TEXT_CHARS_MAX`).
const NOTE_TEXT_CHARS_MAX: usize = 1_000;
/// Maximum size of a single transcript read while converting v1 `sess_...#N` turn numbers.
const TRANSCRIPT_READ_MAX: usize = 64 * 1024 * 1024;
/// Maximum number of source chats retained on one note (matches `memory::note::CHATS_MAX`).
const NOTE_CHATS_MAX: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnreadableFile {
    All,
    Lines(Vec<usize>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedNote {
    pub v1_id: String,
    pub original_id: NoteId,
    pub beside_id: NoteId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedNote {
    pub file: String,
    pub line: usize,
    pub v1_id: String,
    pub code: ErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineReport {
    pub timeline_id: TimelineId,
    pub entries: usize,
    pub summaries: usize,
    pub waiting: usize,
    pub whole: bool,
    pub hash_before: String,
    pub hash_after: String,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DamagedTimeline {
    pub scope: String,
    pub missing: Vec<String>,
    pub preserved_in_history: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotesImportReport {
    pub forgotten_from_v2: usize,
    pub forgotten_from_v1: usize,
    pub notes_imported: usize,
    pub notes_beside: Vec<ChangedNote>,
    pub notes_skipped_forgotten: usize,
    pub notes_unpinned_for_budget: Vec<String>,
    pub notes_refused: Vec<RefusedNote>,
    pub history_imported: usize,
    pub dropped_turn_refs: usize,
    pub unresolved_refs: Vec<(String, String)>,
    pub note_hashes: BTreeMap<NoteId, String>,
    pub history_hashes: BTreeMap<NoteId, String>,
    pub timelines: BTreeMap<String, TimelineReport>,
    pub damaged_timelines: Vec<DamagedTimeline>,
    pub held: BTreeMap<String, String>,
    pub names: Vec<String>,
    pub notes_unreadable: BTreeMap<String, UnreadableFile>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CarryForgottenReport {
    pub added: usize,
    pub held: Option<String>,
}

/// Imports v1's notes, history, forgotten fingerprints, and timelines into `<stage>/core.db`.
/// If `previous_v2` is given (an earlier v2 data dir containing `core.db`), its forgotten prints,
/// active notes, and history are read from a private copy in `places.scratch` (never mutating `previous_v2`)
/// so that forgotten prints are always carried forward first and changed v1 notes come in beside older copies.
pub fn import_into_stage(places: &Places, v1: &V1, stage: &Path, previous_v2: Option<&Path>) -> io::Result<NotesImportReport> {
    safe(stage);
    if let Some(prev) = previous_v2 {
        safe(prev);
    }
    // Decided #10: verify stage, v2, backups, and every v2.kept-* lie outside every resolved v1 search root.
    check_private(places, v1, &[stage])?;
    fs::create_dir_all(stage)?;

    let mut report = NotesImportReport::default();

    // Read previous v2 store from a private scratch copy so `previous_v2` is never touched.
    let mut prev = match previous_v2 {
        Some(dir) if present(&dir.join("core.db"))? => {
            check_private(places, v1, &[&places.scratch])?;
            read_previous_v2(places, dir)?
        }
        _ => PreviousV2::default(),
    };

    // Determine whether FORGOTTEN.md is readable and intact BEFORE importing any note, history, or timeline.
    let (notes_allowed, timelines_allowed, v1_forgotten) = check_forgotten_gate(v1, &mut report);

    let need_chats = notes_allowed && v1.notes.as_ref().is_ok_and(|found| all_notes(&found.it).any(has_refs));
    let chat_index = if need_chats { ChatIndex::discover(places, v1) } else { ChatIndex::default() };
    let stage_db = stage.join("core.db");
    let mut core = open_offline(places, stage_db.clone())?;

    // Run the full import in one durable unit so commit is all-or-nothing.
    let unit = core
        .try_unit(|cx| {
            cx.lasts();

            // 1. Plan §3.16 B: ALWAYS carry over previous v2 forgotten prints FIRST, then v1 FORGOTTEN.md.
            for row in &prev.forgotten {
                memory::brings_forgotten_row(cx, row.clone());
            }
            report.forgotten_from_v2 = prev.forgotten.len();

            // An unreadable list could name anything, including a note saved on an earlier visit.
            if !timelines_allowed {
                return Ok(());
            }
            if notes_allowed {
                let texts = prev.notes.iter().map(|(_, n)| &n.text).chain(prev.history.iter().map(|(_, n)| &n.text));
                let translated = forgotten_with_refs(&v1_forgotten, texts);
                bring_forgotten(cx, &v1_forgotten, translated);
                report.forgotten_from_v1 = v1_forgotten.len();
            }

            // 2. Restore previous v2 active notes & history (filtered by the combined forgotten table).
            if !prev.notes.is_empty() {
                if let Ok(found) = &v1.notes {
                    prev.retire_superseded(&found.it);
                }
                let outcomes = memory::brings_notes(cx, prev.notes)?;
                for outcome in outcomes {
                    if let Err(why) = outcome
                        && why.code() == ErrorCode::Forgotten
                    {
                        report.notes_skipped_forgotten += 1;
                    }
                }
            }
            if !prev.history.is_empty() {
                let _ = memory::brings_history(cx, prev.history)?;
            }

            // 3. Bring v1 USER.md (pinned), recall/*.md, and ARCHIVE.md + superseded notes.
            if notes_allowed && let Ok(found_notes) = &v1.notes {
                import_v1_notes(cx, &chat_index, v1, &found_notes.it, &mut report)?;
            }

            // 4. Bring v1 memory-timelines.db scopes.
            import_v1_timelines(cx, v1, &mut report)?;

            Ok(())
        })
        .map_err(|_| io::Error::other("offline core broke during notes import"))?;
    unit.map_err(|why| io::Error::other(format!("notes import unit refused: {why}")))?;

    // Verify every engine + memory invariant before closing.
    core.check();

    // Capture expected on-disk sets from the committed model, then drop `core` and verify from disk!
    let expected_notes: BTreeMap<NoteId, Note> = {
        let sees = memory::unasked(core.model(), &Caller::UserHere {});
        memory::notes(core.model(), &sees).map_err(|why| io::Error::other(format!("reading committed notes failed: {why}")))?.map(|(id, note)| (id.clone(), note.clone())).collect()
    };
    let expected_history: BTreeMap<NoteId, Archived> = {
        let sees = memory::unasked(core.model(), &Caller::UserHere {});
        memory::history(core.model(), &sees).map_err(|why| io::Error::other(format!("reading committed history failed: {why}")))?.map(|(id, item)| (id.clone(), item.clone())).collect()
    };
    drop(core);

    // Reopen committed SQLite store on disk and verify counts, content hashes, and timeline completeness AFTER.
    verify_committed_store(&stage_db, &expected_notes, &expected_history, &mut report)?;

    Ok(report)
}

fn forgotten_entries_for_carry(v1: &V1) -> Result<&[v1_notes::Forgotten], String> {
    match &v1.notes {
        Err(Not::Missing) => Ok(&[]),
        Err(Not::Readable(_) | Not::Unchanged) => Err("FORGOTTEN.md".into()),
        Ok(found) => match &found.it.forgotten {
            Err(Not::Missing) => Ok(&[]),
            Err(Not::Readable(_) | Not::Unchanged) => Err(found.it.folder.join("FORGOTTEN.md").to_string_lossy().into_owned()),
            Ok(f) if !f.lost.is_empty() => Err(found.it.folder.join("FORGOTTEN.md").to_string_lossy().into_owned()),
            Ok(f) => Ok(&f.it),
        },
    }
}

/// Decided #8: carries v1's `FORGOTTEN.md` fingerprints into an already-open `Core` without reopening by pathname.
pub(in crate::import_v1) fn carry_forgotten_in_core(v1: &V1, core: &mut Core) -> io::Result<CarryForgottenReport> {
    let mut out = CarryForgottenReport::default();
    let entries = match forgotten_entries_for_carry(v1) {
        Ok(entries) => entries,
        Err(held) => {
            out.held = Some(held);
            return Ok(out);
        }
    };
    if entries.is_empty() {
        return Ok(out);
    }

    let before = memory::forgotten(core.model()).map_err(|why| io::Error::other(why.to_string()))?.count();
    let unit = core
        .try_unit(|cx| {
            cx.lasts();
            let sees = memory::unasked(cx.model, &Caller::UserHere {});
            let notes = memory::notes(cx.model, &sees)?.map(|(_, n)| &n.text);
            let history = memory::history(cx.model, &sees)?.map(|(_, n)| &n.text);
            let translated = forgotten_with_refs(entries, notes.chain(history));
            bring_forgotten(cx, entries, translated);
            Ok(())
        })
        .map_err(|_| io::Error::other("offline core broke while carrying forgotten prints"))?;
    unit.map_err(|why| io::Error::other(format!("carry_forgotten unit refused: {why}")))?;
    core.check();
    let after = memory::forgotten(core.model()).map_err(|why| io::Error::other(why.to_string()))?.count();
    out.added = after.saturating_sub(before);
    Ok(out)
}

/// Decided #8: even when the user keeps v2's side on re-entry, *forgotten* is ONLY EVER added to.
/// Reads v1's `FORGOTTEN.md` and adds every entry to `v2_store` (an already-existing `core.db` path).
pub fn carry_forgotten(places: &Places, v1: &V1, v2_store: &Path) -> io::Result<CarryForgottenReport> {
    safe(v2_store);
    let entries = match forgotten_entries_for_carry(v1) {
        Ok(entries) => entries,
        Err(held) => return Ok(CarryForgottenReport { added: 0, held: Some(held) }),
    };
    if entries.is_empty() {
        return Ok(CarryForgottenReport::default());
    }

    check_private(places, v1, &[v2_store, v2_store.parent().ok_or_else(|| io::Error::other("no store folder"))?])?;
    let mut core = open_offline_existing(places, v2_store.to_path_buf(), None)?;
    carry_forgotten_in_core(v1, &mut core)
}

/// Reads only the forgotten fingerprints from an earlier v2 store via a private read-only scratch copy,
/// never mutating `prev_dir`. Fails closed if `prev_dir/core.db` is missing or not a regular file so
/// prior forgotten fingerprints can never be silently dropped.
pub(in crate::import_v1) fn read_previous_forgotten(places: &Places, prev_dir: &Path) -> io::Result<Vec<Forgotten>> {
    safe(prev_dir);
    let db = prev_dir.join("core.db");
    safe(&db);
    let meta = match db.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(io::Error::other(format!("previous v2 store is missing core.db at {}; refusing to drop prior forgotten prints", prev_dir.display())));
        }
        Err(e) => return Err(e),
    };
    if meta.is_symlink() || !meta.is_file() {
        return Err(io::Error::other(format!("previous v2 store core.db is not a regular file at {}", prev_dir.display())));
    }
    Ok(read_previous_v2(places, prev_dir)?.forgotten)
}

/// Checks `FORGOTTEN.md` fail-closed and brings every v1 forgotten entry into `cx`.
/// Returns an error naming `FORGOTTEN.md` if it exists and cannot be read cleanly.
pub(in crate::import_v1) fn bring_v1_forgotten(cx: &mut deckhand_core::engine::Cx<'_>, v1: &V1) -> io::Result<usize> {
    let entries = match &v1.notes {
        Err(Not::Missing) => return Ok(0),
        Err(Not::Readable(_) | Not::Unchanged) => return Err(io::Error::other("FORGOTTEN.md cannot be read; holding switch until repaired")),
        Ok(found) => match &found.it.forgotten {
            Err(Not::Missing) => return Ok(0),
            Err(Not::Readable(_) | Not::Unchanged) => return Err(io::Error::other(format!("{} cannot be read; holding switch until repaired", found.it.folder.join("FORGOTTEN.md").display()))),
            Ok(f) if !f.lost.is_empty() => return Err(io::Error::other(format!("{} has unreadable lines; holding switch until repaired", found.it.folder.join("FORGOTTEN.md").display()))),
            Ok(f) => &f.it,
        },
    };
    if entries.is_empty() {
        return Ok(0);
    }
    let sees = memory::unasked(cx.model, &Caller::UserHere {});
    let notes = memory::notes(cx.model, &sees).map_err(|w| io::Error::other(w.to_string()))?.map(|(_, n)| &n.text);
    let history = memory::history(cx.model, &sees).map_err(|w| io::Error::other(w.to_string()))?.map(|(_, n)| &n.text);
    let translated = forgotten_with_refs(entries, notes.chain(history));
    bring_forgotten(cx, entries, translated);
    Ok(entries.len())
}

// An earlier import may already have appended an unresolved reference. Its short original text
// still counts as an exact match, not a substring of the decorated text.
fn forgotten_with_refs<'a>(entries: &[v1_notes::Forgotten], texts: impl Iterator<Item = &'a String>) -> BTreeSet<String> {
    let forgotten: BTreeSet<_> = entries.iter().map(|e| &e.text).filter(|s| s.len() >= 3).collect();
    texts.filter(|text| text.strip_suffix(')').and_then(|s| s.rsplit_once(" (ref: sess_")).is_some_and(|(body, _)| forgotten.contains(&v1_notes::folded(body)))).cloned().collect()
}

fn bring_forgotten(cx: &mut deckhand_core::engine::Cx<'_>, entries: &[v1_notes::Forgotten], translated: BTreeSet<String>) {
    for entry in entries {
        memory::brings_forgotten(cx, &entry.text, entry.id.as_deref().and_then(v1_note_id));
    }
    for text in translated {
        memory::brings_forgotten(cx, &text, None);
    }
}

// ---- previous v2 inspection (read-only via scratch copy)

#[derive(Default)]
struct PreviousV2 {
    forgotten: Vec<Forgotten>,
    notes: Vec<(NoteId, Note)>,
    history: Vec<(NoteId, Archived)>,
}

impl PreviousV2 {
    fn retire_superseded(&mut self, notes: &V1Notes) {
        let mut retired = BTreeMap::new();
        for note in all_notes(notes).filter(|n| is_superseded(&n.end)) {
            if let Some(id) = v1_note_id(&note.id) {
                retired.insert(memory::changed_note_id(&id, &note.text), note);
                retired.insert(id, note);
            }
        }
        self.notes.retain(|(id, old)| {
            let Some(note) = retired.get(id) else { return true };
            // A different edit made in the other store must not be discarded with the old pin.
            if old.text != note.text {
                let archived =
                    Archived { owner: old.owner.clone(), text: old.text.clone(), at: old.at, by: old.by.clone(), error: old.error.clone(), chats: old.chats.clone(), why: Some(note.end.clone()) };
                self.history.push((memory::changed_note_id(id, &old.text), archived));
            }
            false
        });
    }
}

fn present(path: &Path) -> io::Result<bool> {
    safe(path);
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn read_previous_v2(places: &Places, prev_dir: &Path) -> io::Result<PreviousV2> {
    let mut nonce_bytes = [0u8; 8];
    machine::random(&mut nonce_bytes);
    let nonce: String = nonce_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let dir_name = format!("prev-v2.removing-{nonce}");
    let copy_dir = places.scratch.join(&dir_name);
    fs::create_dir_all(&copy_dir)?;
    let cleanup = ScrubDir { places: places.clone(), dir_name, nonce, copy_dir: copy_dir.clone() };
    for suffix in ["core.db", "core.db-wal", "core.db-shm", "core.db-journal"] {
        let src = prev_dir.join(suffix);
        if suffix == "core.db" || present(&src)? {
            let bytes = open(&src, Links::Refuse, Of::Deckhand).and_then(|mut f| f.read_unchanged(1 << 30)).map_err(|e| io::Error::other(format!("cannot read {}: {e}", src.display())))?;
            write::own(&copy_dir.join(suffix), &bytes).map_err(|e| io::Error::other(format!("cannot copy {}: {e}", src.display())))?;
        }
    }
    let core = open_offline(places, copy_dir.join("core.db"))?;
    let sees = memory::unasked(core.model(), &Caller::UserHere {});
    let forgotten: Vec<_> = memory::forgotten(core.model()).map_err(|why| io::Error::other(format!("cannot read previous v2 forgotten rows: {why}")))?.cloned().collect();
    let notes: Vec<_> = memory::notes(core.model(), &sees).map_err(|why| io::Error::other(format!("cannot read previous v2 notes: {why}")))?.map(|(id, n)| (id.clone(), n.clone())).collect();
    let history: Vec<_> = memory::history(core.model(), &sees).map_err(|why| io::Error::other(format!("cannot read previous v2 history: {why}")))?.map(|(id, h)| (id.clone(), h.clone())).collect();
    drop(core);
    drop(cleanup);
    Ok(PreviousV2 { forgotten, notes, history })
}

struct ScrubDir {
    places: Places,
    dir_name: String,
    nonce: String,
    copy_dir: PathBuf,
}
impl Drop for ScrubDir {
    fn drop(&mut self) {
        let mut drive = self.places.drive();
        if let Ok(folder) = drive.open(&self.copy_dir) {
            for suffix in ["core.db", "core.db-wal", "core.db-shm", "core.db-journal"] {
                let doomed = format!("{suffix}.removing-{}", self.nonce);
                if drive.rename((&folder, std::ffi::OsStr::new(suffix)), (&folder, std::ffi::OsStr::new(&doomed))).is_ok() {
                    let _ = drive.unlink(&folder, std::ffi::OsStr::new(&doomed));
                }
            }
        }
        if let Ok(parent) = drive.open(&self.places.scratch) {
            let _ = drive.remove_folder(&parent, std::ffi::OsStr::new(&self.dir_name));
        }
    }
}

// ---- FORGOTTEN.md gate

fn check_forgotten_gate(v1: &V1, report: &mut NotesImportReport) -> (bool, bool, Vec<crate::import_v1::read::notes::Forgotten>) {
    match &v1.notes {
        Err(Not::Missing) => (false, true, vec![]),
        Err(Not::Readable(_) | Not::Unchanged) => {
            let name = "FORGOTTEN.md".to_string();
            report.held.insert("notes".into(), name.clone());
            report.held.insert("timelines".into(), name.clone());
            push_unique(&mut report.names, name);
            (false, false, vec![])
        }
        Ok(found) => {
            let forgotten_path = found.it.folder.join("FORGOTTEN.md").to_string_lossy().into_owned();
            match &found.it.forgotten {
                Err(Not::Missing) => (true, true, vec![]),
                Err(Not::Readable(_) | Not::Unchanged) => {
                    report.held.insert("notes".into(), forgotten_path.clone());
                    report.held.insert("timelines".into(), forgotten_path.clone());
                    push_unique(&mut report.names, forgotten_path);
                    (false, false, vec![])
                }
                Ok(f) if !f.lost.is_empty() => {
                    report.held.insert("notes".into(), forgotten_path.clone());
                    report.held.insert("timelines".into(), forgotten_path.clone());
                    push_unique(&mut report.names, forgotten_path);
                    (false, false, vec![])
                }
                Ok(f) => (true, true, f.it.clone()),
            }
        }
    }
}

// ---- v1 notes -> SQLite rows

struct PreparedNote {
    file: String,
    line: usize,
    v1_id: String,
    id: NoteId,
    note: Note,
}

fn import_v1_notes(cx: &mut deckhand_core::engine::Cx<'_>, chat_index: &ChatIndex, v1: &V1, notes: &V1Notes, report: &mut NotesImportReport) -> Result<(), Refusal> {
    let projects = project_tags(v1);
    let mut prints = Forgotten::index(cx.model)?;

    let mut superseded: Vec<(NoteId, Archived)> = vec![];
    let mut batch = vec![];
    // Check the original text before reference conversion; memory also checks the translated text.
    let mut blocked = |file: &str, note: &V1Note, report: &mut NotesImportReport| {
        if !has_refs(note) {
            return false;
        }
        let owner = if file == "ARCHIVE.md" || is_superseded(&note.end) { Owner::Everyone } else { resolve_owner(file, note, &projects) };
        let skip = prints.matches_text(&owner, &note.text);
        report.notes_skipped_forgotten += usize::from(skip);
        skip
    };

    // 1. USER.md (pinned = true).
    match &notes.user {
        Err(Not::Missing) => {}
        Err(Not::Readable(_) | Not::Unchanged) => {
            report.notes_unreadable.insert("USER.md".into(), UnreadableFile::All);
            push_unique(&mut report.names, notes.folder.join("USER.md").to_string_lossy().into_owned());
        }
        Ok(found) => {
            record_lost_lines(&notes.folder, "USER.md", &found.lost, report);
            for v1_note in &found.it {
                if blocked("USER.md", v1_note, report) {
                    continue;
                }
                if is_superseded(&v1_note.end) {
                    if let Some(arch) = prepare_archived_note(v1_note, &projects, chat_index, report) {
                        superseded.push(arch);
                    }
                } else if let Some(prep) = prepare_active_note("USER.md", v1_note, true, &projects, chat_index, report) {
                    batch.push(prep);
                }
            }
        }
    }

    // 2. recall/*.md (pinned = false).
    match &notes.recall {
        Err(Not::Missing) => {}
        Err(Not::Readable(_) | Not::Unchanged) => {
            report.notes_unreadable.insert("recall".into(), UnreadableFile::All);
            push_unique(&mut report.names, notes.folder.join("recall").to_string_lossy().into_owned());
        }
        Ok(found) => {
            for entry in &found.it {
                let rel = format!("recall/{}", entry.name);
                match &entry.holds {
                    Err(Not::Missing) => {}
                    Err(Not::Readable(_) | Not::Unchanged) => {
                        report.notes_unreadable.insert(rel.clone(), UnreadableFile::All);
                        push_unique(&mut report.names, notes.folder.join(&rel).to_string_lossy().into_owned());
                    }
                    Ok(file_found) => {
                        record_lost_lines(&notes.folder, &rel, &file_found.lost, report);
                        for v1_note in &file_found.it {
                            if blocked(&rel, v1_note, report) {
                                continue;
                            }
                            if is_superseded(&v1_note.end) {
                                if let Some(arch) = prepare_archived_note(v1_note, &projects, chat_index, report) {
                                    superseded.push(arch);
                                }
                            } else if let Some(prep) = prepare_active_note(&rel, v1_note, false, &projects, chat_index, report) {
                                batch.push(prep);
                            }
                        }
                    }
                }
            }
        }
    }

    bring_active_batch(cx, batch, true, report)?;

    // 3. ARCHIVE.md + superseded notes -> notes_history (visible ONLY to user here & Atlas).
    let mut history_batch = superseded;
    let mut seen_history_ids: BTreeMap<NoteId, String> = BTreeMap::new();
    for (id, item) in &history_batch {
        seen_history_ids.insert(id.clone(), item.text.clone());
    }
    match &notes.archive {
        Err(Not::Missing) => {}
        Err(Not::Readable(_) | Not::Unchanged) => {
            report.notes_unreadable.insert("ARCHIVE.md".into(), UnreadableFile::All);
            push_unique(&mut report.names, notes.folder.join("ARCHIVE.md").to_string_lossy().into_owned());
        }
        Ok(found) => {
            record_lost_lines(&notes.folder, "ARCHIVE.md", &found.lost, report);
            for v1_note in &found.it {
                if blocked("ARCHIVE.md", v1_note, report) {
                    continue;
                }
                if let Some((mut id, item)) = prepare_archived_note(v1_note, &projects, chat_index, report) {
                    if let Some(prev_text) = seen_history_ids.get(&id) {
                        if prev_text == &item.text {
                            continue;
                        }
                        id = memory::changed_note_id(&id, &item.text);
                    }
                    seen_history_ids.insert(id.clone(), item.text.clone());
                    history_batch.push((id, item));
                }
            }
        }
    }
    if !history_batch.is_empty() {
        let outcomes = memory::brings_history(cx, history_batch)?;
        for outcome in outcomes {
            if let Err(why) = outcome
                && why.code() == ErrorCode::Forgotten
            {
                report.notes_skipped_forgotten += 1;
            }
        }
    }
    Ok(())
}

fn bring_active_batch(cx: &mut deckhand_core::engine::Cx<'_>, batch: Vec<PreparedNote>, allow_unpin_retry: bool, report: &mut NotesImportReport) -> Result<(), Refusal> {
    if batch.is_empty() {
        return Ok(());
    }
    let items: Vec<_> = batch.iter().map(|p| (p.id.clone(), p.note.clone())).collect();
    let outcomes = memory::brings_notes(cx, items)?;
    let mut unpin_retries: Vec<PreparedNote> = vec![];
    for (prep, outcome) in batch.into_iter().zip(outcomes) {
        match outcome {
            Ok(Brought::Added(_)) | Ok(Brought::AlreadyThere) => {}
            Ok(Brought::Beside(beside_id)) => {
                push_unique(&mut report.names, prep.v1_id.clone());
                report.notes_beside.push(ChangedNote { v1_id: prep.v1_id, original_id: prep.id, beside_id });
            }
            Err(why) if why.code() == ErrorCode::Forgotten => {
                report.notes_skipped_forgotten += 1;
            }
            Err(why) if allow_unpin_retry && prep.note.pinned && why.code() == ErrorCode::NoRoom && matches!(why.detail(), Some(Detail::Room(_))) => {
                report.notes_unpinned_for_budget.push(prep.v1_id.clone());
                let mut unpinned = prep;
                unpinned.note.pinned = false;
                unpin_retries.push(unpinned);
            }
            Err(why) => {
                report.notes_refused.push(RefusedNote { file: prep.file, line: prep.line, v1_id: prep.v1_id, code: why.code(), message: why.message().to_string() });
            }
        }
    }
    if !unpin_retries.is_empty() {
        bring_active_batch(cx, unpin_retries, false, report)?;
    }
    Ok(())
}

fn prepare_active_note(file: &str, v1_note: &V1Note, pinned: bool, projects: &ProjectTags, chat_index: &ChatIndex, report: &mut NotesImportReport) -> Option<PreparedNote> {
    let Some(id) = v1_note_id(&v1_note.id) else {
        report.notes_refused.push(RefusedNote {
            file: file.into(),
            line: v1_note.line,
            v1_id: v1_note.id.clone(),
            code: ErrorCode::BadArguments,
            message: "v1 note id could not be converted to a v2 NoteId".into(),
        });
        return None;
    };
    let owner = resolve_owner(file, v1_note, projects);
    let (text, chats) = resolve_note_refs(&v1_note.id, &v1_note.text, &v1_note.refs, &owner, chat_index, report);
    let error = (!v1_note.trigger.is_empty()).then(|| v1_note.trigger.clone());
    let note = Note {
        owner,
        text,
        version: ChangeId::here(1),
        at: Wall::at(0),
        by: Author { source: note_source(&v1_note.source), agent: None, harness: None },
        error,
        chats,
        pinned,
        locked: v1_note.is_locked,
    };
    Some(PreparedNote { file: file.into(), line: v1_note.line, v1_id: v1_note.id.clone(), id, note })
}

fn prepare_archived_note(v1_note: &V1Note, projects: &ProjectTags, chat_index: &ChatIndex, report: &mut NotesImportReport) -> Option<(NoteId, Archived)> {
    let id = v1_note_id(&v1_note.id)?;
    let owner = resolve_owner("ARCHIVE.md", v1_note, projects);
    let (text, chats) = resolve_note_refs(&v1_note.id, &v1_note.text, &v1_note.refs, &owner, chat_index, report);
    let error = (!v1_note.trigger.is_empty()).then(|| v1_note.trigger.clone());
    let at = parse_archive_date(&v1_note.end).unwrap_or_else(|| Wall::at(0));
    let why = (!v1_note.end.is_empty()).then(|| v1_note.end.clone());
    Some((id, Archived { owner, text, at, by: Author { source: note_source(&v1_note.source), agent: None, harness: None }, error, chats, why }))
}

fn record_lost_lines(folder: &Path, rel: &str, lost: &[Lost], report: &mut NotesImportReport) {
    if lost.is_empty() {
        return;
    }
    let full = folder.join(rel).to_string_lossy().into_owned();
    push_unique(&mut report.names, full);
    let mut lines = vec![];
    for item in lost {
        if let Some(num) = item.what.strip_prefix("line ").and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse::<usize>().ok()) {
            if !lines.contains(&num) {
                lines.push(num);
            }
            push_unique(&mut report.names, num.to_string());
        }
    }
    if !lines.is_empty() {
        lines.sort_unstable();
        report.notes_unreadable.insert(rel.into(), UnreadableFile::Lines(lines));
    }
}

fn is_superseded(end: &str) -> bool {
    end.contains("superseded")
}

pub(super) fn v1_note_id(raw: &str) -> Option<NoteId> {
    let stripped = raw.strip_prefix("mem_").or_else(|| raw.strip_prefix("note_"))?;
    NoteId::named(stripped).ok()
}

fn note_source(src: &str) -> Source {
    match src {
        "user" | "user_approved" | "pasted" => Source::User,
        "atlas_auto" => Source::Atlas,
        "job" => Source::Job,
        _ => Source::Agent,
    }
}

fn parse_archive_date(end: &str) -> Option<Wall> {
    // Look for YYYY-MM-DD inside `(archived 2026-12-26)` or `(superseded by ^mem_... on 2026-12-26)`.
    let bytes = end.as_bytes();
    for i in 0..bytes.len().saturating_sub(9) {
        if bytes[i + 4] == b'-'
            && bytes[i + 7] == b'-'
            && end.is_char_boundary(i)
            && end.is_char_boundary(i + 10)
            && let Ok(date) = jiff::civil::Date::strptime("%Y-%m-%d", &end[i..i + 10])
            && let Ok(ts) = jiff::tz::TimeZone::UTC.to_timestamp(date.at(0, 0, 0, 0))
        {
            return Some(Wall::at(ts.as_millisecond()));
        }
    }
    None
}

// ---- §3.16 F + Decided #11 owner resolution

/// Normalizes a project name into v1's tag: drop all but ASCII `[A-Za-z0-9._-]`, THEN truncate to 48 bytes.
pub(crate) fn sanitize_project_tag(name: &str) -> String {
    name.chars().filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-')).take(48).collect()
}

// A tag shared by two projects is ambiguous, not the first project found.
type ProjectTags = HashMap<String, Option<String>>;

fn project_tags(v1: &V1) -> ProjectTags {
    let mut out = ProjectTags::new();
    let Ok(ws) = &v1.workspace else { return out };
    for project in &ws.it.projects {
        if project.cwd.is_empty() {
            continue;
        }
        let name = if project.name.is_empty() { Path::new(&project.cwd).file_name().and_then(|n| n.to_str()).unwrap_or("") } else { &project.name };
        let matched = out.entry(sanitize_project_tag(name)).or_insert_with(|| Some(project.cwd.clone()));
        if matched.as_ref() != Some(&project.cwd) {
            *matched = None;
        }
    }
    out
}

/// A malformed scope or any disagreement between constraints belongs only to the user and Atlas.
fn resolve_owner(file: &str, note: &V1Note, projects: &ProjectTags) -> Owner {
    const KNOWN_HARNESSES: &[&str] = &["pi", "claude", "codex", "agy", "copilot"];
    const PREFIX: &[u8] = b"[scope:";
    let mut project = None;
    if let Some(start) = note.text.as_bytes().windows(PREFIX.len()).position(|w| w.eq_ignore_ascii_case(PREFIX)) {
        let Some((scope, _)) = note.text[start + PREFIX.len()..].split_once(']') else { return Owner::Unknown };
        let mut axes = BTreeSet::new();
        for part in scope.split(';') {
            let Some((k, v)) = part.split_once('=') else { return Owner::Unknown };
            let axis = match k.trim().to_ascii_lowercase().as_str() {
                "project" | "projects" => "projects",
                "harness" | "harnesses" => "harnesses",
                "model" | "models" => "models",
                _ => return Owner::Unknown,
            };
            if !axes.insert(axis) {
                return Owner::Unknown;
            }
            for value in v.split(',').map(str::trim) {
                if value.is_empty() || axis == "harnesses" && !KNOWN_HARNESSES.contains(&value) {
                    return Owner::Unknown;
                }
                if axis == "projects" && project.replace(value).is_some_and(|old| old != value) {
                    return Owner::Unknown;
                }
            }
        }
    }
    if !note.project.is_empty() {
        let Some(Some(cwd)) = projects.get(&note.project) else { return Owner::Unknown };
        if project.replace(cwd).is_some_and(|old| old != cwd) {
            return Owner::Unknown;
        }
    }
    match project {
        Some(path) => Place::new(path).map(Owner::Project).unwrap_or(Owner::Unknown),
        None if file == "USER.md" => Owner::Everyone,
        None => Owner::Unknown,
    }
}

// ---- v1 `sess_...#N` transcript ref resolution (NO-V1.md row 2)

#[derive(Default)]
struct ChatIndex {
    chats: Vec<Chat>,
    turns: HashMap<String, Vec<u32>>,
    names: HashMap<String, usize>,
}

impl ChatIndex {
    fn discover(places: &Places, v1: &V1) -> Self {
        let mut index = Self::default();
        let home = &places.home;
        let data = &places.folders.data;

        // Pi: <home>/.pi/agent/sessions
        index.scan_root(&home.join(".pi/agent/sessions"), Harness::Pi);
        // Copilot: <home>/.copilot/session-state
        index.scan_root(&home.join(".copilot/session-state"), Harness::Copilot);
        // Claude (.claude, .claude-*) & Codex (.codex, .codex-*)
        if let Ok(entries) = fs::read_dir(home) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                if name == ".claude" || name.starts_with(".claude-") {
                    index.scan_root(&entry.path().join("projects"), Harness::Claude);
                } else if name == ".codex" || name.starts_with(".codex-") {
                    index.scan_root(&entry.path().join("sessions"), Harness::Codex);
                }
            }
        }
        // Atlas Pi sessions under <data>/home
        index.scan_root(&data.join("home"), Harness::Pi);
        // Configured chats folder if set in workspace.json
        if let Ok(ws) = &v1.workspace {
            if !ws.it.settings.folders.chats.is_empty() {
                let p = PathBuf::from(&ws.it.settings.folders.chats);
                index.scan_root(&p, Harness::Pi);
            }
            if !ws.it.settings.home_dir.is_empty() {
                let atlas_sessions = PathBuf::from(&ws.it.settings.home_dir).join("atlas/sessions");
                index.scan_root(&atlas_sessions, Harness::Pi);
            }
        }
        index.names = chats::index(&index.chats);
        index
    }

    fn scan_root(&mut self, root: &Path, harness: Harness) {
        safe(root);
        if !root.is_dir() {
            return;
        }
        self.walk(root, root, harness, 0);
    }

    fn walk(&mut self, root: &Path, dir: &Path, harness: Harness, depth: usize) {
        if depth > harness.depth() + 1 {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut children: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        children.sort();
        for path in children {
            safe(&path);
            let Ok(meta) = path.symlink_metadata() else { continue };
            if meta.is_symlink() {
                continue;
            }
            let Ok(rel) = path.strip_prefix(root) else { continue };
            let Some(rel_str) = rel.to_str() else { continue };
            if meta.is_dir() {
                if harness.enters(rel_str) {
                    self.walk(root, &path, harness, depth + 1);
                }
            } else if meta.is_file()
                && let Some(named) = harness.chat_at(rel_str)
            {
                let full = path.to_string_lossy().into_owned();
                if self.turns.contains_key(&full) {
                    continue;
                }
                let Some(raw) = read_transcript_bytes(&path) else { continue };
                let (header, turns) = chats::read(harness, named.helper.as_ref(), raw.split(|b| *b == b'\n'));
                if let Ok(conversation) = ConversationId::named(header.as_deref().unwrap_or(&named.conversation)) {
                    self.turns.insert(full.clone(), turns);
                    self.chats.push(Chat { path: full, conversation });
                }
            }
        }
    }

    fn resolve(&self, source: &str) -> Option<MemoryRef> {
        chats::resolve(source, &self.chats, &self.names, |chat| self.turns.get(&chat.path))
    }
}

fn read_transcript_bytes(path: &Path) -> Option<Vec<u8>> {
    safe(path);
    let mut file = open(path, Links::Refuse, Of::Deckhand).ok()?;
    let bytes = file.read_unchanged(TRANSCRIPT_READ_MAX).ok()?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zst")) {
        let mut unpacker = Unpacker::new().ok()?;
        let mut plain = Vec::new();
        let mut used = 0;
        while used < bytes.len() || !unpacker.has_ended() {
            let step = unpacker.unpack(&bytes[used..], &mut plain, 64 * 1024).ok()?;
            used += step;
            if plain.len() > TRANSCRIPT_READ_MAX {
                return None;
            }
            if step == 0 && unpacker.has_ended() {
                break;
            }
            if step == 0 {
                return None;
            }
        }
        if !unpacker.has_ended() {
            return None;
        }
        Some(plain)
    } else {
        Some(bytes)
    }
}

fn all_notes(notes: &V1Notes) -> impl Iterator<Item = &V1Note> {
    let recall = notes.recall.iter().flat_map(|r| &r.it).flat_map(|file| file.holds.iter());
    notes.user.iter().chain(recall).chain(notes.archive.iter()).flat_map(|f| &f.it)
}

fn has_refs(note: &V1Note) -> bool {
    !note.refs.is_empty() || note.text.contains("sess_")
}

/// Converts v1 `sess_...` refs (both in `refs:` metadata and inline in text) into v2 `conv_...`.
/// - Resolved metadata refs go into `Note.chats`; if the ref carried a turn/range/hash (`#...`), increments `report.dropped_turn_refs`.
/// - Resolved inline refs are rewritten in-place to `conv_...` or `conv_...#N-M` (and also added to `Note.chats`).
/// - Unresolved refs stay as plain words (inline stays untouched; unresolved metadata refs are appended if fitting `NOTE_TEXT_CHARS_MAX`)
///   and are recorded in `report.unresolved_refs`.
fn resolve_note_refs(v1_id: &str, raw_text: &str, refs: &[String], owner: &Owner, chat_index: &ChatIndex, report: &mut NotesImportReport) -> (String, Vec<ChatFrom>) {
    let mut chats: Vec<ChatFrom> = vec![];
    let mut add_chat = |conversation: ConversationId| {
        if !chats.iter().any(|c| c.conversation == conversation) {
            if chats.len() == NOTE_CHATS_MAX {
                chats.remove(0);
            }
            chats.push(ChatFrom { conversation, sign_in: None, owner: owner.clone() });
        }
    };

    // 1. Rewrite any inline `sess_<16hex>...` tokens inside `raw_text`.
    let mut text = rewrite_inline_sess(v1_id, raw_text, chat_index, &mut add_chat, report);

    // 2. Resolve tag `refs:`.
    let mut unresolved_tags: Vec<String> = vec![];
    for r in refs {
        match chat_index.resolve(r) {
            Some(MemoryRef::Chat(conv, _turns)) => {
                if r.contains('#') {
                    report.dropped_turn_refs += 1;
                }
                add_chat(conv);
            }
            Some(_) | None => {
                report.unresolved_refs.push((v1_id.to_string(), r.clone()));
                if !text.contains(r.as_str()) {
                    unresolved_tags.push(r.clone());
                }
            }
        }
    }
    if !unresolved_tags.is_empty() {
        let suffix = format!(" (ref: {})", unresolved_tags.join(", "));
        if text.chars().count() + suffix.chars().count() <= NOTE_TEXT_CHARS_MAX {
            text.push_str(&suffix);
        }
    }
    (text, chats)
}

fn rewrite_inline_sess(v1_id: &str, raw: &str, chat_index: &ChatIndex, add_chat: &mut impl FnMut(ConversationId), report: &mut NotesImportReport) -> String {
    if !raw.contains("sess_") {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if raw[i..].starts_with("sess_") && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_') && i + 21 <= bytes.len() && bytes[i + 5..i + 21].iter().all(u8::is_ascii_hexdigit)
        {
            let mut end = i + 21;
            if end < bytes.len() && bytes[end] == b'#' {
                let mut j = end + 1;
                while j < bytes.len() && (bytes[j].is_ascii_hexdigit() || matches!(bytes[j], b'-' | b'@')) {
                    j += 1;
                }
                if j > end + 1 {
                    end = j;
                }
            }
            let token = &raw[i..end];
            match chat_index.resolve(token) {
                Some(ref mem_ref @ MemoryRef::Chat(ref conv, ref turns)) => {
                    if token.contains('#') && turns.is_none() {
                        report.dropped_turn_refs += 1;
                    }
                    add_chat(conv.clone());
                    out.push_str(&mem_ref.to_string());
                }
                _ => {
                    report.unresolved_refs.push((v1_id.to_string(), token.to_string()));
                    out.push_str(token);
                }
            }
            i = end;
        } else {
            let ch = raw[i..].chars().next().expect("within bounds");
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

// ---- v1 memory-timelines.db -> v2 SQLite timelines

fn import_v1_timelines(cx: &mut deckhand_core::engine::Cx<'_>, v1: &V1, report: &mut NotesImportReport) -> Result<(), Refusal> {
    let found = match &v1.timelines {
        Err(Not::Missing) => return Ok(()),
        Err(Not::Readable(_) | Not::Unchanged) => {
            report.held.insert("timelines".into(), v1_tl::FILE.into());
            push_unique(&mut report.names, v1_tl::FILE.into());
            return Ok(());
        }
        Ok(found) => found,
    };

    // Any database-level SQLite error (integrity check, missing/corrupt table, truncated file) holds ALL timelines.
    if found.lost.iter().any(|loss| loss.what.is_empty() || !found.it.contains_key(&loss.what)) {
        report.held.insert("timelines".into(), v1_tl::FILE.into());
        push_unique(&mut report.names, v1_tl::FILE.into());
        return Ok(());
    }

    let prints = Forgotten::index(cx.model)?;
    for (scope, v1_timeline) in &found.it {
        let check = check_v1_timeline(v1_timeline);
        let id = timeline_id(scope);
        let owner = timeline_owner(scope);

        if check.has_entry_gap {
            // Entry gap (e.g. missing seq in middle): cannot invent missing entries; preserve every readable
            // non-forgotten entry in `notes_history` so zero readable text is lost, and report the damage.
            push_unique(&mut report.names, v1_tl::FILE.into());
            push_unique(&mut report.names, scope.clone());
            let mut items = Vec::with_capacity(v1_timeline.entries.len());
            let scope_hex = short_hex(scope.as_bytes(), 6);
            let hist_owner = match &owner {
                Whose::Atlas => Owner::Unknown,
                Whose::Of(o) => o.clone(),
            };
            for (seq, written) in &v1_timeline.entries {
                if *seq < 0 || u32::try_from(*seq).is_ok_and(|n| prints.has_entry(&id, n)) {
                    continue;
                }
                let note_id = NoteId::named(&format!("tlgap_{scope_hex}_{seq}")).expect("valid history id");
                items.push((
                    note_id,
                    Archived {
                        owner: hist_owner.clone(),
                        text: written.text.clone(),
                        at: Wall::at(written.at.saturating_mul(1_000)),
                        by: timeline_author(&written.source),
                        error: None,
                        chats: vec![],
                        why: Some(format!("timeline gap in {scope} (seq {seq})")),
                    },
                ));
            }
            let outcomes = memory::brings_history(cx, items)?;
            let preserved = outcomes.into_iter().filter(|r| matches!(r, Ok(true))).count();
            report.damaged_timelines.push(DamagedTimeline { scope: scope.clone(), missing: check.missing, preserved_in_history: preserved });
            continue;
        }

        if !check.missing.is_empty() {
            push_unique(&mut report.names, v1_tl::FILE.into());
            push_unique(&mut report.names, scope.clone());
            report.damaged_timelines.push(DamagedTimeline { scope: scope.clone(), missing: check.missing.clone(), preserved_in_history: 0 });
        }

        let len = v1_timeline.entries.len() as u32;
        let mut entries: Vec<Entry> = (0..len)
            .map(|seq| {
                let w = &v1_timeline.entries[&i64::from(seq)];
                let mut entry = Entry::new(Wall::at(w.at.saturating_mul(1_000)), timeline_author(&w.source), None, w.text.clone());
                entry.actor = Some(w.actor.clone());
                entry
            })
            .collect();

        // Build complete, consistent block map (ascending width so parent checks see child waiting status).
        let mut required: Vec<Span> = (0..len).flat_map(|n| Span::entry(n).above(n + 1)).collect();
        required.sort_by_key(|s| (s.width, s.first));
        required.dedup();

        let mut blocks: BTreeMap<Span, Block> = BTreeMap::new();
        for span in required {
            let existing = v1_timeline.blocks.get(&(i64::from(span.first), i64::from(span.width)));
            let mut block = match existing {
                Some(b) => Block { rev: u32::try_from(b.revision.max(0)).unwrap_or(u32::MAX), summary: b.summary.clone() },
                None => Block { rev: 0, summary: None },
            };
            // Ensure no block keeps a summary if either half waits.
            if block.summary.is_some() && span.halves().iter().any(|h| blocks.get(h).is_some_and(|b| b.summary.is_none())) {
                block.summary = None;
            }
            blocks.insert(span, block);
        }

        prints.redact(&id, &mut entries, &mut blocks);
        let summaries = blocks.values().filter(|b| b.summary.is_some()).count();
        let waiting = blocks.len() - summaries;
        let hash_before = hash_timeline(&entries, &blocks);

        let brought = memory::brings(cx, &id, owner, entries, blocks)?;
        if brought {
            report.timelines.insert(
                scope.clone(),
                TimelineReport { timeline_id: id, entries: len as usize, summaries, waiting, whole: check.missing.is_empty(), hash_before, hash_after: String::new(), missing: check.missing },
            );
        }
    }
    Ok(())
}

struct TimelineCheck {
    has_entry_gap: bool,
    missing: Vec<String>,
}

/// v1's completeness check (`memory_tree_check`) over a `V1Timeline`.
fn check_v1_timeline(tl: &V1Timeline) -> TimelineCheck {
    let mut missing = vec![];
    let mut has_entry_gap = false;
    let total = tl.entries.last_key_value().map_or(0, |(last, _)| last.saturating_add(1).max(0));
    if tl.entries.keys().any(|n| *n < 0) || tl.blocks.values().any(|b| b.revision < 0) {
        has_entry_gap = true;
        missing.push("negative number".into());
    }
    // A single corrupt sequence can be near i64::MAX. Stop as soon as the report is full.
    const LIMIT: usize = 101;
    let widths = (0..63).map(|power| 1_i64 << power).take_while(|width| *width <= total);
    for width in widths {
        for first in (0..=total - width).step_by(width as usize) {
            if width == 1 {
                if !tl.entries.contains_key(&first) {
                    has_entry_gap = true;
                    missing.push(format!("entry {first}"));
                }
            } else if !tl.blocks.contains_key(&(first, width)) {
                missing.push(format!("{first}+{width}"));
            }
            if missing.len() == LIMIT {
                return TimelineCheck { has_entry_gap, missing };
            }
        }
    }
    for (&(first, width), block) in &tl.blocks {
        if missing.len() == LIMIT {
            break;
        }
        let half = width / 2;
        let waits = |lo: i64| tl.blocks.get(&(lo, half)).is_some_and(|b| b.summary.is_none());
        if width < 2 || width.count_ones() != 1 || first % width != 0 || first < 0 || first > total - width {
            missing.push(format!("extra {first}+{width}"));
        } else if block.summary.is_some() && (waits(first) || waits(first + half)) {
            missing.push(format!("parent-over-waiting {first}+{width}"));
        }
    }
    TimelineCheck { has_entry_gap, missing }
}

/// Deterministic `TimelineId` from a v1 scope string.
pub fn timeline_id(scope: &str) -> TimelineId {
    TimelineId::named(&short_hex(scope.as_bytes(), 8)).expect("valid timeline id")
}

/// Maps a v1 timeline scope to its v2 `Whose`.
/// - `"atlas"` -> `Whose::Atlas`
/// - Any valid absolute path -> `Whose::Of(Owner::Project(place))` (renders as `OwnedByFolder` when not a registered project,
///   and seamlessly continues as that project if opened again).
/// - Anything else -> `Whose::Of(Owner::Unknown)`.
fn timeline_owner(scope: &str) -> Whose {
    if scope == "atlas" {
        return Whose::Atlas;
    }
    Place::new(scope).map(|place| Whose::Of(Owner::Project(place))).unwrap_or(Whose::Of(Owner::Unknown))
}

fn timeline_author(source: &str) -> Author {
    let source = match source {
        "user" => Source::User,
        "atlas" => Source::Atlas,
        "job" => Source::Job,
        _ => Source::Agent,
    };
    Author { source, agent: None, harness: None }
}

// ---- post-commit on-disk verification & content hashing

fn verify_committed_store(stage_db: &Path, expected_notes: &BTreeMap<NoteId, Note>, expected_history: &BTreeMap<NoteId, Archived>, report: &mut NotesImportReport) -> io::Result<()> {
    let mut store = Store::at(stage_db.to_path_buf());
    let found = store.load().map_err(io::Error::other)?;

    let mut disk_notes: BTreeMap<NoteId, Note> = BTreeMap::new();
    let mut disk_history: BTreeMap<NoteId, Archived> = BTreeMap::new();
    let mut disk_timelines: BTreeMap<TimelineId, Timeline> = BTreeMap::new();

    for row in found.rows {
        match row.table.as_str() {
            "notes" => {
                let id: NoteId = serde_json::from_str(&row.key).map_err(|e| io::Error::other(format!("bad note key on disk: {e}")))?;
                let note: Note = serde_json::from_str(&row.row).map_err(|e| io::Error::other(format!("bad note row on disk: {e}")))?;
                disk_notes.insert(id, note);
            }
            "notes_history" => {
                let id: NoteId = serde_json::from_str(&row.key).map_err(|e| io::Error::other(format!("bad history key on disk: {e}")))?;
                let item: Archived = serde_json::from_str(&row.row).map_err(|e| io::Error::other(format!("bad history row on disk: {e}")))?;
                disk_history.insert(id, item);
            }
            "timelines" => {
                let id: TimelineId = serde_json::from_str(&row.key).map_err(|e| io::Error::other(format!("bad timeline key on disk: {e}")))?;
                let tl: Timeline = serde_json::from_str(&row.row).map_err(|e| io::Error::other(format!("bad timeline row on disk: {e}")))?;
                disk_timelines.insert(id, tl);
            }
            _ => {}
        }
    }

    if disk_notes.len() != expected_notes.len() {
        return Err(io::Error::other(format!("note count mismatch after commit: expected {}, found {}", expected_notes.len(), disk_notes.len())));
    }
    for (id, expected) in expected_notes {
        let actual = disk_notes.get(id).ok_or_else(|| io::Error::other(format!("missing committed note {id}")))?;
        let before = hash_note(id, expected);
        let after = hash_note(id, actual);
        if before != after {
            return Err(io::Error::other(format!("note hash mismatch after commit for {id}")));
        }
        report.note_hashes.insert(id.clone(), after);
    }
    report.notes_imported = disk_notes.len();

    if disk_history.len() != expected_history.len() {
        return Err(io::Error::other(format!("history count mismatch after commit: expected {}, found {}", expected_history.len(), disk_history.len())));
    }
    for (id, expected) in expected_history {
        let actual = disk_history.get(id).ok_or_else(|| io::Error::other(format!("missing committed history {id}")))?;
        let before = hash_archived(id, expected);
        let after = hash_archived(id, actual);
        if before != after {
            return Err(io::Error::other(format!("history hash mismatch after commit for {id}")));
        }
        report.history_hashes.insert(id.clone(), after);
    }
    report.history_imported = disk_history.len();

    // Verify EVERY imported timeline's entries, blocks, completeness check AFTER, and SHA-256 content hash!
    for (scope, tl_report) in &mut report.timelines {
        let tl = disk_timelines.get(&tl_report.timeline_id).ok_or_else(|| io::Error::other(format!("missing committed timeline {scope}")))?;
        if tl.length as usize != tl_report.entries {
            return Err(io::Error::other(format!("timeline {scope} length mismatch after commit: expected {}, found {}", tl_report.entries, tl.length)));
        }
        let mut disk_entries = Vec::with_capacity(tl.length as usize);
        for seq in 0..tl.length {
            let key = serde_json::to_string(&memory::timeline_key(&tl_report.timeline_id, Span::entry(seq))).expect("json string");
            let raw = store.row("far/entries", &key).map_err(|e| io::Error::other(e.to_string()))?.ok_or_else(|| io::Error::other(format!("missing entry {seq} in {scope} after commit")))?;
            let entry: Entry = serde_json::from_str(&raw).map_err(|e| io::Error::other(format!("bad entry {seq} in {scope}: {e}")))?;
            disk_entries.push(entry);
        }
        let mut required: Vec<Span> = (0..tl.length).flat_map(|n| Span::entry(n).above(n + 1)).collect();
        required.sort_by_key(|s| (s.width, s.first));
        required.dedup();
        let mut disk_blocks = BTreeMap::new();
        for span in required {
            let key = serde_json::to_string(&memory::timeline_key(&tl_report.timeline_id, span)).expect("json string");
            let raw = store
                .row("far/blocks", &key)
                .map_err(|e| io::Error::other(e.to_string()))?
                .ok_or_else(|| io::Error::other(format!("missing block {}+{} in {scope} after commit", span.first, span.width)))?;
            let block: Block = serde_json::from_str(&raw).map_err(|e| io::Error::other(format!("bad block {}+{} in {scope}: {e}", span.first, span.width)))?;
            // Completeness check AFTER: no summarized block may sit over a waiting child!
            if block.summary.is_some() && span.halves().iter().any(|h| disk_blocks.get(h).is_some_and(|b: &Block| b.summary.is_none())) {
                return Err(io::Error::other(format!("timeline {scope} block {}+{} has summary over waiting child after commit", span.first, span.width)));
            }
            disk_blocks.insert(span, block);
        }
        let hash_after = hash_timeline(&disk_entries, &disk_blocks);
        if hash_after != tl_report.hash_before {
            return Err(io::Error::other(format!("timeline {scope} content hash mismatch after commit")));
        }
        tl_report.hash_after = hash_after;
    }
    Ok(())
}

/// Deterministic SHA-256 content hash of a note (independent of transient `version` ChangeId).
pub fn hash_note(id: &NoteId, note: &Note) -> String {
    let mut h = Sha256Hasher::new();
    h.update(id.to_string().as_bytes());
    h.update([0]);
    h.update(serde_json::to_vec(&note.owner).expect("owner json"));
    h.update([0]);
    h.update(note.text.as_bytes());
    h.update([0]);
    h.update(note.at.ms().to_le_bytes());
    h.update(serde_json::to_vec(&note.by).expect("author json"));
    h.update([0]);
    if let Some(err) = &note.error {
        h.update(err.as_bytes());
    }
    h.update([0]);
    h.update(serde_json::to_vec(&note.chats).expect("chats json"));
    h.update([u8::from(note.pinned), u8::from(note.locked)]);
    hex_digest(h.finalize())
}

/// Deterministic SHA-256 content hash of an archived history row.
pub fn hash_archived(id: &NoteId, item: &Archived) -> String {
    let mut h = Sha256Hasher::new();
    h.update(id.to_string().as_bytes());
    h.update([0]);
    h.update(serde_json::to_vec(&item.owner).expect("owner json"));
    h.update([0]);
    h.update(item.text.as_bytes());
    h.update([0]);
    h.update(item.at.ms().to_le_bytes());
    h.update(serde_json::to_vec(&item.by).expect("author json"));
    h.update([0]);
    if let Some(err) = &item.error {
        h.update(err.as_bytes());
    }
    h.update([0]);
    h.update(serde_json::to_vec(&item.chats).expect("chats json"));
    if let Some(why) = &item.why {
        h.update([0]);
        h.update(why.as_bytes());
    }
    hex_digest(h.finalize())
}

/// Deterministic SHA-256 content hash over every entry (seq, at, author, text) and every block (first, width, rev, summary).
pub fn hash_timeline(entries: &[Entry], blocks: &BTreeMap<Span, Block>) -> String {
    let mut h = Sha256Hasher::new();
    h.update((entries.len() as u64).to_le_bytes());
    for (seq, entry) in entries.iter().enumerate() {
        h.update((seq as u64).to_le_bytes());
        h.update(entry.at.ms().to_le_bytes());
        h.update(serde_json::to_vec(&(&entry.by, &entry.actor)).expect("author json"));
        h.update([0]);
        h.update(entry.text.as_bytes());
        h.update([0]);
    }
    h.update((blocks.len() as u64).to_le_bytes());
    for (span, block) in blocks {
        h.update(span.first.to_le_bytes());
        h.update(span.width.to_le_bytes());
        h.update(block.rev.to_le_bytes());
        match &block.summary {
            Some(s) => {
                h.update([1]);
                h.update(s.as_bytes());
            }
            None => h.update([0]),
        }
        h.update([0]);
    }
    hex_digest(h.finalize())
}

fn hex_digest(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn short_hex(input: &[u8], bytes: usize) -> String {
    let digest = Sha256Hasher::digest(input);
    digest[..bytes].iter().map(|b| format!("{b:02x}")).collect()
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

// ---- Offline Core + Io seam

fn offline_setup(places: &Places) -> io::Result<Setup> {
    let home = Place::new(places.home.to_str().ok_or_else(|| io::Error::other("home path is not UTF-8"))?).map_err(|_| io::Error::other("invalid home path"))?;
    let data = Place::new(places.folders.data.to_str().ok_or_else(|| io::Error::other("data path is not UTF-8"))?).map_err(|_| io::Error::other("invalid data path"))?;
    let socket = Place::new(places.folders.run.join("core.sock").to_str().ok_or_else(|| io::Error::other("run path is not UTF-8"))?).map_err(|_| io::Error::other("invalid socket path"))?;
    let boot = machine::this_start().map_err(|e| io::Error::other(e.to_string()))?;
    Ok(Setup {
        home,
        data,
        home_said: None,
        name: Line::cleaned("import"),
        os: Line::cleaned(std::env::consts::OS),
        arch: Line::cleaned(std::env::consts::ARCH),
        version: None,
        managed: false,
        installed: None,
        integrations: None,
        failed_version: None,
        is_tried: false,
        gives_way: false,
        temporary: vec![],
        socket,
        boot,
        runs_without_login: false,
        window: Sha256([0; 32]),
        large_view: FRAME_BYTES_MAX as usize,
        holder_needs: Duration::from_secs(1),
        began_with: BeganWith::default(),
    })
}

pub(in crate::import_v1) fn open_offline(places: &Places, db_path: PathBuf) -> io::Result<Core> {
    safe(&db_path);
    let setup = offline_setup(places)?;
    Core::offline(Box::new(OfflineIo { store: Store::at(db_path) }), setup, &deckhand_core::ALL).map_err(io::Error::other)
}

pub(in crate::import_v1) fn open_offline_existing(places: &Places, db_path: PathBuf, expected: Option<(u64, u64)>) -> io::Result<Core> {
    safe(&db_path);
    let setup = offline_setup(places)?;
    Core::offline(Box::new(OfflineIo { store: Store::existing(db_path, expected) }), setup, &deckhand_core::ALL).map_err(io::Error::other)
}

pub(in crate::import_v1) fn open_offline_draft(places: &Places, store: Arc<Mutex<DraftStore>>) -> io::Result<Core> {
    let setup = offline_setup(places)?;
    Core::offline(Box::new(OfflineIo { store: DraftHandle(store) }), setup, &deckhand_core::ALL).map_err(io::Error::other)
}

struct OfflineIo<S> {
    store: S,
}

impl<S> Clock for OfflineIo<S> {
    fn now(&self) -> Now {
        let ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
        Now { mono: Moment(0), wall: Wall::at(ms) }
    }
}
impl<S> Chance for OfflineIo<S> {
    fn random(&mut self) -> [u8; 32] {
        let mut bytes = [0u8; 32];
        machine::random(&mut bytes);
        bytes
    }
}
impl<S: Storage> Storage for OfflineIo<S> {
    fn load(&mut self) -> Result<Found, String> {
        self.store.load()
    }
    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        self.store.row(table, key)
    }
    fn commit(&mut self, changes: &[deckhand_core::model::rows::Change], lasts: Lasts) -> Result<u64, Refusal> {
        self.store.commit(changes, lasts)
    }
}
impl<S> MessageBus for OfflineIo<S> {
    fn send(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn call(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn view(&mut self, _: LinkId, _: Vec<u8>, _: Option<(Channel, Arc<[u8]>)>) -> Sent {
        Sent::Yes
    }
    fn stream(&mut self, _: LinkId, _: Channel, _: Arc<[u8]>) -> Sent {
        Sent::Yes
    }
    fn frame(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn flows(&self, _: LinkId, _: usize) -> bool {
        true
    }
    fn no_views(&mut self, _: LinkId) {}
    fn end_link(&mut self, _: LinkId, _: Vec<u8>) {}
}
impl<S> Process for OfflineIo<S> {
    fn start(&mut self, _: Slot, _: Box<dyn Job>) {}
    fn cancel(&mut self, _: Slot) {}
    fn guards(&mut self, _: Vec<Guarded>) {}
    fn own_file(&self, _: &Place, _: usize) -> Result<Option<Vec<u8>>, Refusal> {
        Ok(None)
    }
    fn runs(&self, _: ProcessId) -> bool {
        false
    }
}
impl<S> Holder for OfflineIo<S> {
    fn tell_holder(&mut self, _: Vec<u8>) {}
    fn has_room(&self) -> bool {
        false
    }
}
impl<S> Watch for OfflineIo<S> {
    fn watches(&mut self, _: &BTreeSet<Place>) {}
}
impl<S> Log for OfflineIo<S> {
    fn note(&mut self, _: &str) {}
    fn happened(&mut self, _: &[u8]) {}
}
