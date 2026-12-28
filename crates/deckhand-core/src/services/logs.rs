//! Read the append-only service log by byte position. The history limit is for readers, not a disk quota.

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
        io::{Effect, Outside, Pool, Work, files::Chat},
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
        let path = log_path(cx.model.engine.data(), &rec.slug).ok_or_else(|| not_found(&self.service))?;
        let epoch = cx.model[Services].looks.get(&self.service).map_or(0, |look| look.state_seq);
        let step = Read { service: self.service.clone(), path: path.clone(), epoch };
        cx.wait(on::work(Logs { path, request: self }), step)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Read {
    service: ServiceId,
    path: Place,
    epoch: u64,
}

impl Step for Read {
    type Came = ServiceLogsReply;
    type Reply = ServiceLogsReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        let mut reply = came?;
        let rec = lookup(cx.model, &self.service)?.ok_or_else(|| not_found(&self.service))?;
        if cx.model[Services].looks.get(&self.service).map_or(0, |look| look.state_seq) != self.epoch || log_path(cx.model.engine.data(), &rec.slug).as_ref() != Some(&self.path) {
            return Err(changed());
        }
        reply.path = cx.see().host(&self.path);
        Ok(reply.into())
    }
}

#[derive(Debug, PartialEq)]
struct Logs {
    path: Place,
    request: ServiceLogs,
}

impl Work for Logs {
    type Made = ServiceLogsReply;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let mut file = match outside.files().service_log(&self.path) {
            Ok(file) => file,
            Err(why) if why.code() == ErrorCode::NotFound => {
                let next = StreamPlace { run: String::new(), offset: Count::default() };
                let gap = self.request.after.is_some_and(|place| place != next);
                return Ok(ServiceLogsReply { text: String::new(), from: next.clone(), next, gap, bytes: Count::default(), after: None, path: None });
            }
            Err(why) => return Err(why),
        };
        let was = file.is()?;
        if was.names != 1 {
            return Err(Refusal::new(ErrorCode::NoAccess, "The service log has another name."));
        }
        let bytes = Count::new(was.size).ok_or_else(|| Refusal::new(ErrorCode::TooLarge, "The log is too large for byte positions."))?;
        // A birth stamp distinguishes reused inodes. The first line also catches a cut and regrowth
        // with a different start, without tying the cursor to a size or a time that changes on append.
        let id = was.id;
        let mut run = format!("{:x}-{:x}-{:x}", id.dev, id.ino, id.born);
        let head = part(&mut *file, 0, was.size.min(128))?;
        let line = head.iter().position(|&b| b == b'\n').map_or(head.len(), |n| n + 1);
        let first = self.request.after.as_ref().is_some_and(|p| p.offset.get() == 0 && (p.run.is_empty() || p.run == run));
        if line == 128 || head.contains(&b'\n') {
            run = format!("{run}-{}", Sha256(sha2::Sha256::digest(&head[..line]).into()));
        }
        let reply = window(&mut *file, self.request, run, first, bytes)?;
        let now = file.is()?;
        if now.id != was.id || now.names != 1 || now.size < was.size {
            return Err(changed());
        }
        Ok(reply)
    }
}

fn changed() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The service log changed while it was being read. Try again.")
}

fn part(file: &mut dyn Chat, from: u64, end: u64) -> Result<Vec<u8>, Refusal> {
    assert!(end - from <= PAGE);
    if file.cancelled() {
        return Err(Refusal::new(ErrorCode::Cancelled, "Reading the service log was cancelled."));
    }
    let bytes = file.part(from, (end - from) as usize)?;
    if bytes.len() as u64 != end - from {
        return Err(changed());
    }
    Ok(bytes)
}

// A line can be longer than a page. Look for its end in bounded pieces, never past the snapshot.
fn newline(file: &mut dyn Chat, mut from: u64, end: u64) -> Result<Option<u64>, Refusal> {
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
fn line_start(file: &mut dyn Chat, oldest: u64, mut end: u64) -> Result<u64, Refusal> {
    while end > oldest {
        let from = oldest.max(end.saturating_sub(PAGE));
        if let Some(at) = part(file, from, end)?.iter().rposition(|&b| b == b'\n') {
            return Ok(from + at as u64 + 1);
        }
        end = from;
    }
    Ok(oldest)
}

fn window(file: &mut dyn Chat, request: ServiceLogs, run: String, first: bool, bytes: Count) -> Result<ServiceLogsReply, Refusal> {
    let size = bytes.get();
    let current = size.saturating_sub(1) / TURN * TURN;
    let oldest = current.saturating_sub(2 * TURN);
    let limit = match request.max_bytes.unwrap_or(0) {
        0 => 64 * 1024,
        n => PAGE.min(u64::from(n)),
    };
    let previous = request.after.is_none() && request.log == Some(LogStream::Previous);
    let end = if previous { current } else { size };
    let (mut start, mut gap) = match &request.after {
        None => (end.saturating_sub(limit), false),
        Some(p) if (first || p.run == run) && (oldest..=size).contains(&p.offset.get()) => (p.offset.get(), false),
        Some(_) => (oldest, true),
    };
    // A tail or an expired cursor may land in the middle of a line. Never return the suffix as a line.
    let place = |at| StreamPlace { run: run.clone(), offset: Count::new(at).expect("inside the snapshot") };
    let waiting = |file: &mut dyn Chat, at, gap| {
        let after = newline(file, end, size)?.map(|_| place(at));
        Ok(ServiceLogsReply { text: String::new(), from: place(at), next: place(at), gap, bytes, after, path: None })
    };
    if start > 0 && part(file, start - 1, start)? != b"\n" {
        if let Some(next) = newline(file, start, end)? {
            start = next;
            gap |= request.after.is_some();
        } else {
            let at = line_start(file, oldest, start)?;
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
    let after = newline(file, next, size)?.map(|_| place(next));
    Ok(ServiceLogsReply { text, from: place(start), next: place(next), gap, bytes, after, path: None })
}
