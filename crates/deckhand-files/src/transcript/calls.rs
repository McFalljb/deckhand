//! What is worth finding again of what an agent called: that something failed and how, and what it built, changed or asked a
//! database. **Never what it read, what it wrote into a file, or anything of a command that can show a secret,** also when that fails.
//!
//! Each call is of one [`Kind`], and that alone says what is kept of what came of it.
//!
//! Whether a shell command can show a secret is asked of all its words, in quotes and inner commands too, and it isn't taken apart for
//! that. So nothing gets by in some nesting that nobody thought of, and now and then one that only speaks of a secret is left out, too.
//! What it does is asked of the programs that it starts.

use super::{Call, Clean, Object, Outcome, parse, text};
use crate::{
    credentials::is_secret_path,
    parsers::shell::{self, Mode},
};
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

/// Programs that only show something.
const SHOWS: [&str; 11] = ["cat", "ls", "find", "glob", "head", "tail", "less", "more", "bat", "nl", "tree"];
/// Programs that end as if they had failed when they find nothing, with a word that has to be there (none: any).
const SEARCHES: [(&str, &[&str]); 12] = [
    ("rg", &[]),
    ("grep", &[]),
    ("egrep", &[]),
    ("fgrep", &[]),
    ("pgrep", &[]),
    ("diff", &[]),
    ("cmp", &[]),
    ("which", &[]),
    ("test", &[]),
    ("[", &[]),
    ("command", &["-v", "-V"]),
    ("git", &["grep", "--quiet", "-q", "--exit-code"]),
];
/// What stands beside a search and can't fail in its place, besides [`SHOWS`].
const BESIDE: [(&str, &[&str]); 7] = [("cd", &[]), ("sort", &[]), ("uniq", &[]), ("wc", &[]), ("cut", &[]), ("sed", &["-n"]), ("git", &["diff", "log", "show", "status"])];
/// Programs that start another: their options that have a value of their own, and how many words stand before it.
const STARTS: [(&str, &[&str], usize); 23] = [
    ("sudo", &["-u", "-g", "-h", "-p", "-C"], 0),
    ("doas", &["-u", "-C"], 0),
    ("su", &[], 0),
    ("ssh", &["-p", "-i", "-l", "-o", "-F", "-J", "-L", "-R", "-D", "-W", "-b", "-c", "-e", "-m", "-E"], 1),
    ("time", &["-f", "-o"], 0),
    ("nice", &["-n"], 0),
    ("nohup", &[], 0),
    ("timeout", &["-s", "-k"], 1),
    ("stdbuf", &["-i", "-o", "-e"], 0),
    ("xargs", &["-n", "-I", "-P", "-L", "-d", "-a", "-s", "-E"], 0),
    ("command", &[], 0),
    ("exec", &["-a"], 0),
    ("bash", &["-o", "-O"], 0),
    ("sh", &["-o"], 0),
    ("zsh", &["-o"], 0),
    ("dash", &["-o"], 0),
    ("fish", &[], 0),
    ("npx", &["-p"], 0),
    ("bunx", &[], 0),
    ("devbox", &["-c", "-e"], 1),
    ("uv", &[], 1),
    ("python", &["-W", "-X"], 0),
    ("python3", &["-W", "-X"], 0),
];
/// Programs whose calls are kept, with the word that has to follow (none: any).
const WORTH: [(&str, Kind, &[&str]); 45] = [
    ("git", Kind::Git, &[]),
    ("sqlite3", Kind::Sql, &[]),
    ("psql", Kind::Sql, &[]),
    ("mysql", Kind::Sql, &[]),
    ("mariadb", Kind::Sql, &[]),
    ("duckdb", Kind::Sql, &[]),
    ("clickhouse-client", Kind::Sql, &[]),
    ("alembic", Kind::Sql, &[]),
    ("prisma", Kind::Sql, &[]),
    ("flyway", Kind::Sql, &[]),
    ("liquibase", Kind::Sql, &[]),
    ("goose", Kind::Sql, &[]),
    ("sqlx", Kind::Sql, &[]),
    ("drizzle-kit", Kind::Sql, &[]),
    ("knex", Kind::Sql, &[]),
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
/// Words of a command that asks a database, whichever program has it.
const SQL: [&str; 8] = ["select ", "create table", "alter table", "drop table", "create index", "insert into", "pragma ", ".schema"];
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
        let mut said = String::new();
        arguments.iter().for_each(|it| tell(it, &mut said));
        let command = arguments.filter(|it| it.is_object()).and_then(command);
        if words(&said).any(is_secret_path) || command.is_some_and(|command| shows_a_secret(&command)) {
            return None;
        }
        let is_sql = tool.contains("sql") || tool.contains("migrat") || tool == "query" || tool.starts_with("db_");
        (said, if is_sql { Kind::Sql } else { Kind::Other })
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
    parse(arguments?.as_str()?.trim().as_bytes()).map(Value::Object)
}
/// In one line, and cut only then.
fn line(text: &str) -> Clean {
    let line = Clean::of(text).split_whitespace().collect::<Vec<_>>().join(" ");
    Clean::from(line).cut(CALLED)
}

