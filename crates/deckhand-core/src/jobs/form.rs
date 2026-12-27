//! A note as a form: the keys that people change, its name, and its steps as a list. Writing it changes only what differs, as the
//! window's own form does (`window/defaults/panels/jobs/{note,steps}.js`): `tests/job-notes/cases.json` holds both to the same
//! bytes. What is written is read again, and has to be what the form said: so no text can become a step of its own.

use std::collections::BTreeMap;

use deckhand_files::parsers::frontmatter::Value;
use deckhand_protocol::{
    command::automation::{JobCreate, StepKind},
    error::{ErrorCode, Refusal},
    id::JobId,
    text::{Line, Text},
};
use jiff::civil::Date;

use super::{
    Secrets,
    edit::{cant_be, line_end, set, that_fits, with_runs},
    note::{Note, STEPS_MAX, Section, Sections, fences, is_plain, parts, sections, title_at},
    owner::Places,
};

/// What it changes, in the order in which new ones are written.
const KEYS: &str = "enabled schedule folder for_project access notify model timeout max_turns hours max_cost touches worktree script_timeout script_env max_sessions handoff_model";
const NAME_BYTES_MAX: usize = 80;
const FILE_NAME_BYTES_MAX: usize = 40;

#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub name: String,
    /// Those that say something.
    pub values: BTreeMap<&'static str, Value>,
    /// In the order in which they run.
    pub steps: Vec<Listed>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub kind: StepKind,
    pub name: String,
    pub text: String,
    /// Which one of the note it is, by the order there. `None`: a new one.
    pub from: Option<usize>,
}

impl Form {
    /// Or why it has to be changed as a text.
    pub fn read(note: &str) -> Result<Self, String> {
        let (front, body) = parts(note);
        let mut front = front?;
        let lines: Vec<&str> = body.split('\n').collect();
        let found = sections(&lines);
        let is_plain = found.is_plain();
        let why = [
            (found.steps.iter().filter(|step| step.kind == StepKind::Handoff).count() > 1, "it has two Handoffs"),
            (found.has_both_words(), "it has a ## Script and a ## Check"),
            (found.steps.len() > STEPS_MAX, "it has more than 12 steps"),
            (found.is_split && !is_plain, "its Recent runs are between its steps"),
        ];
        if let Some((_, why)) = why.into_iter().find(|(is_so, _)| *is_so) {
            return Err(format!("{why}: change the note itself"));
        }
        let listed = |(at, step): (usize, Section)| Listed { kind: step.kind, name: step.name, text: step.text, from: Some(at) };
        let mut steps: Vec<_> = found.steps.into_iter().enumerate().map(listed).collect();
        if is_plain {
            steps.retain(|step| step.kind == StepKind::Script || !step.text.is_empty());
            steps.sort_by_key(|step| step.kind);
        }
        let summary = if let Some(Value::Text(summary)) = front.remove("summary") { summary } else { String::new() };
        let name = title_at(&lines).map_or(&*summary, |at| &lines[at][2..]).trim().into();
        let says_something = |value: &Value| !matches!(value, Value::Text(text) if text.is_empty()) && !matches!(value, Value::List(all) if all.is_empty());
        let values = KEYS.split(' ').filter_map(|key| Some((key, front.remove(key).filter(says_something)?))).collect();
        Ok(Self { name, values, steps })
    }

