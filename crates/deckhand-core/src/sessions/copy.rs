//! Pi handoffs: one bounded inbox for the whole core, owned by one authenticated link.
//! Only complete copies go to disk. A dormant tab never authorizes a process or carries flags.
use super::{Change, Dormant, Front, Kind, Sessions, Side, Tab, To, begin, change, history, transcripts, works_in};
use crate::{
    engine::{
        Cx, Handle, LinkId, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Last, New, NewFile, NewFolder},
        },
        on,
    },
    model::{
        Model,
        place::{Place, Words},
    },
    views::See,
    workspace::{self, OpenIn},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use deckhand_files::transcript::Harness;
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::desk::{ConversationReceiveCopy, ConversationReceiveCopyReply as Received},
    error::{ErrorCode, Refusal},
    id::{ConversationId, ProjectId, SessionId},
    text::Sha256,
};
use sha2::{Digest, Sha256 as Hash};
use std::{borrow::Cow, sync::Arc, time::Duration};

pub(crate) const PART: usize = 1 << 20;
const MAX: usize = 256 << 20;
const HEADER: usize = 64 << 10;
const IDLE: Duration = Duration::from_secs(60);
fn bad() -> Refusal {
    Refusal::new(ErrorCode::BadArguments, "Invalid Pi conversation or out-of-order copy.")
}
fn large() -> Refusal {
    Refusal::new(ErrorCode::TooLarge, "A conversation may have at most 256 MiB, in parts of at most 1 MiB.")
}
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The conversation, folder or link changed.")
}

