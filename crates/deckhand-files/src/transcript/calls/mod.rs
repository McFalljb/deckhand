//! What is worth finding again of what an agent called: that something failed and how, and what it built, changed or asked a
//! database. **Never what it read, what it wrote into a file, or anything of a command that can show a secret,** also when that fails.
//!
//! Each call is of one [`Kind`], and that alone says what is kept of what came of it.

mod command;

use super::{Call, Clean, Outcome, text, value};
use crate::{credentials::is_secret_path, parsers::shell};
use command::{shows_a_secret, words};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Calls that wait for what comes of them. An agent has far fewer at a time, so any more than this never ended. (As in v1.)
pub const WAITING: usize = 1024;
/// Bytes of what was called, and of what came of it.
const CALLED: usize = 240;
const CAME: usize = 360;

/// A call that is kept, until what came of it is there.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Kept {
    what: Clean,
    kind: Kind,
}
/// Of a command that is more than one, the last of these counts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
enum Kind {
    /// Kept only if it fails.
    Other,
    /// Which files, and in our words why it failed: what it says itself can be what was to be edited.
    Edit,
    /// What was called.
    Git,
    /// And the line that says how it went.
    Build,
    /// And the first line of what it changed or found.
    Sql,
}

/// Tools that only show something, by any name that an agent has for one. A name that isn't here is kept only if it fails.
const READS: [&str; 17] =
    ["read", "read_file", "view_file", "view", "open_file", "cat", "glob", "find", "find_files", "ls", "list_dir", "bashoutput", "bash_output", "read_bash", "write_stdin", "write_bash", "taskoutput"];
const SHELLS: [&str; 8] = ["bash", "shell", "shell_command", "exec_command", "local_shell", "container.exec", "run_command", "powershell"];
const EDITS: [&str; 11] = ["edit", "edit_file", "write", "write_file", "create", "apply_patch", "str_replace", "str_replace_editor", "multi_edit", "multiedit", "notebookedit"];
/// Fields that hold a text for a file.
const TEXTS: [&str; 7] = ["content", "new_string", "old_string", "new_str", "old_str", "replacement", "target"];

/// `None`: nothing of it is kept, whatever comes of it.
pub fn kept(call: &Call<'_>) -> Option<Kept> {
    let (name, tool) = (call.name.trim(), call.name.trim().to_lowercase());
    let inner = inner(call.arguments);
    let arguments = inner.as_ref().or(call.arguments);
    if READS.contains(&&*tool) {
        return None;
    }
    let (said, kind) = if SHELLS.contains(&&*tool) {
        of_a_shell(&command(arguments?)?)?
    } else if EDITS.contains(&&*tool) {
        (edited(&files(arguments?))?, Kind::Edit)
    } else {
        let command = arguments.filter(|it| it.is_object()).and_then(command);
        if arguments.is_some_and(|it| words(&told(it)).any(is_secret_path)) || command.is_some_and(|command| shows_a_secret(&command)) {
            return None;
        }
        let is_sql = tool.contains("sql") || tool.contains("migrat") || tool == "query" || tool.starts_with("db_");
        // (what stands beside a name can say that it is a secret, and where it ends)
        (arguments.map(|it| told(&hidden(it))).unwrap_or_default(), if is_sql { Kind::Sql } else { Kind::Other })
    };
    Some(Kept { what: line(&format!("{name}: {}", said.trim())), kind })
}
/// One of which only its end is there, and that says no more than what it was. A shell or a reader can have shown anything.
pub fn unknown(tool: Option<&str>) -> Option<Kept> {
    let name = tool?.trim();
    let is = |names: &[&str]| names.contains(&&*name.to_lowercase());
    let kind = if is(&EDITS) { Kind::Edit } else { Kind::Other };
    (!is(&READS) && !is(&SHELLS)).then(|| Kept { what: line(name), kind })
}
/// Codex has the arguments as JSON in a text.
fn inner(arguments: Option<&Value>) -> Option<Value> {
    json(arguments?.as_str()?)
}
/// An object or a list, if a text is one.
fn json(text: &str) -> Option<Value> {
    let text = text.trim();
    text.starts_with(['{', '[']).then(|| value(text.as_bytes())).flatten()
}
/// In one line, and cut only then.
fn line(text: &str) -> Clean {
    let line = Clean::of(text).split_whitespace().collect::<Vec<_>>().join(" ");
    Clean::from(line).cut(CALLED)
}

// ---- a shell's command

