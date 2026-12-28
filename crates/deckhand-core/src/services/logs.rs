//! Read whole lines across rotations. A cursor names an open file, never its changing position in the history.

use std::time::Duration;

use deckhand_protocol::{
    authority::{Is, Target},
    command::automation::{ServiceLogs, ServiceLogsReply},
    error::{ErrorCode, Refusal},
    id::ServiceId,
    message::StreamPlace,
    number::Count,
    plugin::LogStream,
    policy::Reach,
    text::Sha256,
};
use sha2::Digest;

use super::{Services, approve::not_found, log_path, lookup};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{Effect, Outside, Pool, Work, files::ServiceLogs as OpenLogs},
        on,
    },
    model::place::Place,
};

const TURN: u64 = 10 * 1024 * 1024;
const PAGE: u64 = 256 * 1024;

impl Handle<Services> for ServiceLogs {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Deckhand))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<ServiceLogsReply> {
        let rec = lookup(cx.model, &self.service)?.ok_or_else(|| not_found(&self.service))?;
        let slug = rec.slug.clone();
        let data = cx.model.engine.data().clone();
        let path = log_path(&data, &slug).ok_or_else(|| not_found(&self.service))?;
        let epoch = cx.model[Services].looks.get(&self.service).map_or(0, |look| look.state_seq);
        let step = Read { service: self.service.clone(), path, epoch };
        cx.wait(on::work(Logs { data, slug, request: self }), step)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Read {
    service: ServiceId,
    path: Place,
    epoch: u64,
}

impl Step for Read {
    type Came = (ServiceLogsReply, usize);
    type Reply = ServiceLogsReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        let (mut reply, age) = came?;
        let rec = lookup(cx.model, &self.service)?.ok_or_else(|| not_found(&self.service))?;
        if cx.model[Services].looks.get(&self.service).map_or(0, |look| look.state_seq) != self.epoch || log_path(cx.model.engine.data(), &rec.slug).as_ref() != Some(&self.path) {
            return Err(changed());
        }
        let path = if age == 0 { Some(self.path) } else { self.path.folder().and_then(|dir| dir.inside(&format!("current.log.{age}"))) };
        reply.path = path.and_then(|path| cx.see().host(&path));
        Ok(reply.into())
    }
}

#[derive(Debug, PartialEq)]
struct Logs {
    data: Place,
    slug: String,
    request: ServiceLogs,
}

impl Work for Logs {
    type Made = (ServiceLogsReply, usize);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let mut files = match outside.files().service_logs(&self.data, &self.slug) {
            Ok(files) => files,
            Err(why) if why.code() == ErrorCode::NotFound => return Ok(empty(&self.request)),
            Err(why) => return Err(why),
        };
        let mut sections = Vec::with_capacity(3);
        let mut size = 0;
        for age in (0..3).rev() {
            let Some(is) = files.file(age) else { continue };
            if is.size > TURN {
                return Err(Refusal::new(ErrorCode::TooLarge, "A service log exceeds the 10 MiB file limit."));
            }
            let (id, len) = (is.id, is.size);
            // Neither the name nor ctime survives rotation. The first line also catches a cut and
            // regrowth with a different start, without invalidating a cursor on every append.
            let mut run = format!("{:x}-{:x}-{:x}", id.dev, id.ino, id.born);
            // A reader that saw the file before even its first line had an end keeps the same id.
            if self.request.after.as_ref().is_none_or(|p| p.run != run) {
                let head = files.part(age, 0, len.min(128) as usize)?;
                let line = head.iter().position(|&b| b == b'\n').map_or(head.len(), |n| n + 1);
                if line == 128 || head.contains(&b'\n') {
                    run = format!("{run}-{}", Sha256(sha2::Sha256::digest(&head[..line]).into()));
                }
            }
            sections.push(Section { age, start: size, len, run });
            size += len;
        }
        if sections.is_empty() {
            return Ok(empty(&self.request));
        }
        if sections.windows(2).any(|pair| pair[0].age != pair[1].age + 1) {
            return Err(changed()); // Never splice a line across a missing file.
        }
        let mut snapshot = Snapshot { files, sections, size };
        let reply = window(&mut snapshot, self.request)?;
        let age = snapshot.sections.iter().find(|s| s.run == reply.from.run).map_or(0, |s| s.age);
        Ok((reply, age))
    }
}

fn empty(request: &ServiceLogs) -> (ServiceLogsReply, usize) {
    let next = StreamPlace { run: String::new(), offset: Count::default() };
    let gap = request.after.as_ref().is_some_and(|place| *place != next);
    (ServiceLogsReply { text: String::new(), from: next.clone(), next, gap, bytes: Count::default(), after: None, path: None }, 0)
}

fn changed() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The service log changed while it was being read. Try again.")
}

