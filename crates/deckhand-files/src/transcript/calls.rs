//! What is worth finding again of what an agent called: that something failed and how, and what it built, changed or asked a
//! database. **Never what it read, what it wrote into a file, or anything of a command that can show a secret,** also when that fails.
//!
//! A shell command isn't taken apart as a shell would. It is looked at word by word, in quotes and inner commands too. So nothing
//! gets by in some nesting that nobody thought of, and now and then one that only speaks of a secret is left out, too.

use super::{Call, Object, Outcome, hidden, parse, text};
use crate::credentials::is_secret_path;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Bytes of what was called, and of what came of it.
const CALLED: usize = 240;
const CAME: usize = 360;
/// Bytes at each end of an output in which a failure is looked for.
const END: usize = 8192;

/// A call that is kept, until what came of it is there. Without secrets: it is stored.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Kept {
    what: String,
    kind: Kind,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
enum Kind {
    /// Kept only if it fails.
    Other,
    /// A file was changed.
    Edit,
    /// A database, or git.
    Worth,
    /// Its last line says how it went.
    Build,
}

/// Tools that only show something, by any name that an agent has for one. A name that isn't here is kept only if it fails.
const READS: [&str; 17] =
    ["read", "read_file", "view_file", "view", "open_file", "cat", "glob", "find", "find_files", "ls", "list_dir", "bashoutput", "bash_output", "read_bash", "write_stdin", "write_bash", "taskoutput"];
const SHELLS: [&str; 8] = ["bash", "shell", "shell_command", "exec_command", "local_shell", "container.exec", "run_command", "powershell"];
const EDITS: [&str; 11] = ["edit", "edit_file", "write", "write_file", "create", "apply_patch", "str_replace", "str_replace_editor", "multi_edit", "multiedit", "notebookedit"];
/// Fields that hold a text for a file.
const TEXTS: [&str; 7] = ["content", "new_string", "old_string", "new_str", "old_str", "replacement", "target"];

/// Programs that only show something.
const SHOWS: [&str; 11] = ["cat", "ls", "find", "glob", "head", "tail", "less", "more", "bat", "nl", "tree"];
/// Programs whose calls are kept, with the words that have to follow (none: any).
const WORTH: [(&str, Kind, &[&str]); 45] = [
    ("git", Kind::Worth, &[]),
    ("sqlite3", Kind::Worth, &[]),
    ("psql", Kind::Worth, &[]),
    ("mysql", Kind::Worth, &[]),
    ("mariadb", Kind::Worth, &[]),
    ("duckdb", Kind::Worth, &[]),
    ("clickhouse-client", Kind::Worth, &[]),
    ("alembic", Kind::Worth, &[]),
    ("prisma", Kind::Worth, &[]),
    ("flyway", Kind::Worth, &[]),
    ("liquibase", Kind::Worth, &[]),
    ("goose", Kind::Worth, &[]),
    ("sqlx", Kind::Worth, &[]),
    ("drizzle-kit", Kind::Worth, &[]),
    ("knex", Kind::Worth, &[]),
    ("build.sh", Kind::Build, &[]),
    ("pytest", Kind::Build, &[]),
    ("unittest", Kind::Build, &[]),
    ("jest", Kind::Build, &[]),
    ("vitest", Kind::Build, &[]),
    ("mocha", Kind::Build, &[]),
    ("rspec", Kind::Build, &[]),
    ("tsc", Kind::Build, &[]),
    ("eslint", Kind::Build, &[]),
    ("make", Kind::Build, &[]),
    ("cmake", Kind::Build, &[]),
    ("ninja", Kind::Build, &[]),
    ("bazel", Kind::Build, &[]),
    ("gradle", Kind::Build, &[]),
    ("gradlew", Kind::Build, &[]),
    ("mvn", Kind::Build, &[]),
    ("xcodebuild", Kind::Build, &[]),
    ("just", Kind::Build, &[]),
    ("odin", Kind::Build, &["test", "build", "check", "run"]),
    ("npm", Kind::Build, &["run", "test", "build", "check", "lint", "typecheck"]),
    ("pnpm", Kind::Build, &["run", "test", "build", "check", "lint", "typecheck"]),
    ("yarn", Kind::Build, &["run", "test", "build", "check", "lint", "typecheck"]),
    ("bun", Kind::Build, &["run", "test", "build", "check", "lint", "typecheck"]),
    ("node", Kind::Build, &["--test"]),
    ("cargo", Kind::Build, &["test", "nextest", "build", "check", "clippy", "run"]),
    ("go", Kind::Build, &["test", "build", "vet", "run"]),
    ("zig", Kind::Build, &["build", "test"]),
    ("swift", Kind::Build, &["test", "build"]),
    ("mix", Kind::Build, &["test", "compile"]),
    ("dotnet", Kind::Build, &["test", "build", "run"]),
];
/// What shows secrets, or the environment, which has some: a program, and how a later word of the command begins (none: any).
const TELLS: [(&str, &[&str]); 19] = [
    ("env", &[]),
    ("printenv", &[]),
    ("export", &[]),
    ("eval", &[]),
    ("declare", &[]),
    ("typeset", &[]),
    ("security", &["find-", "dump-keychain"]),
    ("op", &["read", "item", "inject", "signin"]),
    ("gh", &["auth"]),
    ("vault", &["kv", "read"]),
    ("aws", &["sts", "secretsmanager", "ssm"]),
    ("kubectl", &["secret"]),
    ("oc", &["secret"]),
    ("pass", &["show"]),
    ("sops", DECRYPTS),
    ("gpg", DECRYPTS),
    ("gpg2", DECRYPTS),
    ("age", DECRYPTS),
    ("openssl", &["enc", "pkcs12", "rsa", "pkey"]),
];
const DECRYPTS: &[&str] = &["-d", "--decrypt", "decrypt"];