// ---- a shell's command

fn of_a_shell(command: &str) -> Option<(String, Kind)> {
    // (nothing is kept of what comes of a patch, so its text can't be a way around the refusals)
    let files = changed(command);
    if !files.is_empty() {
        return if shows_a_secret(&without_patches(command)) { None } else { Some((edited(&files)?, Kind::Edit)) };
    }
    if shows_a_secret(command) {
        return None;
    }
    let programs = programs(command, 0);
    let shows = |it: &Program| SHOWS.contains(&&*it.name);
    let mut kind = programs.iter().map(Program::kind).max().unwrap_or(Kind::Other);
    if kind == Kind::Other {
        if programs.first().is_some_and(shows) {
            return None;
        }
        let lower = command.to_lowercase();
        let is_a_search = programs.iter().any(|it| shows(it) || is_one_of(it, &SEARCHES));
        kind = if !is_a_search && SQL.iter().any(|word| lower.contains(word)) { Kind::Sql } else { kind };
    }
    // (what follows `<<` is a text for a file, or a program)
    Some((command.split("<<").next().unwrap_or_default().to_owned(), kind))
}

/// A program that a command starts.
struct Program {
    name: String,
    words: Vec<String>,
}
impl Program {
    fn kind(&self) -> Kind {
        let next = self.words.iter().find(|word| !word.starts_with(['-', '+'])).map_or("", |word| word);
        let is = |then: &[&str]| then.is_empty() || then.contains(&next) || then.iter().any(|flag| flag.starts_with('-') && self.words.iter().any(|word| word == flag));
        WORTH.iter().find(|(name, _, then)| *name == self.name && is(then)).map_or(Kind::Other, |it| it.1)
    }
}
fn is_one_of(it: &Program, all: &[(&str, &[&str])]) -> bool {
    all.iter().any(|(name, with)| *name == it.name && (with.is_empty() || it.words.iter().any(|word| with.contains(&&**word))))
}