    /// The note with what this form says, if such a job can run and its steps are read as they are listed.
    pub fn write(&self, note: &str) -> Result<String, String> {
        if self.name.trim().is_empty() || self.name.contains(['\r', '\n']) {
            return Err("a job needs a name, on one line".into());
        }
        let was = Self::read(note)?.steps;
        let idles = |step: &Listed| step.kind == StepKind::Script && was.iter().any(|was| was.from == step.from && was.kind == step.kind && was.text.is_empty());
        if self.steps.iter().any(|step| step.text.trim().is_empty() && !idles(step)) {
            return Err("a step has nothing in it: write what it says or runs, or take it out".into());
        }
        // (whoever takes a lone `\r` for the end of a line, as the window does, could read a step after it. One that the note has stays)
        let lines = |text: &str| text.trim().split('\n').map(|line| line.trim_end_matches('\r')).collect::<Vec<_>>().join("\n");
        let mut seen = std::collections::BTreeSet::new();
        let mut stays = |step: &Listed| step.from.is_some_and(|at| seen.insert(at)) && was.iter().any(|was| (was.from, was.kind, was.text.trim()) == (step.from, step.kind, step.text.trim()));
        if self.steps.iter().any(|step| !stays(step) && lines(&step.text).contains('\r')) {
            return Err("a step has a carriage return within a line: end its lines with a line feed".into());
        }
        let text = self.written(note)?;
        let now = Note::read(&text, "");
        if let Some(why) = now.why_broken() {
            return Err(why.into());
        }
        let listed = self.steps.iter().filter(|step| !step.text.trim().is_empty()).map(|step| (step.kind, step.name.trim(), lines(&step.text)));
        if !now.steps.iter().map(|step| (step.kind, &*step.name, step.text.clone())).eq(listed) {
            let why = "its steps wouldn't run as they are listed: no step can hold a line like ## Script or, in a Script, ```, and a Script without a name runs before the Prompt";
            return Err(why.into());
        }
        Ok(text)
    }
    /// The same without looking at whether it can run.
    pub(super) fn written(&self, note: &str) -> Result<String, String> {
        let old = Self::read(note)?;
        let (front, body) = parts(note);
        let cr = line_end(note).trim_end_matches('\n');
        let mut lines: Vec<String> = body.split('\n').map(String::from).collect();
        let said = |steps: &[Listed]| steps.iter().map(|step| (step.kind, step.from, step.name.trim().to_owned(), step.text.trim().to_owned())).collect::<Vec<_>>();
        if said(&self.steps) != said(&old.steps) {
            // (its last line gets an end as the others have, for what may come after it)
            let last = lines.pop().filter(|last| !last.is_empty());
            lines.extend(last.map(|last| last.trim_end_matches('\r').to_owned() + cr));
            lines.push(cr.into());
            lines = with_steps(&lines.iter().map(|line| &**line).collect::<Vec<_>>(), &self.steps, cr);
            _ = lines.pop_if(|last| is_blank(last));
            lines.push(String::new());
        }
        let name = self.name.trim();
        let is_renamed = name != old.name;
        if is_renamed {
            let title = format!("# {name}{cr}");
            match title_at(&lines.iter().map(|line| &**line).collect::<Vec<_>>()) {
                Some(at) => lines[at] = title,
                None => drop(lines.splice(..0, [title, cr.into()])),
            }
        }
        let mut text = note[..note.len() - body.len()].to_owned() + &lines.join("\n");
        // (a summary that only repeated the name follows it)
        if is_renamed && matches!(front?.get("summary"), Some(Value::Text(summary)) if summary.trim() == old.name) {
            text = set(&text, "summary", Some(&Value::Text(name.into())))?;
        }
        for key in KEYS.split(' ').filter(|key| self.values.get(key) != old.values.get(key)) {
            text = set(&text, key, self.values.get(key))?;
        }
        Ok(text)
    }
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// One that is written, and which of the note's it was.
struct Put<'a> {
    kind: StepKind,
    name: &'a str,
    text: &'a str,
    was: Option<usize>,
}
/// The lines of a body with these steps. One that stays as it was keeps its lines, a changed one is written in its place, and a new
/// one goes under the one above it. Only another order writes all of them anew, where the first one was.
fn with_steps(lines: &[&str], steps: &[Listed], cr: &str) -> Vec<String> {
    let Sections { steps: spans, recent, .. } = sections(lines);
    let mut kept = vec![None; spans.len()];
    let mut all: Vec<Put<'_>> = vec![];
    for step in steps {
        let was = step.from.filter(|at| spans.get(*at).is_some_and(|span| span.kind == step.kind) && kept[*at].is_none());
        let text = step.text.trim();
        if text.is_empty() && !was.is_some_and(|at| step.kind == StepKind::Script && spans[at].text.is_empty()) {
            continue;
        }
        if let Some(at) = was {
            kept[at] = Some(all.len());
        }
        all.push(Put { kind: step.kind, name: step.name.trim(), text, was });
    }
    let old: Vec<_> = all.iter().filter(|put| put.was.is_some()).collect();
    let runs_so = old.len() == all.len() && is_plain(all.iter().map(|put| (put.kind, put.name))) && old.is_sorted_by_key(|put| put.kind);
    let in_place = runs_so || old.is_sorted_by_key(|put| put.was);
    // (one word for all scripts of a note)
    let says_check = old.iter().any(|put| put.was.is_some_and(|at| spans[at].is_check));
    let section = |put: &Put<'_>| section(put, put.was.map(|at| &spans[at]), says_check, lines, cr);

    // where each goes that has no place yet: over or under one that stays, or where the first one was
    let place = |at: usize| {
        let above = all[..at].iter().rev().find_map(|put| put.was).map(|was| (was, true));
        above.or_else(|| all[at..].iter().find_map(|put| put.was).map(|was| (was, false))).filter(|_| in_place)
    };
    let homeless: Vec<_> = (0..all.len()).filter(|at| !in_place || all[*at].was.is_none()).map(|at| (place(at), &all[at])).collect();
    let mut out: Vec<String> = vec![];
    let put_at = |out: &mut Vec<String>, place: Option<(usize, bool)>| {
        let here = homeless.iter().filter(|(it, _)| *it == place);
        for (_, put) in here.clone() {
            if out.last().is_some_and(|line| !is_blank(line)) {
                out.push(cr.into());
            }
            out.extend(section(put));
            out.push(cr.into());
        }
        here.count() > 0
    };
    let copy = |from: usize, to: usize| lines[from..to].iter().map(|line| (*line).to_owned());

    let first = spans.first().map(|span| span.head).or(recent).unwrap_or(lines.len());
    out.extend(copy(0, first));
    put_at(&mut out, None);
    let mut at = first;
    let mut is_gone = false;
    for (nth, span) in spans.iter().enumerate() {
        out.extend(copy(at, span.head));
        put_at(&mut out, Some((nth, false)));
        let put = kept[nth].filter(|_| in_place).map(|at| &all[at]);
        if let Some(put) = put {
            let says_the_same = put.text == span.text;
            if says_the_same && put.name == span.name {
                out.extend(copy(span.head, span.end));
            } else {
                out.extend(section(put));
                if says_the_same {
                    out.extend(copy(without_blanks(lines, span.head + 1, span.end), span.end));
                } else if span.end < lines.len() {
                    out.push(cr.into());
                }
            }
        }
        let has_under = put_at(&mut out, Some((nth, true)));
        is_gone = put.is_none() && !has_under && span.end == lines.len();
        at = span.end;
    }
    out.extend(copy(at, lines.len()));
    // (the last step went, and the blank lines before it go, too)
    while is_gone && out.pop_if(|last| is_blank(last)).is_some() {}
    out
}
/// Where these lines end without the blank ones after them.
fn without_blanks(lines: &[&str], from: usize, to: usize) -> usize {
    (from..to).rev().find(|at| !is_blank(lines[*at])).map_or(from, |at| at + 1)
}
/// A step's lines, without blank ones at the end.
fn section(put: &Put<'_>, span: Option<&Section>, says_check: bool, lines: &[&str], cr: &str) -> Vec<String> {
    let is_script = put.kind == StepKind::Script;
    let word = match put.kind {
        StepKind::Script if span.map_or(says_check, |span| span.is_check) => "Check",
        StepKind::Script => "Script",
        StepKind::Prompt => "Prompt",
        StepKind::FollowUp => "Follow-up",
        StepKind::Handoff => "Handoff",
    };
    let line = |line: &str| line.trim_end_matches('\r').to_owned() + cr;
    let heading = match span {
        Some(span) if span.name == put.name => line(lines[span.head]),
        _ if put.name.is_empty() => format!("## {word}{cr}"),
        _ => format!("## {word}: {}{cr}", put.name),
    };
    let inside = span.map_or(&[][..], |span| &lines[span.head + 1..without_blanks(lines, span.head + 1, span.end)]);
    let same = |lines: &[&str]| lines.iter().map(|line| (*line).to_owned()).collect::<Vec<_>>();
    let text: Vec<_> = put.text.split('\n').map(line).collect();
    let rest = match span {
        Some(span) if span.text == put.text => same(inside),
        // (only the command: what is around it stays)
        _ if is_script && let Some((open, close)) = fences(inside) => [same(&inside[..=open]), text, same(&inside[close..])].concat(),
        _ if is_script => {
            // (what a section without a whole fence says stays under the new one, which has to be its first)
            let gap = inside.first().filter(|first| !is_blank(first)).map(|_| cr.to_owned());
            [vec![format!("```sh{cr}")], text, vec![format!("```{cr}")], gap.into_iter().collect(), same(inside)].concat()
        }
        _ => text,
    };
    [vec![heading], rest].concat()
}