fn of_a_shell(command: &str) -> Option<(String, Kind)> {
    let files = changed(command);
    // (nothing is kept of what comes of a patch, so its text can't be a way around the refusals)
    let judged = if files.is_empty() { command } else { &without_patches(command) };
    if shows_a_secret(judged) {
        return None;
    }
    if !files.is_empty() {
        return Some((edited(&files)?, Kind::Edit));
    }
    // (what follows `<<` is a text for a file, or a program)
    Some((command.split("<<").next().unwrap_or_default().to_owned(), command::kind(command)?))
}
/// The command that a shell was given: as it is, or as its words, and then what they hand to a shell.
fn command(arguments: &Value) -> Option<String> {
    let of_one = |said: &Value| {
        let command = match said {
            Value::Array(words) => match &*words.iter().filter_map(Value::as_str).collect::<Vec<_>>() {
                [command] => (*command).to_owned(),
                [shell, "-c" | "-lc" | "-cl", command] if ["bash", "sh", "zsh", "dash", "fish", "ksh"].contains(&shell.rsplit('/').next().unwrap_or_default()) => (*command).to_owned(),
                words => words.iter().map(|word| shell::quote_for_reading(word)).collect::<Vec<_>>().join(" "),
            },
            other => other.as_str()?.to_owned(),
        };
        (!command.trim().is_empty()).then_some(command)
    };
    match arguments {
        Value::Object(fields) => ["command", "cmd", "CommandLine"].iter().filter_map(|key| fields.get(*key)).find_map(of_one),
        other => of_one(other),
    }
}

// ---- a change of files

fn edited(files: &[&str]) -> Option<String> {
    let is_kept = !files.is_empty() && !files.iter().any(|file| is_secret_path(file));
    is_kept.then(|| files.join(", "))
}
/// Which files a tool changes. Not a word of their texts.
fn files(arguments: &Value) -> Vec<&str> {
    const NAMES: [&str; 7] = ["path", "file_path", "filepath", "file", "target_file", "Path", "notebook_path"];
    match arguments {
        Value::Object(fields) => {
            let named = NAMES.iter().filter_map(|key| text(fields, key)).map(str::trim).filter(|file| !file.is_empty() && !file.contains('\n'));
            named.chain(["patch", "input"].iter().filter_map(|key| text(fields, key)).flat_map(changed)).collect()
        }
        other => other.as_str().map(changed).unwrap_or_default(),
    }
}
/// Which files a patch in Codex's form changes.
fn changed(patch: &str) -> Vec<&str> {
    const MARKS: [&str; 4] = ["*** Update File: ", "*** Add File: ", "*** Delete File: ", "*** Move to: "];
    patch.lines().filter_map(|line| MARKS.iter().find_map(|mark| line.trim().strip_prefix(mark))).collect()
}
fn without_patches(command: &str) -> String {
    let mut is_in = false;
    let is_kept = |line: &&str| {
        let was_in = is_in;
        is_in = (is_in || line.contains("*** Begin Patch")) && !line.contains("*** End Patch");
        !was_in
    };
    command.lines().filter(is_kept).collect::<Vec<_>>().join("\n")
}

/// An object or a list without its secrets.
fn hidden(value: &Value) -> Value {
    if value.is_object() || value.is_array() { json(&Clean::of(&value.to_string())).unwrap_or_default() } else { value.clone() }
}
/// All that arguments say but the texts for files, as `key=value`. A text is as it was before it went into the JSON, so that a secret
/// in it looks like one.
fn told(arguments: &Value) -> String {
    match arguments {
        Value::Object(all) => all.iter().filter(|(key, _)| !TEXTS.contains(&&*key.to_lowercase())).map(|(key, value)| format!("{key}={}", told(value))).collect(),
        Value::Array(all) => all.iter().map(told).collect(),
        Value::String(text) => json(text).map_or_else(|| format!("{text} "), |it| told(&hidden(&it))),
        other => format!("{other} "),
    }
}

// ---- what came of it

/// Whether a call failed, as its harness or its text says. (Codex and Copilot write nothing else down of it.)
pub fn failed(outcome: &Outcome<'_>) -> bool {
    let text = outcome.text.to_lowercase();
    outcome.is_error == Some(true)
        || text.contains("permission denied")
        || text.contains("user denied")
        || text.lines().any(|line| line.starts_with("error:"))
        || codes(&text).any(|code| !code.is_empty())
}
/// The numbers with which programs ended, in a text in small letters, without the zeros before them: 0 is empty.
fn codes(text: &str) -> impl Iterator<Item = &str> {
    const MARKS: [&str; 5] = ["exited with status", "exited with code", "exit status", "exit code", "exit_code"];
    fn number(rest: &str) -> Option<&str> {
        let rest = rest.trim_start_matches([' ', ':', '=', '\t', '"', '\\', '-']);
        let digits = &rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())];
        (!digits.is_empty()).then(|| digits.trim_start_matches('0'))
    }
    MARKS.iter().flat_map(|mark| text.match_indices(mark)).filter_map(|(at, mark)| number(&text[at + mark.len()..]))
}
/// Whether a call does nothing but look for something.
pub fn only_searches(call: &Call<'_>) -> bool {
    let is_a_shell = SHELLS.contains(&&*call.name.trim().to_lowercase());
    is_a_shell && inner(call.arguments).as_ref().or(call.arguments).and_then(command).is_some_and(|command| command::only_searches(&command))
}
/// Whether what came of a search says that there was nothing to find, and not that it went wrong.
pub fn found_nothing(output: &str) -> bool {
    const ITSELF: [&str; 8] = ["sed: ", "awk: ", "head: ", "tail: ", "wc: ", "grep: ", "rg: ", "git: "];
    let text = output.trim().to_lowercase();
    let is_wrong = |line: &str| codes(line).next().is_none() && (says(line, &SAY) || ITSELF.iter().any(|it| line.trim_start().starts_with(it)));
    if text.lines().any(is_wrong) {
        return false;
    }
    let mut codes = codes(&text).peekable();
    if codes.peek().is_some() { codes.all(|code| code == "1") } else { matches!(&*text, "" | "0") || text.contains("no match") || text.contains("(no output)") }
}
/// Whether an output says that the user wanted it not.
pub fn was_denied(output: &str) -> bool {
    let output = output.to_lowercase();
    ["user denied", "tool use was rejected", "interrupted by user", "rejected by user", "aborted by user"].iter().any(|it| output.contains(it))
}