/// The programs of a command, without what only starts them: `sudo -u me make`, `bash -lc 'cd app && make'`.
fn programs(command: &str, depth: usize) -> Vec<Program> {
    const DEEPEST: usize = 4;
    let commands = shell::commands(command, Mode::Secrets);
    let of_one = |command: &String| {
        let mut words = shell::without_group(&shell::words(command, Mode::Secrets));
        loop {
            let at = words.iter().position(|word| !is_a_variable(word))?;
            let name = program(&words[at]);
            words.drain(..at);
            // (a command within one, in quotes)
            if words[0].contains(char::is_whitespace) && depth < DEEPEST {
                return Some(programs(&words[0], depth + 1));
            }
            let its = &words[1..];
            let starts = STARTS.iter().find(|it| it.0 == name).filter(|_| !(name == "command" && its.first().is_some_and(|word| word.starts_with('-'))));
            match starts.and_then(|(_, with_value, before)| after(its, with_value, *before)) {
                Some(next) => words.drain(..=next),
                None => return Some(vec![Program { words: words.split_off(1), name }]),
            };
        }
    };
    commands.iter().filter_map(of_one).flatten().collect()
}
/// `NAME=value`
fn is_a_variable(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
}
/// Where the program stands that another one starts.
fn after(words: &[String], with_value: &[&str], mut before: usize) -> Option<usize> {
    let mut at = 0;
    loop {
        let word = words.get(at)?;
        if with_value.contains(&&**word) {
            at += 1;
        } else if !word.starts_with('-') {
            if before == 0 {
                return Some(at);
            }
            before -= 1;
        }
        at += 1;
    }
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

/// The command that a shell was given: as it is, or as its words, and then what they hand to a shell.
fn command(arguments: &Value) -> Option<String> {
    let said = match arguments {
        Value::Object(fields) => ["command", "cmd", "CommandLine"].iter().find_map(|key| fields.get(*key))?,
        other => other,
    };
    let command = match said {
        Value::Array(words) => match &*words.iter().filter_map(Value::as_str).collect::<Vec<_>>() {
            [command] | [_, "-c" | "-lc" | "-cl", command] => (*command).to_owned(),
            words => words.iter().map(|word| shell::quote_for_reading(word)).collect::<Vec<_>>().join(" "),
        },
        other => other.as_str()?.to_owned(),
    };
    (!command.trim().is_empty()).then_some(command)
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
/// Whether an output says that the user wanted it not.
pub fn was_denied(output: &str) -> bool {
    let output = output.to_lowercase();
    ["user denied", "tool use was rejected", "interrupted by user", "rejected by user", "aborted by user"].iter().any(|it| output.contains(it))
}

/// Whether a call does nothing but look for something.
pub fn only_searches(call: &Call<'_>) -> bool {
    let inner = inner(call.arguments);
    let command = SHELLS.contains(&&*call.name.trim().to_lowercase()).then(|| inner.as_ref().or(call.arguments)).flatten().and_then(command);
    let programs = command.map(|command| programs(&command, 0)).unwrap_or_default();
    let searches = |it: &Program| is_one_of(it, &SEARCHES);
    let is_beside = |it: &Program| SHOWS.contains(&&*it.name) || is_one_of(it, &BESIDE);
    programs.iter().any(searches) && programs.iter().all(|it| searches(it) || is_beside(it))
}
/// Whether what came of a search says that there was nothing to find, and not that it went wrong.
pub fn found_nothing(output: &str) -> bool {
    const WRONG: [&str; 26] = [
        "read-only session",
        "not allowed",
        "enoent",
        "no such file",
        "permission denied",
        "not a directory",
        "is a directory",
        "cannot open",
        "cannot read",
        "invalid option",
        "unrecognized option",
        "unknown option",
        "unknown flag",
        "unexpected argument",
        "regex",
        "fatal:",
        "usage:",
        "timed out",
        "killed",
        "segfault",
        "command not found",
        "error:",
        "panic:",
        "traceback",
        "user denied",
        "rejected",
    ];
    const ITSELF: [&str; 8] = ["sed: ", "awk: ", "head: ", "tail: ", "wc: ", "grep: ", "rg: ", "git: "];
    let text = output.trim().to_lowercase();
    if WRONG.iter().any(|it| text.contains(it)) || text.lines().any(|line| ITSELF.iter().any(|it| line.trim_start().starts_with(it))) {
        return false;
    }
    let mut codes = codes(&text).peekable();
    if codes.peek().is_some() { codes.all(|code| code == "1") } else { matches!(&*text, "" | "0") || text.contains("no match") || text.contains("(no output)") }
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
        (true, Kind::Edit) => SAY.iter().filter(|word| says(first_line(&outcome.text), word)).copied().collect::<Vec<_>>().join(", "),
        (true, _) => error_lines(&said(&outcome.text)),
    };
    let mark = if failed { " -> [error] " } else { " -> " };
    let came = if came.is_empty() && !failed { String::new() } else { format!("{mark}{}", cut(&came, CAME)) };
    Some(Clean::from(format!("{what}{}", came.trim_end())))
}

/// The lines of an output. If it is JSON around them it is hidden as it is first, since only the name of a field can say that what it
/// has is a secret, and then each of its texts, which can be such JSON again.
fn said(output: &str) -> String {
    fn look(value: &Value, out: &mut String) {
        match value {
            Value::String(text) => *out += &format!("{}\n", said(text)),
            Value::Array(all) => all.iter().for_each(|it| look(it, out)),
            Value::Object(all) => all.values().for_each(|it| look(it, out)),
            _ => {}
        }
    }
    let clean = Clean::of(output);
    let Some(object) = clean.trim_start().starts_with('{').then(|| parse(clean.trim().as_bytes())).flatten() else { return clean.to_string() };
    let mut out = String::new();
    object.values().for_each(|it| look(it, &mut out));
    out
}
fn first_line_with<'a>(mut lines: impl Iterator<Item = &'a str>, words: &[&str]) -> String {
    lines.find(|line| words.iter().any(|word| says(line, word))).unwrap_or_default().trim().to_owned()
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
fn says(line: &str, word: &str) -> bool {
    let line = line.to_lowercase();
    if [OK, OOM].contains(&word) { line.split(|c: char| !c.is_alphanumeric()).any(|it| it == word) } else { line.contains(word) }
}
/// What a line says that tells what went wrong.
const SAY: [&str; 28] = [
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
];
/// Up to three lines that say what went wrong. If none does, a little of the first: it can be anything.
fn error_lines(output: &str) -> String {
    const FIRST: usize = 120;
    let lines = output.lines().map(str::trim).filter(|line| SAY.iter().any(|word| says(line, word)));
    let found: Vec<&str> = lines.take(3).collect();
    if found.is_empty() { cut(first_line(output), FIRST).to_owned() } else { found.join(" | ") }
}
