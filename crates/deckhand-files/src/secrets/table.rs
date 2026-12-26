//! What says that a secret comes, and how its value is written there: only data. The readers are in `read`.

use super::{
    Kind,
    read::{Reader, address, all_in, argument, block, cookie, fields, fragment, in_quotes, query, word},
};
use regex::bytes::{Regex, RegexBuilder};
use std::sync::LazyLock;

pub(super) struct Rule {
    /// The names of a command, and all of it: only there. The names alone are found much quicker.
    pub within: Option<[Regex; 2]>,
    /// What stands before a secret. If there is a group, that only looks like it, and no secret follows.
    pub before: Regex,
    /// Without one, the group is the secret itself.
    pub read: Option<Reader>,
    pub kind: Kind,
    /// Asked of a short value only.
    pub is_one: fn(before: &str, value: &str) -> bool,
}

/// The names of secrets. Something may stand before one, and a number after it.
const NAME: &str =
    "(?:passw(?:or)?d|passphrase|(?:db|smtp)_pass|mysql_pwd|secret|token|(?:api|access|private|secret|stripe|master|encryption|signing)[_-]?key|credentials?|auth(?:orization)?)[_-]?[0-9]*";
/// Who signs in at an address may be called `token`, and that is no name of a value. It holds no sign after which something else
/// may begin: what stands in here is passed over.
const ADDRESS: &str = r#"(://[^\s/:?#"'`<>\\,;&]*:[^\s/?#"'`<>\\,;&]{0,128}@)"#;
/// The `:` after a name. Two of them are code: `Secret::new`.
const COLON: &str = r#"\\*["']?[ \t]*(?:(::)|:)"#;
/// Between that and the value. In a text in quotes a line's end is written out, with as many `\` as it is deep.
const GAP: &str = r"(?:\s|\\+[nrt])*";
/// Between a flag and its value: `=`, the next item of a list, a space or the end of a line.
const NEXT: &str = r#"(?:[ \t]*=[ \t]*|\\*["'],\s*|(?:\s|\\\r?\n)+)"#;
/// Where a command stands: at the beginning, after a sign, a prompt or a space. A path before it is a program's, and no folder's.
const START: &str = r#"(?im)(?:(?:^|[|;&(`$%#>"'\[]|\\[nrt]|\bsudo)[ \t]*(?:[^\s"'`|;&()\]]*/)?|[\s=:](?:[^\s"'`|;&()]*bin/)?)"#;
/// Between the words of a command: its options, with a value or without one.
const OPTIONS: &str = r#"(?:(?:[ \t]|\\\r?\n)+-[^\s;|&]*(?:(?:[ \t]|\\\r?\n)+(?:"[^"\n]*"|'[^'\n]*'|[^\s"'`;|&-][^\s;|&]*))?)*(?:[ \t]|\\\r?\n)+"#;
/// The rest of a command, up to the next one.
const COMMAND: &str = r#"(?:\.exe)?\\*["']?(?:[ \t,]|\\\r?\n)(?:[^\n;|&"'\\]|\\\r?\n|\\[^\n]|"[^"\n]*"|'[^'\n]*'|["'\\])*"#;