// ---- a new one

/// The note that `job.create` makes. It is switched on, and runs by itself only if it says when.
pub fn create(wish: &JobCreate, places: &Places, id: &JobId, date: Date, secrets: &Secrets) -> Result<String, Refusal> {
    let text = |line: &Option<Line>| line.as_ref().map(|line| line.as_str().trim()).filter(|line| !line.is_empty()).map(String::from);
    let name = secrets.line(&text(&wish.name).unwrap_or_else(|| "New job".into())).cut(NAME_BYTES_MAX);
    let no_owner = || Refusal::new(ErrorCode::NotFound, "There is no such project, or that owner has no folder yet.");
    let owner = wish.owner.as_ref().map(|owner| places.for_project(owner).zip(places.folder_of(owner)).ok_or_else(no_owner)).transpose()?;
    let folder = wish.folder.as_ref().map(ToString::to_string).or_else(|| Some(owner.as_ref()?.1.clone())).unwrap_or_else(|| "~".into());
    let prompt = wish.prompt.as_ref().map(Text::as_str).filter(|prompt| !prompt.trim().is_empty()).unwrap_or("Describe what this job should do, and what its summary should say.");
    let schedule = text(&wish.schedule).unwrap_or_else(|| "manual".into());
    let values = [
        ("enabled", Some("true".into())),
        ("schedule", Some(schedule)),
        ("folder", Some(folder)),
        ("for_project", owner.map(|it| it.0)),
        ("access", Some("read".into())),
        ("notify", Some("always".into())),
    ];
    let form = Form {
        name: name.to_string(),
        values: values.into_iter().filter_map(|(key, value)| Some((key, Value::Text(value?)))).collect(),
        steps: vec![Listed { kind: StepKind::Prompt, name: String::new(), text: prompt.into(), from: None }],
    };
    form.new_note(id, date).map_err(|why| cant_be(&why, secrets)).and_then(that_fits)
}
impl Form {
    pub fn new_note(&self, id: &JobId, date: Date) -> Result<String, String> {
        let head = format!("---\ntype: job\nproject: atlas\ndate: {date}\nstatus: active\ntags: [job]\nupdated_by: deckhand\n---\n");
        let named = set(&set(&head, "id", Some(&Value::Text(id.to_string())))?, "summary", Some(&Value::Text(self.name.trim().into())))?;
        self.write(&with_runs(&format!("{named}# {}\n", self.name.trim()), &[]))
    }
}
/// The name of its file without `.md`; the caller adds a number if there is one with this name.
pub fn file_name(name: &str) -> String {
    let small = name.to_lowercase();
    let words = small.split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit()).filter(|word| !word.is_empty());
    let mut all = words.collect::<Vec<_>>().join("-");
    all.truncate(FILE_NAME_BYTES_MAX);
    let all = all.trim_end_matches('-');
    if all.is_empty() { "job".into() } else { all.into() }
}