/// What is found of a call that has ended.
pub fn came(call: Kept, outcome: &Outcome<'_>, failed: bool) -> Option<Clean> {
    let Kept { what, kind } = call;
    let came = match (failed, kind) {
        (false, Kind::Other) => return None,
        (false, Kind::Edit | Kind::Git) => return Some(what),
        (false, Kind::Sql) => first_line_with(said(&outcome.text).lines(), &["create table", "alter table", "create index", "schema", "migrat", "column", "table", "row", "|"]),
        (false, Kind::Build) => {
            first_line_with(said(&outcome.text).lines().rev(), &["pass", "fail", "tests", "assertions", "suites", "built", "compiled", "succe", "finished", "errors", "warnings", OK])
        }
        (true, Kind::Edit) => SAY.iter().copied().filter(|word| says(first_line(&outcome.text), &[word])).collect::<Vec<_>>().join(", "),
        (true, _) => error_lines(&said(&outcome.text)),
    };
    let mark = if failed { " -> [error] " } else { " -> " };
    let came = if came.is_empty() && !failed { String::new() } else { format!("{mark}{}", cut(&came, CAME)) };
    Some(Clean::from(format!("{what}{}", came.trim_end())))
}

/// The lines of an output. If it is JSON around them it is hidden as a whole first, since only the name of a field can say that what it
/// has is a secret, and then each of its texts, which can be such JSON again. (As it is written out again: a name can be written with
/// `\u0077` in it.)
fn said(output: &str) -> String {
    fn look(value: &Value, out: &mut String) {
        match value {
            Value::String(text) => *out += &format!("{}\n", said(text)),
            Value::Array(all) => all.iter().for_each(|it| look(it, out)),
            Value::Object(all) => all.values().for_each(|it| look(it, out)),
            _ => {}
        }
    }
    let Some(all) = json(output) else { return Clean::of(output).to_string() };
    let clean = Clean::of(&all.to_string());
    let Some(all) = json(&clean) else { return clean.to_string() };
    let mut out = String::new();
    look(&all, &mut out);
    out
}
fn first_line_with<'a>(mut lines: impl Iterator<Item = &'a str>, words: &[&str]) -> String {
    lines.find(|line| says(line, words)).unwrap_or_default().trim().to_owned()
}
fn first_line(text: &str) -> &str {
    text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default()
}
fn cut(text: &str, most: usize) -> &str {
    text[..text.floor_char_boundary(most)].trim_end()
}

/// Two that are only found as a word of their own: `token` and `room` say nothing.
const OK: &str = "ok";
const OOM: &str = "oom";
/// Whether one of these is in a line.
fn says(line: &str, words: &[&str]) -> bool {
    let line = line.to_lowercase();
    let is_alone = |word: &str| line.split(|c: char| !c.is_alphanumeric()).any(|it| it == word);
    words.iter().any(|word| if [OK, OOM].contains(word) { is_alone(word) } else { line.contains(word) })
}
/// What a line says that tells what went wrong.
const SAY: [&str; 34] = [
    "error",
    "fatal",
    "panic",
    "exception",
    "traceback",
    "fail",
    "denied",
    "syntax",
    "errno",
    "exit code",
    "cannot",
    "can't",
    "unable",
    "not found",
    "undefined",
    "mismatch",
    "violation",
    "assert",
    "segfault",
    OOM,
    "out of memory",
    "killed",
    "timeout",
    "enoent",
    "eacces",
    "refused",
    "invalid",
    "conflict",
    "no such",
    "not allowed",
    "rejected",
    "timed out",
    "unknown",
    "usage:",
];
/// The same of a chat that ended with an error, in a line.
pub fn what_went_wrong(error: &str) -> Clean {
    Clean::from(cut(&error_lines(&said(error)), CAME).to_owned())
}
/// Up to three lines that say what went wrong. If none does, a little of the first: it can be anything.
fn error_lines(output: &str) -> String {
    const FIRST: usize = 120;
    let lines = output.lines().map(str::trim).filter(|line| says(line, &SAY));
    let found: Vec<&str> = lines.take(3).collect();
    if found.is_empty() { cut(first_line(output), FIRST).to_owned() } else { found.join(" | ") }
}