/// What begins at the same place is what the first of them says.
pub(super) static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    // Whatever comes there is the secret, however short it is and whatever it looks like.
    let certain = |before: &str, read: Reader| Rule { within: None, before: regex(before), read: Some(read), kind: Kind::Plain, is_one: |_, _| true };
    let command = |words: &str, place: &str| {
        let words = words.replace(' ', OPTIONS);
        Rule { within: Some([regex(&format!("(?i){words}")), regex(&format!("{START}(?:{words}){COMMAND}"))]), is_one: is_no_flag, ..certain(place, argument) }
    };
    // A shape begins a word, or follows `_` or the `\n` of a text within quotes.
    let shape = |shape: &str| Rule { read: None, ..certain(&format!(r"(?:\b|_|\\[nrt])({shape})"), word) };
    vec![
        // ---- by what stands before it
        certain(&format!("(?i)(?:{ADDRESS}|authorization{COLON}{GAP})"), fields),
        // (this says more than that something is a password)
        Rule { kind: Kind::Jwt, ..shape(r"eyJ[A-Za-z0-9_-]{10,}(?:\.[A-Za-z0-9_-]+)+|eyJ[A-Za-z0-9_-]{20,}\.") },
        certain(&format!(r"(?i)(?:{ADDRESS}|\bx-[a-z0-9-]*(?:key|token|secret|auth[a-z-]*){COLON}{GAP})"), word),
        certain(&format!(r"(?i)\bcookie{COLON}{GAP}"), cookie),
        Rule { is_one: is_no_flag, ..certain(&format!("(?i)(?:(--(?:no|print|show)-[a-z_-]+)|--(?:[a-z0-9]+[_-])*(?:{NAME}|bearer){NEXT})"), argument) },
        certain(&format!(r"(?i)(?:{NAME}|[?&][\w.%-]*{NAME}[\w.%-]*)=+"), word),
        Rule { is_one: |_, value| !WORDS.is_match(value.as_bytes()), ..certain(&format!(r#"(?i){NAME}\\*["'][ \t]*(?::|=>?){GAP}"#), in_quotes) },
        // (a list or an object is the secret's as a whole, and what is left is still one)
        Rule { is_one: |_, value| !WORDS.is_match(value.as_bytes()), ..certain(&format!(r#"(?i){NAME}\\*["'][ \t]*:{GAP}[\[{{]"#), all_in) },
        Rule { is_one: |before, value| before.ends_with(['"', '\'']) && !WORDS.is_match(value.as_bytes()), ..certain(r"(?i)passw(?:or)?d[ \t]*[:=]>?\s*", word) },
        certain(&format!(r#"(?i){NAME}["']?:[ \t]*[|>][0-9+-]*[ \t]*(?:#[^\n]*)?\r?\n"#), block),
        // (`ssh://git@…` and `git+https://git@…` name nobody's token)
        Rule { is_one: |before, value| !before.ends_with("//") || value != "git" && !before.ends_with("ssh://"), ..certain("(?i)(?:ssh)?://", address) },
        Rule {
            is_one: |_, value| USER.is_match(value.as_bytes()),
            ..certain(&format!(r#"(?m)(?:(\b(?:docker|podman){OPTIONS}(?:[a-z]+\s+)?(?:run|exec|create){COMMAND})|(?:^|[\s"'])(?:(?i:--(?:proxy-)?user){NEXT}|-u))"#), word)
        },
        Rule { is_one: is_no_flag, ..certain(&format!(r"(?i)\b(?:setx|setenv|set[ \t]+-[a-z]*x[a-z]*)[ \t]+\w*{NAME}[ \t]+"), argument) },
        certain(r"(?i)\bmachine\s+\S+\s+login\s+\S+\s+password\s+", word),
        Rule { read: None, is_one: |_, value| !WORDS.is_match(value.as_bytes()), ..certain(&format!(r"(?i)<[\w.:-]*{NAME}>([^<\s][^<\n]*)</"), word) },
        // (the text was cut before its end. After a place to fill in stands a space or a sign, and other names are mostly such a place)
        Rule { read: None, is_one: |_, value| !WORDS.is_match(value.as_bytes()), ..certain(r#"(?i)<[\w.:-]*(?:passw(?:or)?d|passphrase)[_-]?[0-9]*>([^<\s"'`.,;:()\[\]{}|/\\@>=][^<]*?)\s*$"#, word) },
        // ---- by the command that it is given to
        command("mysql(?:dump|admin)?|mariadb(?:-dump)?|sshpass", r#"[\s"']-[ABCEGHLNXbfinqrstv]*p(?:["'],)?\s*"#),
        command("redis-cli", r#"[\s"'](?:-a|--pass)(?:["'],)?\s*"#),
        command("openssl", r#"[\s"'](?:-k\s+|-pass(?:in|out)?\s+["']?pass:)"#),
        command("curl|wget", &format!(r#"[\s"'](?:(?i:--(?:proxy-)?(?:user|pass)){NEXT}|-[#0-346BGILMNOSVZafgijklnpqsRv]*[uU](?:["'],)?(?:[ \t=]|\\\r?\n)*)"#)),
        command("(?:docker|podman) login", r#"[\s"']-p(?:["'],)?[ \t=]*"#),
        command("aws configure set", r"aws_(?:secret_access_key|session_token)\s+"),
        command("p?npm(?: config)? set", r"_(?:authToken|auth|password)\s+"),
        command("(?:kubectl|oc) create secret", r#"--from-literal(?:=|\s+)["']?[^\s"'=]+="#),
        // ---- by its shape
        shape(concat!(
            r"AKIA[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9_-]{8,}|github_pat_[A-Za-z0-9_]{40,}|xox[abprs]-[A-Za-z0-9_-]{8,}|AIza[A-Za-z0-9_-]{8,}",
            r"|sk-(?:ant|proj)-[A-Za-z0-9_-]{8,}|[rs]k_(?:live|test)_[A-Za-z0-9]+|glpat-[A-Za-z0-9_-]{20,}|hf_[A-Za-z0-9]{20,}|npm_[A-Za-z0-9]{20,}"
        )),
        // (a style sheet has names like that, in small letters)
        Rule { is_one: |_, value| value.bytes().any(|c| c.is_ascii_digit() || c.is_ascii_uppercase()), ..shape("sk-[A-Za-z0-9_-]{10,}") },
        // ---- by a word before it, where its look decides: words and code stand there too
        Rule { is_one: |_, value| is_mixed(value), ..certain(r"(?i)\b(?:bearer|basic)\s+", word) },
        Rule { is_one: looks_like_one, ..certain(&format!(r#"(?i)(?:{ADDRESS}|{NAME}\\*["']?[ \t]*(?:(::)|:=[ \t]*|:{GAP}|=>?[ \t]*))"#), word) },
    ]
});

/// How somebody tells one who types it for an agent, beside all of the above: v1's `prompt_preview`.
///
/// After *token*, *basic* or *auth:* v1 hid whatever came, since nobody saw its preview but plugins. A title is read by the user, and there
/// *fix(auth): refresh the token first* has to stay. So after those comes something that no word looks like.
pub(super) static IN_A_PROMPT: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let certain = |before: &str, read: Reader| Rule { within: None, before: regex(before), read: Some(read), kind: Kind::Plain, is_one: |_, _| true };
    vec![
        certain(
            r#"(?i)(?:^|[\s"'`(\[{<])(?:passw(?:or)?d|passwd|pwd|passphrase|secret|token|api[ _-]?key|credentials?|key)["'`,;()\[\]{}<>]*\s+is(?:\s+(?:[:=]|bearer|basic|token|digest))*\s+"#,
            word,
        ),
        certain(r#"(?i)\b(?:passw(?:or)?d|passwd|pwd|passphrase)["']?[ \t]*(?:(::)|[:=]\s*)"#, word),
        Rule { is_one: |_, value| is_no_word(value), ..certain(&format!(r#"(?i)(?:{NAME}|key|pwd|cookie|session)["']?[ \t]*(?:(::)|[:=][ \t]*)"#), word) },
        Rule { is_one: |_, value| is_no_word(value), ..certain(r"(?i)\b(?:bearer|basic|token|digest)[ \t]+", word) },
        certain(r#"(?i)\b[a-z][a-z0-9+.-]*://[^\s?#"'<>`]*\?"#, query),
        certain(r#"(?i)\b[a-z][a-z0-9+.-]*://[^\s#"'<>`]*#"#, fragment),
        // (long, and with nothing in it that a sentence or a path has)
        Rule { read: None, is_one: is_opaque, ..certain(r#"(?:^|[\s"'`,;()\[\]{}<>=])([A-Za-z0-9_+/-]{24,}=*)(?:$|[\s"'`,;()\[\]{}<>])"#, word) },
        Rule { read: None, is_one: |_, value| is_no_word(value), ..certain(r"\b((?:pypi-|ASIA|[pr]k_|npm_|glpat-|github_pat_)[A-Za-z0-9_-]{4,})", word) },
    ]
});
fn is_no_word(value: &str) -> bool {
    value.len() >= 6 && value.bytes().any(|c| c.is_ascii_digit()) && value.bytes().any(|c| c.is_ascii_alphabetic())
}
fn is_opaque(_: &str, value: &str) -> bool {
    let has = |is: fn(&u8) -> bool| value.as_bytes().iter().any(is);
    let (small, large) = (has(u8::is_ascii_lowercase), has(u8::is_ascii_uppercase));
    let looks_so = if value.contains('/') { !value.starts_with('/') && small && large } else { small || large };
    has(u8::is_ascii_digit) && looks_so
}

/// Text is looked at as bytes: `\s`, `\b` and capitals are ASCII's, which is quick, and any other character is one of a word's.
pub(super) fn regex(pattern: &str) -> Regex {
    RegexBuilder::new(pattern).unicode(false).build().expect("a pattern of ours")
}

// ---- what is no secret where one could stand

/// The name of a variable, what a command prints, a place to fill in, the name of a scheme, the mark of a key that isn't there, and
/// dots and their like: they stand for something, also where whatever comes is the secret.
pub(super) static NONE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"^(?:(?:(?:\$[A-Z_]+|\$\{[^{}]*\}|\$\{\{[^{}]*\}\}):?)+|\$\((?:(?:[^()]|\([^()]*\))*\))?|<[^<>]*>|\[[A-Z _-]+\]|\{[\w.:?!]*\}|(?i:bearer|basic)|-----(?:BEGIN|END)|(?:[-*.=<>|{(\[\\\s]|•|…)*)$",
    )
});
/// What stands in quotes and says whether there is one.
static WORDS: LazyLock<Regex> = LazyLock::new(|| regex("^(?i:true|false|yes|no|on|off|none|null|nil)$"));
/// `me:hunter2`, but no ports and no address.
static USER: LazyLock<Regex> = LazyLock::new(|| regex("^[A-Za-z_][^:/]*:[^/]"));
/// `successor_secret(…)`, `Vec<u8>`, `&Credentials`, or the next line's name.
static CODE: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:[\[{(]|\w+::|[A-Za-z_]+[\[<{]|[A-Za-z_]\w*(?:!?\((?:[^0-9]|$)|\.[\w.]*[(\[])|(?:[\w.-]+:|&[A-Za-z_]+)$)"));
static FLAG: LazyLock<Regex> = LazyLock::new(|| regex("^(?:--[A-Za-z][A-Za-z0-9-]*(?:=.*)?|-[A-Za-z]{1,6})$"));

/// Another flag stands where the value of one would.
fn is_no_flag(before: &str, value: &str) -> bool {
    !before.ends_with([' ', '\t', '\n']) || !FLAG.is_match(value.as_bytes())
}

/// With a digit or a capital after its first letter, but not all in capitals, as few words are, or so long as few are.
pub(super) fn is_mixed(value: &str) -> bool {
    let has = |is: fn(&u8) -> bool| value.as_bytes()[1..].iter().any(is);
    value.len() >= 16 || value.len() >= 4 && (has(u8::is_ascii_digit) || has(u8::is_ascii_uppercase) && value.bytes().any(|c| c.is_ascii_lowercase()))
}

fn looks_like_one(before: &str, value: &str) -> bool {
    let has = |is: fn(&u8) -> bool| value.as_bytes().iter().any(is);
    let is_password = before.as_bytes()[..5].eq_ignore_ascii_case(b"passw");
    let enough = value.len() >= 12 || has(u8::is_ascii_digit) && (is_password && value.len() >= 4 || value.len() >= 8 && has(u8::is_ascii_alphabetic));
    let is_name = before.contains('\n') && super::read::NAMED.is_match(value.as_bytes());
    enough && !is_name && !CODE.is_match(value.as_bytes())
}