#[derive(Clone, PartialEq)]
pub(crate) struct Contents(pub Arc<[u8]>);
impl std::fmt::Debug for Contents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Pi bytes").field(&self.0.len()).finish()
    }
}
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPi {
    file: Place,
    root: Place,
    id: ConversationId,
    folder: Place,
}
pub(crate) fn export(see: &See<'_>, id: &ConversationId) -> Result<ReadPi, Refusal> {
    let chat = history::find(see, id)?;
    if id.machine.is_some() || chat.gone || chat.harness.as_str() != "pi" || chat.cursor.is_none() {
        return Err(bad());
    }
    let project = chat.project(see.model).ok_or_else(stale)?;
    workspace::is_listed(see.model, project)?;
    if !workspace::is_here(see.model, project) || chat.folder(see.model).name().is_empty() {
        return Err(stale());
    }
    let file = chat.file.as_ref().ok_or_else(stale)?;
    let source =
        transcripts(see.model).and_then(|all| all.iter().find(|t| t.file == *file && t.of.format == Harness::Pi && t.of.harness == chat.harness && t.of.account == chat.account)).ok_or_else(stale)?;
    Ok(ReadPi { file: file.clone(), root: source.of.folder.clone(), id: id.clone(), folder: chat.folder(see.model).clone() })
}
fn validate(bytes: &[u8], id: &ConversationId, folder: &Place) -> Result<(), Refusal> {
    if !bytes.ends_with(b"\n") || !bytes.iter().take(HEADER).any(|b| *b == b'\n') {
        return Err(bad());
    }
    // Ignore the message body while parsing: building a JSON tree out of a large untrusted
    // transcript would multiply the byte budget. Duplicate identity fields are invalid.
    #[derive(serde::Deserialize)]
    struct Entry<'a> {
        #[serde(rename = "type", borrow)]
        kind: Cow<'a, str>,
        id: Option<Cow<'a, str>>,
        cwd: Option<Cow<'a, str>>,
    }
    let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
    for (i, line) in text.lines().enumerate() {
        let row: Entry<'_> = serde_json::from_str(line).map_err(|_| bad())?;
        if (row.kind == "session") != (i == 0)
            || i == 0 && (row.id.as_deref() != Some(id.local.as_str()) || row.cwd.as_deref().and_then(|s| Place::new(s).ok()).as_ref().map(Place::name) != Some(folder.name()))
        {
            return Err(bad());
        }
        if deckhand_files::secrets::hidden(line) != line {
            return Err(Refusal::new(ErrorCode::HoldsSecret, "A conversation containing credentials cannot be copied."));
        }
    }
    Ok(())
}
impl Work for ReadPi {
    type Made = Contents;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = IDLE;
    fn work(self, outside: &mut dyn Outside) -> Result<Contents, Refusal> {
        let mut chat = outside.files().chat(&self.file, &self.root)?;
        let size = chat.is()?.size;
        if size > MAX as u64 {
            return Err(large());
        }
        let mut bytes = chat.part(0, size as usize)?;
        if bytes.len() != size as usize {
            return Err(stale());
        }
        let last = bytes.iter().rev().take(16 << 20).position(|b| *b == b'\n').ok_or_else(bad)?;
        bytes.truncate(bytes.len() - last);
        validate(&bytes, &self.id, &self.folder)?;
        Ok(Contents(bytes.into()))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Target {
    link: LinkId,
    project: ProjectId,
    folder: Place,
    id: ConversationId,
}
impl Target {
    fn check(&self, cx: &Cx<'_>) -> Result<(), Refusal> {
        if cx.link() != Some(self.link)
            || !matches!(cx.caller, Caller::UserElsewhere { .. })
            || self.project.machine.is_some()
            || !workspace::is_here(cx.model, self.project)
            || workspace::folder_of(cx.model, self.project)? != &self.folder
        {
            return Err(stale());
        }
        workspace::is_listed(cx.model, self.project)
    }
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Inbox {
    target: Target,
    parts: Vec<Contents>,
    written: usize,
    pub until: Moment,
    pub writing: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Receipt {
    target: Target,
    offset: usize,
    hash: Sha256,
    session: SessionId,
}
pub(super) fn check(model: &Model) {
    if let Some(input) = model[Sessions].incoming.get(&()) {
        assert!(input.written <= MAX && input.parts.len() <= 4096);
        assert_eq!(input.written, input.parts.iter().map(|p| p.0.len()).sum::<usize>());
        assert!(input.target.project.machine.is_none());
    }
}
pub(super) fn went(cx: &mut Cx<'_>, link: LinkId) {
    cx.model[Sessions].incoming.remove_each(|_, input| input.target.link == link);
    cx.model[Sessions].receipt.remove_each(|_, r| r.target.link == link);
}
impl Handle<Sessions> for ConversationReceiveCopy {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Received> {
        if self.harness.as_str() != "pi" || self.conversation.as_str().len() > 256 {
            return Err(bad());
        }
        let id = ConversationId::named(self.conversation.as_str()).map_err(|_| bad())?;
        let target = Target { link: cx.link().ok_or_else(stale)?, project: self.project, folder: workspace::folder_of(cx.model, self.project)?.clone(), id };
        target.check(cx)?;
        if self.data.len() > PART.div_ceil(3) * 4 || self.offset.get() >= MAX as u64 {
            return Err(large());
        }
        let offset = self.offset.get() as usize;
        let part = STANDARD.decode(self.data).map_err(|_| bad())?;
        if part.is_empty() {
            return Err(bad());
        }
        if part.len() > PART || offset + part.len() > MAX {
            return Err(large());
        }
        let last = self.last == Some(true);
        let hash = Sha256(Hash::digest(&part).into());
        let until = cx.now().mono.after(IDLE);
        if let Some(input) = cx.model[Sessions].incoming.change(&()) {
            if input.target != target || input.writing {
                return Err(Refusal::new(ErrorCode::Busy, "Another copy is in progress."));
            }
            if offset < input.written && !last {
                let mut at = 0;
                for p in &input.parts {
                    if at == offset && *p.0 == part[..] {
                        input.until = until;
                        return Ok(Received { session: None }.into());
                    }
                    at += p.0.len();
                }
            }
            if offset != input.written {
                return Err(bad());
            }
            if input.parts.len() >= 4096 {
                return Err(large());
            }
        } else {
            if last
                && let Some(r) = cx.model[Sessions].receipt.get(&())
                && r.target == target
                && r.offset == offset
                && r.hash == hash
                && cx.model[Sessions].session(r.session).is_ok()
            {
                return Ok(Received { session: Some(r.session) }.into());
            }
            if offset != 0 {
                return Err(bad());
            }
            cx.model[Sessions].incoming.insert((), Inbox { target: target.clone(), parts: vec![], written: 0, until, writing: false });
        }
        let input = cx.model[Sessions].incoming.change(&()).expect("one inbox");
        if !last {
            input.written += part.len();
            input.parts.push(Contents(part.into()));
            input.until = until;
            return Ok(Received { session: None }.into());
        }
        input.writing = true;
        let mut parts = input.parts.clone();
        parts.push(Contents(part.into()));
        let job = SavePi { parts, target: target.clone(), root: cx.model.engine.data().clone() };
        cx.wait(on::work(job), Saved { target, offset, hash })
    }
}
#[derive(Debug, PartialEq)]
struct SavePi {
    parts: Vec<Contents>,
    target: Target,
    root: Place,
}
impl Work for SavePi {
    type Made = (ConversationId, Place);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = IDLE;
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let mut bytes = Vec::with_capacity(self.parts.iter().map(|p| p.0.len()).sum());
        for p in self.parts {
            bytes.extend_from_slice(&p.0);
        }
        validate(&bytes, &self.target.id, &self.target.folder)?;
        let fs = outside.files();
        let found = fs.at(&self.target.folder, Last::Itself)?;
        if found.real != self.target.folder || !found.is.is_some_and(|it| it.kind == files::Kind::Folder) {
            return Err(stale());
        }
        // Same source id, real destination folder and complete transcript => same fork, even after restart.
        let digest = Sha256(Hash::digest(&bytes).into());
        let name = format!("{}\0{}\0{digest}", self.target.id.local.as_str(), self.target.folder.told().as_str());
        let mut uuid = Hash::new().chain_update([0x3f, 0x81, 0x5c, 0x02, 0x9e, 0x47, 0x4b, 0x6d, 0xa1, 0x58, 0x27, 0xc4, 0x90, 0x1e, 0x6b, 0xd5]).chain_update(name).finalize();
        uuid[6] = uuid[6] & 15 | 0x80;
        uuid[8] = uuid[8] & 63 | 0x80;
        let hex = Sha256(uuid.into()).to_string();
        let id = ConversationId::named(&format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])).map_err(|_| bad())?;
        let file = self.root.inside(&format!("pi-handoff/{}.jsonl", id.local.as_str())).ok_or_else(bad)?;
        let failed = || Refusal::new(ErrorCode::NotNow, "Could not keep the conversation copy.");
        let folder = file.folder().ok_or_else(bad)?;
        files::folders_above(fs, &folder).1.map_err(|_| failed())?;
        let at = fs.at(&folder, Last::Itself)?;
        if at.real != folder || at.is.as_ref().is_some_and(|it| it.kind != files::Kind::Folder || it.mode & 0o077 != 0) {
            return Err(failed());
        }
        if at.is.is_none() {
            fs.make(&folder, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(|_| failed())?;
        }
        if fs.at(&file, Last::Itself)?.is.is_some() {
            let mut old = fs.chat(&file, &folder)?;
            if old.is()?.size != bytes.len() as u64 || old.part(0, bytes.len())? != bytes {
                return Err(stale());
            }
        } else {
            fs.make(&file, &New::File(NewFile { mode: 0o600, text: bytes.into() })).map_err(|_| failed())?;
        }
        Ok((id, file))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Saved {
    target: Target,
    offset: usize,
    hash: Sha256,
}
impl Step for Saved {
    type Came = (ConversationId, Place);
    type Reply = Received;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Received> {
        let (id, file) = came?;
        self.target.check(cx)?;
        if cx.model[Sessions].incoming.get(&()).is_none_or(|i| i.target != self.target || !i.writing) {
            return Err(stale());
        }
        let existing = cx.model[Sessions].dormant.iter().find_map(|(tab, d)| match d {
            Dormant::Agent { conversation: Some(old), fork_from: Some(source), .. } if old == &id && source == &file => cx.model[Sessions].tab(*tab).ok().map(|t| t.session),
            _ => None,
        });
        let session = if let Some(session) = existing {
            session
        } else {
            let folder = self.target.folder.clone();
            let content =
                Dormant::Agent { harness: "pi".parse().expect("pi"), conversation: Some(id), folder: folder.clone(), account: None, chosen: Box::default(), directory: None, fork_from: Some(file) };
            let session = begin(cx, false);
            works_in(cx, session, OpenIn { folder, project: Some(self.target.project), alone: false });
            let tab = cx.new_id();
            let row = Tab { session, title: Words::new("Pi conversation"), kind: Kind::Agent, agent: None, child: None, stays: true };
            change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front: Front::Shown, preview: false })?;
            cx.model[Sessions].dormant.insert(tab, content);
            session
        };
        cx.model[Sessions].incoming.remove(&());
        cx.model[Sessions].receipt.insert((), Receipt { target: self.target, offset: self.offset, hash: self.hash, session });
        Ok(Received { session: Some(session) }.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: crate::engine::GivenUp, _: &Refusal) {
        if let Some(i) = cx.model[Sessions].incoming.change(&())
            && i.target == self.target
            && i.writing
        {
            i.writing = false;
            if i.written == 0 {
                cx.model[Sessions].incoming.remove(&());
            }
        }
    }
}

#[test]
fn a_copy_has_one_whole_matching_pi_header_and_no_credentials() {
    let id = ConversationId::named("one").unwrap();
    let folder = Place::new("/other/site").unwrap();
    let header = "{\"type\":\"session\",\"id\":\"one\",\"cwd\":\"/work/site\"}\n";
    let accepts = |text: &str| validate(text.as_bytes(), &id, &folder).is_ok();
    assert!(accepts(header));
    assert!(accepts(&header.replace("one", r"\u006fne").replace("work", r#"wo\\r\"k"#)));
    for wrong in [
        header.trim().to_owned(),
        header.repeat(2),
        header.replace("session", "message"),
        header.replace("one", "two"),
        header.replace("site", "docs"),
        format!("{}{}", " ".repeat(HEADER), header),
        format!("{header}{{\"type\":\"message\",\"text\":\"ghp_{}\"}}\n", "x".repeat(36)),
    ] {
        assert!(!accepts(&wrong));
    }
}
