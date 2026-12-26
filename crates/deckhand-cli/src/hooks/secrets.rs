//! A command line without its secrets: v1's rules for what a hook sends. They need no table of patterns, so a hook is as quick with
//! them. The full ones are `deckhand_files::secrets`; nothing else looks at the text before it is shown.

const HIDDEN: &str = "[hidden]";
/// A name with one of these in it is a secret's.
const NAMES: [&str; 11] = ["passw", "secret", "token", "api_key", "api-key", "apikey", "_key", "credential", "auth", "private-key", "access-key"];
/// The word after one of these is the secret.
const FLAGS: [&str; 13] = ["bearer", "basic", "--password", "--passwd", "--token", "--api-key", "--apikey", "--api_key", "--secret", "--auth-token", "--access-token", "--refresh-token", "--bearer"];
/// What begins so and goes on for so long is one.
const SHAPES: [(&str, usize); 12] =
    [("sk-ant-", 8), ("sk-proj-", 8), ("sk-", 10), ("ghp_", 8), ("gho_", 8), ("ghu_", 8), ("ghs_", 8), ("github_pat_", 8), ("AKIA", 8), ("xoxb-", 8), ("xoxp-", 8), ("AIza", 8)];
const QUOTES: &[char] = &['"', '\'', '(', ')', '[', ']', '{', '}', '<', '>', ',', ';', '`'];

/// The words of a line, with what looks like a secret taken out.
pub fn hidden(line: &str) -> String {
    let words: Vec<_> = line.split_whitespace().collect();
    let runs = |programs: &[&str]| words.iter().any(|word| programs.contains(&word.trim_matches(QUOTES).rsplit('/').next().unwrap_or_default()));
    let (fetches, asks_mysql) = (runs(&["curl", "wget"]), runs(&["mysql", "mysqldump", "mariadb", "mariadb-dump"]));
    let (mut out, mut is_next): (Vec<String>, bool) = (vec![], false);
    for (i, word) in words.iter().enumerate() {
        let plain = word.trim_matches(QUOTES);
        let low = plain.to_ascii_lowercase();
        let is_scheme = low == "bearer" || low == "basic";
        if is_next && !is_scheme {
            out.push(HIDDEN.into());
            is_next = false;
            continue;
        }
        let names_user = low == "-u" || low == "--user";
        let is_pair = words.get(i + 1).is_some_and(|next| next.contains(':'));
        is_next = FLAGS.contains(&low.as_str()) || names_user && (fetches || is_pair) || is_header(&low);
        out.push(if is_next { (*word).into() } else { one(word, plain, fetches, asks_mysql) });
    }
    out.join(" ")
}

fn is_name(low: &str) -> bool {
    NAMES.iter().any(|name| low.contains(name))
}
/// `X-Api-Key:`, whose value is the next word.
fn is_header(low: &str) -> bool {
    low.strip_suffix(':').is_some_and(|name| is_name(name) || name.ends_with("cookie"))
}

/// A word by itself.
fn one(word: &str, plain: &str, fetches: bool, asks_mysql: bool) -> String {
    if let Some(user) = plain.strip_prefix("--user=").filter(|user| user.contains(':')) {
        return word.replace(user, HIDDEN);
    }
    for (flag, is_its) in [("-u", fetches), ("-p", asks_mysql)] {
        let value = plain.strip_prefix(flag).filter(|value| !value.is_empty());
        if value.is_some_and(|value| is_its || flag == "-u" && value.contains(':')) {
            return format!("{flag}{HIDDEN}");
        }
    }
    let word = without_sign_in(word);
    // (a query has several)
    let parts: Vec<_> = word.split_inclusive(['?', '&']).map(value).collect();
    let word = parts.concat();
    if has_shape(&word) { HIDDEN.into() } else { word }
}
/// `https://me:secret@host`.
fn without_sign_in(word: &str) -> String {
    let Some((scheme, rest)) = word.split_once("://") else { return word.into() };
    let host = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let user = rest[..host].rfind('@').filter(|at| rest[..*at].contains(':'));
    user.map_or(word.into(), |at| format!("{scheme}://{HIDDEN}{}", &rest[at..]))
}
/// `API_TOKEN=…` or `"password":"…"`.
fn value(part: &str) -> String {
    let end = part.len() - usize::from(part.ends_with(['?', '&']));
    let at = part[..end].find(['=', ':']).filter(|at| at + 1 < end && is_name(&part[..*at].to_ascii_lowercase()));
    at.map_or(part.into(), |at| format!("{}{HIDDEN}{}", &part[..=at], &part[end..]))
}
fn has_shape(word: &str) -> bool {
    let run = |text: &str, more: &[u8]| text.bytes().take_while(|b| b.is_ascii_alphanumeric() || more.contains(b)).count();
    let begins = |at: usize| !word[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
    let is_token = SHAPES.iter().any(|(shape, least)| word.match_indices(shape).any(|(at, _)| begins(at) && run(&word[at + shape.len()..], b"_-") >= *least));
    is_token || word.match_indices("eyJ").any(|(at, _)| begins(at) && run(&word[at..], b"_-") >= 20 && word[at..].contains('.'))
}
