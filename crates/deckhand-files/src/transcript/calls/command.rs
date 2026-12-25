//! What a shell command does, by the programs that it starts, and whether it can show a secret.
//!
//! Whether it can show one is asked of all its words, in quotes and inner commands too, and it isn't taken apart for that. So nothing gets
//! by in some nesting that nobody thought of, and now and then one that only speaks of a secret is left out, too.

use super::Kind;
use crate::{
    credentials::is_secret_path,
    parsers::shell::{self, Mode},
};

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

/// What is kept of a command that can show no secret. `None`: it only shows something.
pub fn kind(command: &str) -> Option<Kind> {
    let programs = programs(command, 0);
    let kind = programs.iter().map(Program::kind).max().unwrap_or(Kind::Other);
    if kind != Kind::Other {
        return Some(kind);
    }
    let lower = command.to_lowercase();
    let asks = SQL.iter().any(|word| lower.contains(word)) && !programs.iter().any(|it| it.shows() || it.searches());
    let first = programs.iter().find(|it| it.name != "cd");
    (!first.is_some_and(Program::shows)).then_some(if asks { Kind::Sql } else { Kind::Other })
}
/// Whether it does nothing but look for something.
pub fn only_searches(command: &str) -> bool {
    let programs = programs(command, 0);
    programs.iter().any(Program::searches) && programs.iter().all(|it| it.searches() || it.shows() || it.is_one_of(&BESIDE))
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
    fn shows(&self) -> bool {
        SHOWS.contains(&&*self.name)
    }
    fn searches(&self) -> bool {
        self.is_one_of(&SEARCHES)
    }
    fn is_one_of(&self, all: &[(&str, &[&str])]) -> bool {
        all.iter().any(|(name, with)| *name == self.name && (with.is_empty() || self.words.iter().any(|word| with.contains(&&**word))))
    }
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

/// Whether anything of it can show one.
pub fn shows_a_secret(command: &str) -> bool {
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
pub fn words(command: &str) -> impl Iterator<Item = &str> {
    command.split(|c: char| c.is_whitespace() || "\\\"'`;|&(){}[]<>$=:,@".contains(c)).filter(|word| !word.is_empty())
}
fn program(word: &str) -> String {
    word.rsplit('/').next().unwrap_or_default().to_lowercase()
}