// Arithmetic inside one snapshot uses a single byte range. Only file-local offsets leave it.
struct Section {
    age: usize,
    start: u64,
    len: u64,
    run: String,
}
struct Snapshot<'a> {
    files: Box<dyn OpenLogs + 'a>,
    sections: Vec<Section>,
    size: u64,
}
impl Snapshot<'_> {
    fn section(&self, at: u64) -> &Section {
        self.sections.iter().rev().find(|s| s.start <= at).expect("the first section starts at zero")
    }
    fn place(&self, at: u64) -> StreamPlace {
        let section = self.section(at);
        assert!(at <= section.start + section.len);
        StreamPlace { run: section.run.clone(), offset: Count::new(at - section.start).expect("within one file") }
    }
    fn offset(&self, p: &StreamPlace) -> Option<u64> {
        let s = self.sections.iter().find(|s| p.run == s.run)?;
        (p.offset.get() <= s.len).then(|| s.start + p.offset.get())
    }
}

fn part(file: &mut Snapshot<'_>, from: u64, end: u64) -> Result<Vec<u8>, Refusal> {
    assert!(from <= end && end <= file.size && end - from <= PAGE);
    let mut bytes = Vec::with_capacity((end - from) as usize);
    for s in &file.sections {
        let low = from.max(s.start);
        let high = end.min(s.start + s.len);
        if low < high {
            bytes.extend(file.files.part(s.age, low - s.start, (high - low) as usize)?);
        }
    }
    if bytes.len() as u64 != end - from {
        return Err(changed());
    }
    Ok(bytes)
}

// A line can be longer than a page. Look for its end in bounded pieces, never past the snapshot.
fn newline(file: &mut Snapshot<'_>, mut from: u64, end: u64) -> Result<Option<u64>, Refusal> {
    while from < end {
        let until = end.min(from + PAGE);
        if let Some(at) = part(file, from, until)?.iter().position(|&b| b == b'\n') {
            return Ok(Some(from + at as u64 + 1));
        }
        from = until;
    }
    Ok(None)
}

// A newly opened tail might contain only the end of a line still in progress.
fn line_start(file: &mut Snapshot<'_>, mut end: u64) -> Result<u64, Refusal> {
    while end > 0 {
        let from = end.saturating_sub(PAGE);
        if let Some(at) = part(file, from, end)?.iter().rposition(|&b| b == b'\n') {
            return Ok(from + at as u64 + 1);
        }
        end = from;
    }
    Ok(0)
}

fn window(file: &mut Snapshot<'_>, request: ServiceLogs) -> Result<ServiceLogsReply, Refusal> {
    let size = file.size;
    let limit = match request.max_bytes.unwrap_or(0) {
        0 => 64 * 1024,
        n => PAGE.min(u64::from(n)),
    };
    let previous = request.after.is_none() && request.log == Some(LogStream::Previous);
    let end = if previous { file.sections.iter().find(|s| s.age == 1).map_or(0, |s| s.start + s.len) } else { size };
    let known = request.after.as_ref().and_then(|p| file.offset(p));
    let mut gap = false;
    let mut start = match &request.after {
        Some(p) if p.run.is_empty() && p.offset.get() == 0 => 0,
        Some(_) => known.unwrap_or_else(|| {
            gap = true;
            0
        }),
        None => {
            let first = file.sections.iter().find(|s| s.age == usize::from(previous)).map_or(0, |s| s.start);
            let tail = end.saturating_sub(limit);
            // A line can start before a rotation, even in the middle of a UTF-8 character.
            if first > tail { line_start(file, first)?.max(tail) } else { tail }
        }
    };
    // With no predecessor for .2 we cannot prove its first fragment starts a line. Only a
    // retained cursor at that boundary proves it. Never issue such a cursor for a torn prefix.
    let unknown_start = file.sections[0].age == 2 && known != Some(0);
    let waiting = |file: &mut Snapshot<'_>, at, gap| {
        let from = file.place(at);
        let mut next = from.clone();
        let torn = at == 0 && unknown_start;
        if torn {
            next.run.clear();
        }
        let after = newline(file, end, size)?.map(|_| next.clone());
        let bytes = Count::new(file.section(at).len).unwrap();
        Ok(ServiceLogsReply { text: String::new(), from, next, gap: gap || torn, bytes, after, path: None })
    };
    if (start == 0 && unknown_start) || (start > 0 && part(file, start - 1, start)? != b"\n") {
        if let Some(next) = newline(file, start, end)? {
            gap |= start == 0 || request.after.is_some();
            start = next;
        } else {
            let at = line_start(file, start)?;
            return waiting(file, at, gap);
        }
    }
    let mut text = String::new();
    let mut next = start;
    // If even one complete line won't fit, report the loss and try once at the following line.
    // An unfinished line, however large, stays at its start until a later read sees its newline.
    for attempt in 0..2 {
        let until = end.min(start + limit);
        let page = part(file, start, until)?;
        for line in page.split_inclusive(|&b| b == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            let decoded = String::from_utf8_lossy(line);
            if text.len() + decoded.len() > limit as usize {
                break;
            }
            text.push_str(&decoded);
            next += line.len() as u64;
        }
        if next != start || attempt == 1 {
            break;
        }
        let Some(past) = newline(file, start, end)? else { return waiting(file, start, gap) };
        gap = true;
        start = past;
        next = past;
    }
    let after = newline(file, next, size)?.map(|_| file.place(next));
    let bytes = Count::new(file.section(start).len).unwrap();
    Ok(ServiceLogsReply { text, from: file.place(start), next: file.place(next), gap, bytes, after, path: None })
}