/// `None`: nothing of it is kept, whatever comes of it.
pub fn kept(call: &Call<'_>) -> Option<Kept> {
    let name = call.name.trim();
    let tool = name.to_lowercase();
    // (Codex has the arguments as JSON in a text)
    let inner = call.arguments.and_then(Value::as_str).and_then(|text| parse(text.trim().as_bytes())).map(Value::Object);
    let arguments = inner.as_ref().or(call.arguments);
    if READS.contains(&&*tool) {
        return None;
    }
    if SHELLS.contains(&&*tool) {
        let command = command(arguments?)?;
        return match changed(&command) {
            files if !files.is_empty() => edit(name, &files),
            _ => shell(name, &command),
        };
    }
    if EDITS.contains(&&*tool) {
        return edit(name, &files(arguments?));
    }
    let mut said = String::new();
    arguments.iter().for_each(|it| tell(it, &mut said));
    if words(&said).any(is_secret_path) {
        return None;
    }
    let is_worth = tool.contains("sql") || tool.contains("migrat") || tool == "query" || tool.starts_with("db_");
    Some(Kept { what: line(name, &said), kind: if is_worth { Kind::Worth } else { Kind::Other } })
}

fn shell(name: &str, command: &str) -> Option<Kept> {
    if shows_a_secret(command) {
        return None;
    }
    let all: Vec<&str> = words(command).collect();
    let worth = |at: usize| {
        let (program, next) = (program(all[at]), all.get(at + 1).copied().unwrap_or_default());
        WORTH.iter().find(|(name, _, then)| *name == program && (then.is_empty() || then.contains(&next))).map(|(_, kind, _)| *kind)
    };
    let kind = (0..all.len()).find_map(worth);
    if kind.is_none() && all.first().is_some_and(|first| SHOWS.contains(&&*program(first))) {
        return None;
    }
    // (what follows `<<` is a text for a file, or a program)
    let command = command.split("<<").next().unwrap_or_default();
    Some(Kept { what: line(name, command), kind: kind.unwrap_or(Kind::Other) })
}

fn shows_a_secret(command: &str) -> bool {
    // (`e""nv` and `e\nv` are `env` to a shell)
    says_a_secret(command) || says_a_secret(&command.replace(['"', '\'', '\\'], ""))
}
fn says_a_secret(command: &str) -> bool {
    let all: Vec<&str> = words(command).collect();
    let tells = |at: usize| {
        let program = program(all[at]);
        // (`-qd` is `-d`, too)
        let is = |word: &str, then: &str| word.starts_with(then) || then == "-d" && word.starts_with('-') && !word.starts_with("--") && word.contains('d');
        TELLS.iter().any(|(name, then)| *name == program && (then.is_empty() || all[at + 1..].iter().any(|word| then.iter().any(|then| is(&word.to_lowercase(), then)))))
    };
    ["process.env", "os.environ", "getenv", "ENV["].iter().any(|it| command.contains(it))
        // `set` alone shows all variables
        || command.split([';', '|', '&', '\n', '(', ')', '`', '"', '\'']).any(|part| part.trim() == "set")
        || all.iter().any(|word| is_secret_path(word))
        || (0..all.len()).any(tells)
}

/// What stands between all that a shell gives a meaning. So `--key=~/.ssh/id_rsa` and `user@host:.env` are taken apart, too.
fn words(command: &str) -> impl Iterator<Item = &str> {
    command.split(|c: char| c.is_whitespace() || "\\\"'`;|&(){}[]<>$=:,@".contains(c)).filter(|word| !word.is_empty())
}
fn program(word: &str) -> String {
    word.rsplit('/').next().unwrap_or_default().to_lowercase()
}

/// The command that a shell was given, as it is or as its words.
fn command(arguments: &Value) -> Option<String> {
    let said = match arguments {
        Value::Object(fields) => ["command", "cmd", "CommandLine"].iter().find_map(|key| fields.get(*key))?,
        other => other,
    };
    let command = match said {
        Value::Array(words) => words.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        other => other.as_str()?.to_owned(),
    };
    (!command.trim().is_empty()).then_some(command)
}

