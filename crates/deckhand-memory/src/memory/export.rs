//! `memory.export`: all notes and timelines as Markdown, a file for each owner. **It is for a person to read, and nothing ever reads it again.**

use std::{collections::BTreeMap, fmt::Write as _, time::Duration};

use deckhand_protocol::{
    authority::{Is, Target},
    command::library::{MemoryExport, MemoryExportReply},
    error::{ErrorCode, Refusal},
    id::RequestId,
    number::Count,
};
use sha2::Digest;

use super::{
    Memory, Owner, Sees, Whose,
    ask::{Ask, Before, Got, Question, asks, tells},
    index::finds,
    note::{about, notes},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Hitch, Last, New, NewFile, NewFolder, NotDone, folders_above},
        },
        on,
    },
    model::place::Place,
};

impl Question for MemoryExport {
    type Reply = MemoryExportReply;
    fn ask(&self, cx: &Cx<'_>, sees: &Sees) -> Result<Ask, Refusal> {
        Ok(Ask::Entries { sees: finds(cx.model, cx.now(), sees) })
    }
    fn answer(self, cx: &mut Cx<'_>, before: Before, got: Got) -> Outcome<MemoryExportReply> {
        let Got::Entries(entries) = got else { unreachable!("entries were asked for") };
        let mut files: BTreeMap<Whose, [String; 2]> = BTreeMap::new();
        for (_, note) in notes(cx.model, &before.sees)? {
            let marks: String = [(note.pinned, ", pinned"), (note.locked, ", locked")].iter().filter(|(is, _)| *is).map(|(_, mark)| *mark).collect();
            let error = note.error.as_ref().map(|error| format!("\n  After the error: {}", tells(error))).unwrap_or_default();
            let _ = writeln!(files.entry(Whose::Of(note.owner.clone())).or_default()[0], "- {} ({}{marks}){error}", tells(&note.text), day(note.at.ms()));
        }
        for (id, number, at, text) in entries.iter().rev() {
            let Some(it) = id.parse().ok().and_then(|id| cx.model[Memory].timelines.get(&id)) else { continue };
            let _ = writeln!(files.entry(it.owner.clone()).or_default()[1], "- {number}. {}: {}", day(at * 1000), tells(text));
        }
        let files = files.iter().map(|(whose, [notes, entries])| {
            let (name, title) = named(whose);
            let part = |title: &str, lines: &str| if lines.is_empty() { String::new() } else { format!("\n## {title}\n\n{lines}") };
            (name, format!("# {title}\n{}{}", part("Notes", notes), part("Timeline", entries)))
        });
        let folder = Place::new(self.folder.as_str()).map_err(|why| Refusal::new(ErrorCode::BadArguments, why.to_string()))?;
        let before = before.at(cx.model)?;
        cx.wait(on::work(Writes { folder, files: files.collect() }), Wrote { request: cx.request(), before })
    }
}
/// The file of an owner. (Two folders can have one name.)
fn named(whose: &Whose) -> (String, String) {
    match whose {
        Whose::Atlas => ("atlas.md".into(), "Atlas".into()),
        Whose::Of(Owner::Everyone) => ("everyone.md".into(), "Everyone".into()),
        Whose::Of(Owner::Unknown) => ("unknown.md".into(), "Nobody knows whose".into()),
        Whose::Of(Owner::Folder(at) | Owner::Project(at)) => {
            let (is, path) = (if matches!(whose, Whose::Of(Owner::Folder(_))) { "folder" } else { "project" }, at.told().into_string());
            let hash = sha2::Sha256::digest(&path);
            let name: String = at.name().replace(|c: char| !c.is_alphanumeric(), "-").chars().take(40).collect();
            (format!("{is}-{name}-{:08x}.md", u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]])), tells(&path))
        }
    }
}
/// `2026-12-26`, in UTC. (The days of a 400-year cycle that begins in March.)
pub(super) fn day(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000) + 719_468;
    let (era, of_era) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let (day, month) = (of_year - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    format!("{:04}-{month:02}-{day:02}", era * 400 + year + i64::from(month <= 2))
}

#[derive(Debug, PartialEq)]
struct Writes {
    folder: Place,
    files: Vec<(String, String)>,
}
impl Work for Writes {
    type Made = usize;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(60);
    /// **Nothing that is there is written over,** and if one of them is, none is written.
    fn work(self, outside: &mut dyn Outside) -> Result<usize, Refusal> {
        let files = outside.files();
        let refused = |not: &NotDone| {
            let code = match not.why {
                Hitch::Taken => ErrorCode::AlreadyExists,
                Hitch::Full => ErrorCode::DiskFull,
                _ => ErrorCode::NotReadable,
            };
            Refusal::new(code, "Not all of it could be written there. What was written by then is whole.")
        };
        folders_above(files, &self.folder).1.map_err(|not| refused(&not))?;
        match files.make(&self.folder, &New::Folder(NewFolder { mode: 0o700, files: vec![] })) {
            Err(NotDone { why: Hitch::Taken, .. }) | Ok(_) => {}
            Err(not) => return Err(refused(&not)),
        }
        let folder = files.at(&self.folder, Last::Followed)?.real;
        let all: Vec<_> = self.files.iter().map(|(name, text)| (folder.inside(name).expect("a name of ours"), text)).collect();
        if let Some((at, _)) = all.iter().find(|(at, _)| !matches!(files.at(at, Last::Itself), Ok(found) if found.is.is_none())) {
            return Err(Refusal::new(ErrorCode::AlreadyExists, format!("There is something at {} already, so nothing was written. Choose another folder.", at.told())));
        }
        for (at, text) in &all {
            files.make(at, &New::File(NewFile { text: text.as_bytes().into(), mode: 0o600 })).map_err(|not| refused(&not))?;
        }
        Ok(all.len())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Wrote {
    request: Option<RequestId>,
    before: Before,
}
impl Step for Wrote {
    type Came = usize;
    type Reply = MemoryExportReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<usize, Refusal>) -> Outcome<MemoryExportReply> {
        Ok(MemoryExportReply { files: Count::from(came? as u32) }.into())
    }
}
impl Handle<Memory> for MemoryExport {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        // The file job can have waited in its queue since the Markdown was made. The engine asks again just before it leaves.
        if let Some(wrote) = cx.waiting::<Wrote>().find(|it| it.request == cx.request())
            && !wrote.before.holds(cx)?
        {
            return Err(Refusal::new(ErrorCode::Busy, "Memory changed while the export waited. Ask again."));
        }
        about::<Self>(cx, Is::Itself, |_| Ok(()))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<MemoryExportReply> {
        asks(cx, self)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_day_is_that_of_the_calendar() {
        for (ms, day) in [(0, "1970-01-01"), (-1, "1969-12-31"), (951_782_400_000, "2000-02-29"), (1_798_243_200_000, "2026-12-26"), (4_107_542_400_000, "2100-03-01")] {
            assert_eq!(super::day(ms), day);
        }
    }
}