fn edit(name: &str, files: &[&str]) -> Option<Kept> {
    let is_kept = !files.is_empty() && !files.iter().any(|file| is_secret_path(file));
    is_kept.then(|| Kept { what: line(name, &files.join(", ")), kind: Kind::Edit })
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

/// All that arguments say but the texts for files, as `key=value`. A text is as it was before it went into the JSON, so that a secret
/// in it looks like one.
fn tell(value: &Value, out: &mut String) {
    let mut fields = |fields: &Object| {
        for (key, value) in fields.iter().filter(|(key, _)| !TEXTS.contains(&&*key.to_lowercase())) {
            *out += key;
            *out += "=";
            tell(value, out);
        }
    };
    match value {
        Value::Object(all) => fields(all),
        Value::Array(all) => all.iter().for_each(|it| tell(it, out)),
        Value::String(text) => *out += &format!("{text} "),
        other => *out += &format!("{other} "),
    }
}

/// `bash: cargo test`, in one line without secrets, and cut only then.
fn line(name: &str, said: &str) -> String {
    let clean = hidden(&format!("{name}: {}", said.trim())).split_whitespace().collect::<Vec<_>>().join(" ");
    cut(&clean, CALLED).to_owned()
}
fn cut(text: &str, most: usize) -> &str {
    text[..text.floor_char_boundary(most)].trim_end()
}

// ---- what came of it

/// Whether a call failed, and what is found of it. `call`: as [`kept`] had it. `None` in place of it: nobody knows what it was.
pub fn came(call: Option<Option<Kept>>, tool: Option<&str>, outcome: &Outcome<'_>) -> (bool, Option<String>) {
    let (said, code) = unpacked(&outcome.text);
    let failed = outcome.is_error == Some(true) || code.is_some_and(|code| code != 0) || looks_failed(&said);
    let call = match call {
        Some(call) => call,
        // A shell or a reader can have shown anything.
        None => tool.filter(|tool| ![&READS[..], &SHELLS[..]].concat().contains(&&*tool.to_lowercase())).map(|tool| Kept { what: hidden(tool).into(), kind: Kind::Other }),
    };
    let Some(Kept { what, kind }) = call else { return (failed, None) };
    let came = match (failed, kind) {
        (false, Kind::Other) => return (failed, None),
        (false, Kind::Edit | Kind::Worth) => return (failed, Some(what)),
        // (the lines after it can have the text that was to be changed)
        (true, Kind::Edit) => first_line(&hidden(&said)).to_owned(),
        (true, _) => error_lines(&hidden(&said)),
        (false, Kind::Build) => hidden(&said).lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default().to_owned(),
    };
    let mark = if failed { " -> [error] " } else { " -> " };
    (failed, Some(format!("{what}{mark}{}", cut(&came, CAME)).trim_end().to_owned()))
}

/// The text of an output that is JSON around it, and the exit code in it.
fn unpacked(output: &str) -> (String, Option<i64>) {
    fn look(value: &Value, said: &mut String, code: &mut Option<i64>) {
        match value {
            Value::String(text) => *said += &format!("{text}\n"),
            Value::Array(all) => all.iter().for_each(|it| look(it, said, code)),
            Value::Object(all) => {
                *code = code.or_else(|| all.get("exit_code")?.as_i64());
                all.values().for_each(|it| look(it, said, code));
            }
            _ => {}
        }
    }
    let Some(object) = output.trim_start().starts_with('{').then(|| parse(output.trim().as_bytes())).flatten() else { return (output.into(), None) };
    let (mut said, mut code) = (String::new(), None);
    look(&Value::Object(object), &mut said, &mut code);
    (said, code)
}

/// Whether an output says itself that something failed. Codex and Copilot write nothing else down of it.
fn looks_failed(output: &str) -> bool {
    let head = &output[..output.floor_char_boundary(END)];
    let tail = &output[output.ceil_char_boundary(output.len().saturating_sub(END).max(head.len()))..];
    let text = format!("{head}\n{tail}").to_lowercase();
    let code = |mark: &str| {
        text.match_indices(mark).any(|(at, _)| {
            let number = text[at + mark.len()..].trim_start_matches([' ', ':', '=', '\t', '"', '-']);
            number.split(|c: char| !c.is_ascii_digit()).next().is_some_and(|digits| digits.bytes().any(|digit| digit != b'0'))
        })
    };
    text.contains("permission denied")
        || text.contains("user denied")
        || text.lines().any(|line| line.starts_with("error:"))
        || ["exited with status", "exited with code", "exit status", "exit code", "exit_code"].into_iter().any(code)
}

/// Up to three lines that say what went wrong. If none does, a little of the first: it can be anything.
fn error_lines(output: &str) -> String {
    const SAY: [&str; 25] = [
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
        "timeout",
        "enoent",
        "eacces",
        "refused",
        "invalid",
        "conflict",
    ];
    const FIRST: usize = 120;
    let lines = output.lines().map(str::trim).filter(|line| !line.is_empty());
    let found: Vec<&str> = lines.filter(|line| SAY.iter().any(|word| line.to_lowercase().contains(word))).take(3).collect();
    if found.is_empty() { cut(first_line(output), FIRST).to_owned() } else { found.join(" | ") }
}
fn first_line(text: &str) -> &str {
    text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default()
}
