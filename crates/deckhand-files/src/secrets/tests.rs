//! Secrets in a text: every one that v1 knew, those that only one of its lists knew, and what is none. All of them are made up,
//! and put together from pieces, so that nobody who searches this repository for secrets finds one.

use super::{
    Begins::{self, Cut, There},
    Found,
    Kind::{self, Jwt, Plain, PrivateKey},
    Lines, found, last_lines, plain,
};
use proptest::{prelude::*, sample::select, strategy::Union};
use std::{fs, ops::Range, path::Path, time::Duration};

const BEGIN: &str = concat!("-----BEGIN RSA ", "PRIVATE KEY-----");
const END: &str = concat!("-----END RSA ", "PRIVATE KEY-----");
const JWT: &str = concat!("eyJ", "hbGciOiJIUzI1NiJ9.", "eyJ", "zdWIiOiIxMjM0NTY3ODkwIn0.", "abcdefghijklmnop");
const GITHUB: &str = concat!("ghp_", "abcdefghijklmnopqrstuvwxyz0123456789AB");
const LONG: &str = "abcdefghijklmnopqrstuvwxyz0123456789abcdef";

/// Exactly this is found in it, and nothing else.
fn finds(before: &str, secret: &str, after: &str, kind: Kind) {
    let text = format!("{before}{secret}{after}");
    let wanted = Found { at: before.len()..before.len() + secret.len(), kind };
    assert_eq!(found(&text), [wanted], "{text:?}");
}

// ---- v1's cases, by the test that had them

/// Before it, the secret, after it.
type Case = (&'static str, &'static str, &'static str);

/// `jobs_redaction`, with the prefix that each shape had there.
const JOBS: &[Case] = &[
    ("found ", concat!("sk-", "ant-api03-", "ABCDEFGHIJKLMNOPQRSTUVWX"), " in the log"),
    ("found ", GITHUB, " in the log"),
    ("found ", concat!("AKIA", "ABCDEFGHIJKLMNOP"), " in the log"),
    ("found ", concat!("xox", "b-1234567890-abcdef"), " in the log"),
    ("found ", concat!("AIza", "SyA-abcdefghijklmnopqrstuvwxyz01234"), " in the log"),
    ("db at postgres://admin:", "hunter2secret", "@db.local/x"),
    ("set API_KEY=", "abcdef1234567890xyz", " now"),
    ("AUTHORIZATION: Basic ", "example", ""),
    ("", concat!("github_pat_", "abcdefghijklmnopqrstuvwxyz0123456789abcdef"), ""),
    ("", concat!("sk_live_", "abcdefghijklmnopqrstuvwxyz0123456789abcdef"), ""),
    ("", concat!("sk_test_", "abcdefghijklmnopqrstuvwxyz0123456789abcdef"), ""),
    ("", concat!("rk_live_", "abcdefghijklmnopqrstuvwxyz0123456789abcdef"), ""),
    ("", concat!("glpat-", "abcdefghijklmnopqrstuvwxyz0123456789abcdef"), ""),
    ("", concat!("hf_", "abcdefghijklmnopqrstuvwxyz0123456789abcdef"), ""),
    ("", concat!("npm_", "abcdefghijklmnopqrstuvwxyz0123456789abcdef"), ""),
    ("BeArEr ", LONG, ""),
    ("--token ", "value", ""),
    ("MYSQL -p", "value", ""),
    ("mariadb -p", "value", ""),
    ("sshpass -p", "value", ""),
    ("REDIS-CLI -a ", "value", ""),
    ("CURL --user ", "a:b", ""),
    ("db_pass=", "value", ""),
    ("PassWd='", "value", "'"),
    ("Secret: ", LONG, ""),
    ("TOKEN: ", LONG, ""),
    ("api-key: ", LONG, ""),
    ("Auth: ", LONG, ""),
];

/// `memory_pr2_expanded_redaction_and_json_unescaping`
const MEMORY: &[Case] = &[
    ("Authorization: Bearer ", "opaqueTokenAbcdef1234567890", ""),
    ("authorization: Basic ", "dXNlcjpwYXNzMTIz", ""),
    ("Authorization: Token ", "tok_998877665544", ""),
    ("header Bearer ", "eyAbCdEf0123456789._-+/=XYZ", ""),
    ("Authorization: Bearer ", JWT, ""),
    ("mysql --password ", "hunter2pw", ""),
    ("mysql --passwd=", "hunter2pw", ""),
    ("cli --token ", "t0k_abc123", ""),
    ("cli --api-key=", "k_987654", ""),
    ("cli --api_key ", "k_112233", ""),
    ("cli --secret=\"", "s3cr3tVal", "\""),
    ("cli --auth-token=", "at_xyz789", ""),
    ("cli --access-token ", "acc_456def", ""),
    ("cli --refresh-token=", "ref_789ghi", ""),
    ("found ", concat!("sk_live_", "51AbCdEfGhIjKlMnOpQrStUv"), " here"),
    ("found ", concat!("sk_test_", "51ZzYyXxWwVvUuTtSsRrQqPp"), " here"),
    ("found ", concat!("rk_live_", "99AaBbCcDdEeFfGgHhIiJjKk"), " here"),
    ("found ", concat!("glpat-", "AbCdEfGhIj0123456789_-XY"), " here"),
    ("found ", concat!("hf_", "AbCdEfGhIjKlMnOpQrStUvWxYz"), " here"),
    ("found ", concat!("npm_", "0123456789AbCdEfGhIjKlMnOp"), " here"),
    ("DB_PASS=", "short7", ""),
    ("DB_PASSWORD=", "pw_9988", ""),
    ("STRIPE_KEY=", "liveval99", ""),
    ("OPENAI_API_KEY=", "oai_secret1", ""),
    ("ANTHROPIC_API_KEY=", "ant_secret2", ""),
    ("AWS_SECRET_ACCESS_KEY=", "aws_sec3", ""),
    ("PRIVATE_KEY=", "priv_sec4", ""),
    ("CLIENT_SECRET=", "cli_sec5", ""),
];

/// `memory_pr2_short_db_sql_cli_secret_redaction`
const COMMANDS: &[Case] = &[
    ("PGPASSWORD=", "hunter2", " psql -h db.local -U app -c \"SELECT 1\""),
    ("MYSQL_PWD=", "abc", " mysql -u root -e \"SHOW TABLES\""),
    ("REDISCLI_AUTH=", "r3d1s", " redis-cli ping"),
    ("mysql -uroot -p", "hunter2", " -e \"SHOW TABLES\""),
    ("mariadb -u root -p ", "s3cr3t", " -e \"SHOW TABLES\""),
    ("sshpass -p ", "shortpw", " ssh deploy@host \"git status\""),
    ("redis-cli -a ", "radpass", " ping"),
    ("curl -u ", "admin:pass123", " https://api.example.com/v1"),
    ("curl --user=", "admin:pass456", " https://api.example.com/v1"),
    ("psql postgres://app:", "hunter2", "@db.internal/prod -c \"SELECT 1\""),
    ("sqlite3 app.db \"UPDATE users SET password='", "Passw0rd!", "' WHERE id=1\""),
];

/// `hook_tool_error_recall` of the CLI
const HOOKS: &[Case] = &[
    ("curl -H 'Authorization: Bearer ", "raw_bearer_secret_98765", "' ./build.sh"),
    ("curl -H \"Authorization: Bearer ", "bare_tok_987654321", "\" https://api.example.com"),
    ("curl -H \"Authorization: ", "token123secret", "\" https://api.example.com"),
    ("curl -H \"X-Api-Key: ", "abc123def", "\" https://api.example.com"),
    ("curl -H \"Cookie: ", "sid_secret_99", "\" https://api.example.com"),
    ("curl -u ", "admin:hunter2", " https://api.example.com"),
    ("curl -u", "admin:hunter2", " https://api.example.com"),
    ("curl --user ", "admin:hunter2", " https://api.example.com"),
    ("mysql -u root -p", "MySuperSecret123", " mydb"),
    ("psql postgres://admin:", "s3cr3tp4ss", "@db.internal:5432/prod"),
    ("curl https://api.example.com/v1?k=", concat!("sk-", "ant-api03-", "abcdefgh12345678"), ""),
    ("curl https://api.example.com/v1/", concat!("ghp_", "test1234567890abcdef1234567890"), "/repos"),
    ("aws s3 ls https://s3.example.com/?id=", concat!("AKIA", "ABCDEFGHIJKLMNOP"), ""),
];

/// What Pi's extension had: `text: redact, clip before cut, …`, `shell regex safety, …`, `memory extension: …`. And those of
/// `events_prompt_preview_redaction_and_truncation` that a text of any kind can be asked for.
const PI: &[Case] = &[
    ("t ", GITHUB, ""),
    ("password=", "supersecretvalue123", ""),
    ("python train.py --token ", "abcdef12345", ""),
    ("curl -H \"Authorization: Bearer ", GITHUB, "\" https://example.com/p"),
    ("curl -H 'Authorization: Bearer ", concat!("ghp_", "test1234567890abcdef1234567890"), "' ~/proj/build.sh"),
    ("Second line with secret ", concat!("sk-", "1234567890abcdef"), ""),
    ("password: ", "my-secret-password", ""),
    ("token ", concat!("ghp_", "1234567890abcdefghijklmnop"), ""),
    ("Authorization: Bearer ", "abc123def456", ""),
    ("login --password ", "hunter2", " now"),
];

/// What none of v1's lists hides, and what one of them did although it is no secret.
const NONE: &[&str] = &[
    // jobs_redaction, memory_pr2_…, hook_tool_error_recall
    "3 PRs wait on you (oldest: pi-kit#9)",
    "Bearer of good news arrived today",
    "The bearer token specification uses RFC 6750",
    "Run ./build.sh test --verbose to inspect failures",
    "password = true",
    "mysql -p -e \"SHOW TABLES\"",
    "mkdir -p build/out && odin test tools/deckhand-cli task-update",
    // a port
    "http://localhost:5173/@vite/client and https://example.com:443/a?b=@c",
    // the next line is another variable's
    "OPENAI_API_KEY=\nDB_HOST=localhost_of_mine\npassword=\nsome_other_name=1",
    "token:\n  some_long_name: 5\npassword:\n  another_long_name: x",
    // code
    "let token = self.tokens.next_token(&all); let secret: SuccessorSecret::Of = make_the_secret();",
    "error: unexpected token: `}`, expected token: identifier",
    "max_tokens=4096, tokens: 123456789012",
    // the name of a value, and no value
    "curl -H \"Authorization: Bearer $TOKEN\" -u \"$USER:$PASSWORD\" --token ${TOKEN} --password <password> --secret --other",
    "API_TOKEN=$(cat token.txt)",
    "mysql -p --host=db.local, --token --name=x",
    "docker run --user 1000:1000 -u 1000:1000 alpine",
    // only words about keys
    concat!("A key begins with -----BEGIN ", "PRIVATE KEY----- and a certificate doesn't.\nIt ends with -----END ", "PUBLIC KEY-----, or so."),
    concat!("The line -----END ", "PRIVATE KEY----- ends it."),
    "",
];

#[test]
fn each_case_of_v1_is_found_and_nothing_else() {
    for (list, name) in [(JOBS, "jobs"), (MEMORY, "memory"), (COMMANDS, "commands"), (HOOKS, "hooks"), (PI, "pi")] {
        println!("{name}: {} cases", list.len());
        list.iter().for_each(|(before, secret, after)| finds(before, secret, after, Plain));
    }
    finds("found ", JWT, " in the log", Jwt);
    finds("Bearer ", concat!("eyJ", "hbGciOiJIUzI1NiJ9.payload.sig"), "", Jwt); // (events_prompt_preview_…)
    finds("k:\n", &format!("{BEGIN}\nMIIabc\n{END}"), "\nend", PrivateKey);
    // three on one line
    let line = "cli --password pass_one --token tok_two --api-key key_three run";
    let all: Vec<_> = found(line).into_iter().map(|it| &line[it.at]).collect();
    assert_eq!(all, ["pass_one", "tok_two", "key_three"]);
}

#[test]
fn what_is_no_secret_isnt_found() {
    for text in NONE {
        assert_eq!(found(text), [], "{text:?}");
    }
}

/// What only one of the lists knew, or none of them although it is the same secret in another dress.
#[test]
fn where_v1s_lists_differ_the_one_that_hides_more_counts() {
    let cases: &[Case] = &[
        // no user in the address; an @ and a / in a password that nobody encoded
        ("redis://:", "hunter2", "@cache.local:6379/0"),
        ("postgres://me:", "p@ss@word", "@db.local/x"),
        ("postgres://me:", "pa/ss?word", "@db.local/x"),
        ("postgres://me:", "123456", "@db.local/x"),
        // short ones in an address
        ("https://a.example/x?page=2&api_key=", "abc", "&y=1"),
        ("https://a.example/x#access_token=", "abc", ""),
        // any variable in capitals
        ("MY_SERVICE_TOKEN=", "abc", " run"),
        ("export GITHUB_TOKEN='", "a b c", "'"),
        // short ones after a name
        ("password: ", "hunter2", ""),
        ("password=", "hunter", " user=me"),
        ("password=", "P@ss!w0rd%", ""),
        ("secret: ", "ab12cd34", ""),
        ("private_key: ", "abcdefghijkl", ""),
        ("{\"user\":\"me\",\"password\":\"", "correct horse", "\"}"),
        ("{\"client_secret\": \"", "abc", "\"}"),
        ("'password' => '", "it''s", "', 'x' => 1"),
        // a value in quotes is one value
        ("--password \"", "two words", "\" next"),
        ("--password \"", "a \\\"b\\\" c", "\" next"),
        // the arguments of a program as a list
        ("Command '['mysql', '--password', '", "hunter", "', 'db']' failed"),
        ("Command '['mysql', '-uroot', '-p", "hunter", "', 'db']' failed"),
        // a command over several lines
        ("curl https://a.example \\\n  -u ", "me:hunter", " \\\n  -v"),
        ("curl https://a.example --token \\\n  ", "hunter", ""),
        ("curl -sSu ", "me:hunter", " https://a.example"),
        ("wget --user=", "me", " https://a.example"),
        ("http --user ", "me:hunter", " a.example"),
        ("mysqldump -uroot -p", "hunter", " db > x.sql"),
        // the first of two, too
        ("mysql -p", "hunter", " db # ssh -p"),
        // what looks like a flag, where none can be
        ("--token=", "-a1", ""),
        ("password: ", "-hunter2", ""),
        ("password: ", "$AB12CD34", ""),
        ("Bearer ", "-Abcdefghijk_lmno", ""),
        ("--token '", "--abc", "'"),
        // cookies are all of the line
        ("> Cookie: ", "a=b; c=d", "\n> Accept: */*"),
        ("< set-cookie: ", "sid=abc; Path=/", "; HttpOnly"),
        ("proxy-authorization: basic ", "bWU6aHVudGVy", ""),
        ("{\"Authorization\": \"Bearer ", "abc", "\"}"),
        // shorter ones of a kind, which a cut may have left
        ("", concat!("ghs_", "abcd1234"), " x"),
        ("a_", concat!("ghp_", "abcd1234"), " x"),
        ("{\"x\":\"one\\n", GITHUB, "\"}"),
        ("rk ", concat!("rk_test_", "abc"), ""),
        ("across a line: Authorization: Bearer\n  ", "abcdefgh", ""),
        ("password:\n  ", "abcdefghijkl", "\n"),
        // other letters
        ("пароль --password ", "пароль1", " 雪"),
    ];
    cases.iter().for_each(|(before, secret, after)| finds(before, secret, after, Plain));
    finds("PGP: ", concat!("-----BEGIN PGP ", "PRIVATE KEY BLOCK-----\nabc\n-----END PGP ", "PRIVATE KEY BLOCK-----"), ".", PrivateKey);
}

#[test]
fn a_secret_within_another_is_one() {
    finds("postgres://me:", &format!("{GITHUB}/x"), "@db.local/x", Plain);
    finds("TOKEN=", &format!("{GITHUB}.{JWT}!"), " x", Plain);
    // what begins at the same place is what says more, but in a header, as v1 had it
    finds("--token ", JWT, " x", Jwt);
    finds("Bearer ", JWT, " x", Jwt);
    finds("Authorization: Bearer ", JWT, " x", Plain);
    // after a flag it is all of the word
    finds("--token ", "postgres://me:a,b@db.local/x", " x", Plain);
    // what stands where a value would is the name of the next
    finds("--password --token ", "abc", " x", Plain);
    finds("token: some_secret: ", "abcdefghijkl", "", Plain);
    // two next to each other stay two
    let text = format!("{GITHUB} {JWT}");
    assert_eq!(found(&text).iter().map(|it| it.kind).collect::<Vec<_>>(), [Plain, Jwt]);
}

/// A command as JSON has it, with its quotes and line ends written out.
#[test]
fn a_text_in_quotes_is_looked_into() {
    let text = format!(r#"{{"command":"curl -H \"Authorization: Bearer escapedTok12\" -u \"me:x y\" && echo \"{BEGIN}\nMIIsecretBody999\n{END}\""}}"#);
    let all: Vec<_> = found(&text).into_iter().map(|it| (&text[it.at], it.kind)).collect();
    let key = format!(r"{BEGIN}\nMIIsecretBody999\n{END}");
    assert_eq!(all, [("escapedTok12", Plain), ("me:x y", Plain), (key.as_str(), PrivateKey)]);
}

// ---- keys

#[test]
fn a_key_without_one_of_its_marks_is_as_long_as_it_looks_like_one() {
    let body = format!("{}\n{}\nabcd==", LONG.repeat(2), LONG.repeat(2));
    finds("start\n", &format!("{BEGIN}\n{body}"), "", PrivateKey);
    finds("start\n", &format!("{BEGIN}\n{body}"), "\n\nand this is another line\n", PrivateKey);
    finds("start\n", &format!("{BEGIN}\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,00\n\n{body}"), "\n$ ls -l", PrivateKey);
    finds("", &format!("{body}\n{END}"), "\ndone", PrivateKey);
    finds("this is another line\n", &format!("{body}\n{END}"), "\ndone", PrivateKey);
    // each line with a time before it
    finds("", &format!("{BEGIN}\n12:00 | {LONG}\n12:00 | {LONG}"), "\n12:01 | up and running", PrivateKey);
    // a word about keys before a whole one
    finds(&format!("It begins with {BEGIN} as always.\n"), &format!("{BEGIN}\n{body}\n{END}"), "\n", PrivateKey);
}

// ---- terminals

#[test]
fn a_text_is_plain_as_a_terminal_shows_it() {
    let cases = [
        // v1: clip
        ("\x1b[31mred\x1b[0m", "red"),
        ("10%\r50%\r100%", "100%"),
        // a set of characters (`tput sgr0`), a title, a link, one byte for the two that begin an escape
        ("a\x1b(B\x1b[mb\x1b=c\x1b7d", "abcd"),
        ("\x1b]0;a title\x07x\x1b]8;;https://a.example\x1b\\link\x1b]8;;\x1b\\", "xlink"),
        ("a\u{9b}31mb\u{9d}0;title\u{9c}c", "abc"),
        // what never ends takes no other line with it
        ("a\x1b]0;title\nb\x1b[31\nc\x1b", "a\nb\nc"),
        ("a\0b\x08c\x7fd\te", "abcd\te"),
        // lines that end with both, and one that a program wiped
        ("one\r\ntwo\r\r\n\r\nthree\r", "one\ntwo\n\nthree"),
        ("Password: hunter2\r                 \r\nok", "                 \nok"),
        ("雪\x1b[1m雪", "雪雪"),
    ];
    for (text, shown) in cases {
        assert_eq!(plain(text), shown, "{text:?}");
    }
    assert!(matches!(plain("nothing to do\n"), std::borrow::Cow::Borrowed(_)));
}

// ---- the end of a text

fn shown(text: &str, lines: usize, bytes: usize) -> String {
    last_lines(text, There, lines, bytes).text
}

/// The spaces at a line's end go, but not those that are a secret's.
#[test]
fn a_secret_that_ends_with_a_space_stays_one() {
    let all = last_lines("PASSWORD=\"hunter2  \nlast ", There, 9, 100);
    assert_eq!(masked_lines(&all), "PASSWORD=\"*********\nlast");
}

#[test]
fn the_last_lines_are_whole_and_say_something() {
    assert_eq!(shown("a\n\nb\nc\n\n", 2, 100), "b\nc"); // v1: lastLines
    assert_eq!(shown("a\n  \nb  \n\tc\r\n", 9, 100), "a\nb\n\tc");
    assert_eq!(shown("\x1b[1mone\x1b[0m\n10%\r100%\n", 9, 100), "one\n100%");
    assert_eq!(shown("one\ntwo\nthree", 9, 9), "two\nthree");
    assert_eq!(shown("one\ntwo\nthree", 9, 8), "three");
    // the end of one that is too long, but no part of a character
    assert_eq!(shown("one\nthree", 9, 3), "ree");
    assert_eq!(shown("雪雪", 9, 4), "雪");
    for (text, lines, bytes) in [("a", 0, 9), ("a", 9, 0), ("", 9, 9), ("\n \n", 9, 9)] {
        assert_eq!(last_lines(text, There, lines, bytes), Default::default());
    }
}

/// A key is one line of them, wherever it was cut.
#[test]
fn a_secret_is_in_the_last_lines_whole_or_not_at_all() {
    let key = format!("{BEGIN}\n{LONG}\n\n{LONG}\n{END}");
    let text = format!("start\n{key}\ndone");
    let all = last_lines(&text, There, 2, 1000);
    assert_eq!((all.text.as_str(), all.found), (&text["start\n".len()..], vec![Found { at: 0..key.len(), kind: PrivateKey }]));
    assert_eq!(shown(&text, 2, key.len() + 4), "done");
    // the end of a long line begins after the secret that the cut would go through
    let text = format!("x --token {LONG} and more");
    assert_eq!(shown(&text, 1, 20), " and more");
    assert_eq!(shown(&format!("x --token {LONG}"), 1, 20), "");
}

/// What is secret in a text becomes `*`, or `#` for each second one, and nothing gets shorter by it.
fn masked(text: &str, secrets: impl IntoIterator<Item = Range<usize>>) -> String {
    let mut out = text.as_bytes().to_vec();
    secrets.into_iter().zip([b'*', b'#'].into_iter().cycle()).for_each(|(at, sign)| out[at].fill(sign));
    String::from_utf8(out).unwrap()
}

fn masked_lines(all: &Lines) -> String {
    masked(&all.text, all.found.iter().map(|it| it.at.clone())).replace('#', "*")
}

/// The last lines, by somebody who has time: of a text in which every secret is `*` or `#` already.
fn slow(masked: &str, lines: usize, bytes: usize) -> String {
    let all: Vec<_> = masked.split('\n').map(str::trim_ascii_end).filter(|line| !line.trim().is_empty()).collect();
    let fits = |from: &usize| all[*from..].join("\n").len() <= bytes;
    let from = (all.len().saturating_sub(lines)..all.len()).find(fits).unwrap_or(all.len());
    let out = match all.last() {
        Some(last) if from == all.len() && lines > 0 => {
            let at = last.ceil_char_boundary(last.len().saturating_sub(bytes));
            let within = ['*', '#'].into_iter().find(|sign| last[..at].ends_with(*sign) && last[at..].starts_with(*sign));
            within.map_or(&last[at..], |sign| last[at..].trim_start_matches(sign)).to_owned()
        }
        _ => all[from..].join("\n"),
    };
    out.replace('#', "*")
}

/// Whatever is cut off before: nothing of a secret is left, and of the rest only what stands next to the cut is missing.
#[test]
fn no_cut_leaves_a_part_of_a_secret() {
    let key = format!("{BEGIN}\n{LONG}\n{LONG}\nab==\n{END}");
    let cases = [
        ("x --token ", LONG, " and more"),
        ("password:\n", "hunter2hunter3", ""),
        ("password:\n\n \n", "hunter2hunter3", ""),
        ("Authorization: Bearer\n ", LONG, ""),
        ("x '--password',\n '", "hunter2", "', 'db'"),
        ("curl https://a.example \\\n -v \\\n -u ", "me:hunter2", " \\\n -s"),
        ("PGPASSWORD='", "correct horse\nbattery staple\nand a third", "' psql"),
        ("x='a' PGPASSWORD=\"", "correct horse\nbattery staple\nand a third", "\" psql -c 'x y'"),
        ("password: |\n  ", "correct horse\n  battery staple\n  and a third", ""),
        ("", GITHUB, " it's"),
        ("", JWT, ""),
        ("", &key, ""),
    ];
    for (before, secret, after) in cases {
        let head = format!("first line\n{before}");
        let text = format!("{head}{secret}{after}\nyet another line\nand the last one\nof all");
        let whole = masked(&text, [head.len()..head.len() + secret.len()]);
        assert_eq!(masked_lines(&last_lines(&text, There, 100, 1000)), slow(&whole, 100, 1000), "{before:?}");
        for cut in 1..text.len() {
            let all = masked_lines(&last_lines(&text[cut..], Cut, 100, 1000));
            assert!(slow(&whole, 100, 1000).ends_with(&all), "{before:?} cut at {cut}: {all:?}");
            assert!(all.is_empty() || whole.as_bytes()[..whole.len() - all.len()].ends_with(b"\n") || all.starts_with(after), "{before:?} cut at {cut}: {all:?}");
            assert!(cut > head.len() + secret.len() || all.ends_with("and the last one\nof all"), "{before:?} cut at {cut}: {all:?}");
        }
    }
}

/// Only what may belong to the secret goes with the cut.
#[test]
fn a_cut_takes_no_more_than_it_must() {
    let of = |text: &str| last_lines(text, Cut, 100, 1000).text;
    assert_eq!(of("half of a line\nsecond\nthird"), "second\nthird");
    assert_eq!(of("half of a line\ndon't\nthird"), "don't\nthird");
    // the line after a name, lines that go on, and those that stand further in
    assert_eq!(of("word:\nsecond\nthird"), "third");
    assert_eq!(of("half of \\\nsecond \\\nthird\nfourth"), "fourth");
    assert_eq!(of("half of a line\n  second\n  third\nfourth"), "fourth");
    let long = format!("half of a line\n{}end", "  a block of so many bytes\n".repeat(200));
    assert_eq!(last_lines(&long, Cut, 1000, 100_000).text.lines().count(), 201 - (4_usize << 10).div_ceil(27));
    // a quote that nobody opened
    assert_eq!(of("half of a line\nsecond\" x\nthird"), "third");
    // a key's end
    assert_eq!(of(&format!("half of a line\nsecond\n{LONG}\n{END}\nthird")), "third");
    assert_eq!(of("no line ends here"), "");
}

/// However long it is, nobody looks at a part of it.
#[test]
fn a_long_secret_is_one_too() {
    let long = "ab1/".repeat(20_000);
    for (before, after) in [("TOKEN=", " x"), ("--password '", "' x"), ("{\"token\":\"", "\"}"), ("postgres://me:", "@db x"), ("Cookie: a=", "; b=c")] {
        let text = format!("{before}{long}{after}\nlast");
        assert_eq!(shown(&text, 1, 1000), "last");
        assert!(!left(&last_lines(&text, There, 2, 100_000)).contains("ab1/"), "{before:?}");
        for bytes in [1, 5, 32, 70_000] {
            assert!(!left(&last_lines(&text[..text.len() - "\nlast".len()], There, 1, bytes)).contains("b1/"), "{before:?}, {bytes}");
        }
    }
    let long = "word ".repeat(40_000);
    assert_eq!(shown(&format!("{long}\ndone"), 1, 10), "done");
    assert_eq!(shown(&long, 1, 9), "word word");
    assert_eq!(shown(&format!("{}100%", "50%\r".repeat(40_000)), 9, 99), "100%");
}

/// Whoever prints it for a developer shows no secret.
#[test]
fn what_is_shown_for_developers_is_only_places() {
    let all = last_lines("--token hunter2 x", There, 1, 100);
    assert_eq!(format!("{all:?}"), "17 bytes with [Found { at: 8..15, kind: Plain }]");
}

/// The text without what was found in it.
fn left(all: &Lines) -> String {
    let mut out = String::new();
    let mut at = 0;
    for it in &all.found {
        out += &all.text[at..it.at.start];
        out.push('\n');
        at = it.at.end;
    }
    out + &all.text[at..]
}

// ---- any text

/// What stands before a secret, the secret, and what stands after it.
fn a_secret() -> impl Strategy<Value = (String, String, String, Kind)> {
    const BARE: &str = "[A-Za-z0-9][A-Za-z0-9_.!@#%^*+/=~-]{4,30}[0-9]";
    const QUOTED: &str = "[a-z][A-Za-z0-9 ,;&|()<>/@:-]{3,30}[0-9]";
    let plain = [
        ("", r"gh[pousr]_[A-Za-z0-9]{36}", ""),
        ("", r"github_pat_[A-Za-z0-9_]{60}", ""),
        ("", r"sk-(ant-api03-|proj-)?[A-Za-z0-9_-]{20,60}", ""),
        ("", r"[rs]k_(live|test)_[A-Za-z0-9]{24}", ""),
        ("", r"AKIA[A-Z0-9]{16}", ""),
        ("", r"AIza[A-Za-z0-9_-]{35}", ""),
        ("", r"xox[abprs]-[0-9]{10}-[A-Za-z0-9]{10,24}", ""),
        ("", r"glpat-[A-Za-z0-9_-]{20}", ""),
        ("", r"(hf|npm)_[A-Za-z0-9]{36}", ""),
        ("Authorization: Bearer ", BARE, ""),
        ("authorization:\n\tBasic ", BARE, ""),
        ("Bearer ", "[A-Za-z0-9._+/=-]{16,60}", ""),
        ("-H 'X-Api-Key: ", BARE, "'"),
        ("Cookie: ", "[a-z]{3}=[A-Za-z0-9]{8}; [a-z]{3}=[A-Za-z0-9]{8}", ""),
        ("--password ", BARE, ""),
        ("--token=", BARE, ""),
        ("--secret '", QUOTED, "'"),
        ("--api-key \\\n  ", BARE, " \\\n"),
        ("PGPASSWORD=", BARE, " psql"),
        ("export SOME_SECRET=\"", QUOTED, "\""),
        ("postgres://me:", "[A-Za-z][A-Za-z0-9/!$*+]{4,20}", "@db.local/x"),
        ("https://a.example/b?c=1&token=", "[A-Za-z0-9%.-]{4,30}[0-9]", "&d=2"),
        ("mysql -uroot -p", BARE, " db"),
        ("redis-cli -h x -a ", BARE, " ping"),
        ("curl -u ", "me:[A-Za-z0-9!$*+/]{4,20}", " https://a.example"),
        ("{\"password\": \"", QUOTED, "\"}"),
        ("password: ", "[A-Za-z0-9!@#$%^*]{8,20}[0-9]", ""),
        ("password:\n  ", "[A-Za-z0-9!@#$%^*]{8,20}[0-9]", ""),
        ("token: ", "[A-Za-z0-9_+/-]{12,40}[0-9]", ""),
        // over some lines
        ("TOKEN='", "[a-z]{1,9}( [a-z]{1,9}){0,2}\n([a-z ]{0,9}\n){0,3}[a-z ]{1,9}[0-9]", "' cmd"),
        ("cmd --password=\"", "[a-z]{1,9}\n[a-z ]{0,9}[0-9]", "\""),
        ("password: |\n  ", "[a-z0-9]{3,9}(\n  [a-z0-9]{1,9} [a-z0-9]{1,9}){1,4}", ""),
        ("curl -s \\\n -v \\\n -u ", "me:[A-Za-z0-9!$*+/]{4,20}", " \\\n -L"),
        ("cmd '--token',\n  '", "[a-z0-9]{3,9}", "', 'x'"),
    ];
    let plain = plain.into_iter().map(|(before, secret, after)| {
        let secret = proptest::string::string_regex(secret).unwrap();
        secret.prop_map(move |secret| (before.to_owned(), secret, after.to_owned(), Plain)).boxed()
    });
    let jwt = "eyJ[A-Za-z0-9_-]{17,40}\\.eyJ[A-Za-z0-9_-]{17,80}\\.[A-Za-z0-9_-]{43}".prop_map(|it| (String::new(), it, String::new(), Jwt));
    let key = prop::collection::vec("[A-Za-z0-9+/]{64}", 1..8).prop_map(|lines| (String::new(), format!("{BEGIN}\n{}\nab==\n{END}", lines.join("\n")), String::new(), PrivateKey));
    Union::new(plain.chain([jwt.boxed(), key.boxed()]))
}

/// Words that make no secret, over some lines.
fn words() -> impl Strategy<Value = String> {
    prop::collection::vec(("[bcdfgé雪]{1,8}", select(vec![" ", "\n", "\t", ", ", ". ", " (", ") ", "\n\n", " \"", "\" "])), 0..12)
        .prop_map(|all| all.into_iter().map(|(word, end)| word + end).collect())
}

/// Colours, a title, a link and a character that nobody sees.
const UNSEEN: [&str; 7] = ["\x1b[31m", "\x1b[0m", "\x1b[1;38;5;200m", "\x1b(B", "\x1b]0;title\x07", "\x1b]8;;https://a.example\x1b\\", "\0"];

proptest! {
    #![proptest_config(ProptestConfig { cases: 2048, failure_persistence: None, ..Default::default() })]

    #[test]
    fn a_secret_is_found_wherever_it_stands(parts in prop::collection::vec((words(), a_secret()), 1..4), end in words()) {
        let mut text = String::new();
        let mut wanted = vec![];
        for (words, (before, secret, after, kind)) in &parts {
            // (each on a line of its own: a command goes on to the end of its line)
            text += &format!("{}{before}", words.replace('"', ""));
            wanted.push(Found { at: text.len()..text.len() + secret.len(), kind: *kind });
            text += &format!("{secret}{after}\n");
        }
        text += &end;
        prop_assert_eq!(found(&text), wanted, "{:?}", text);
    }

    #[test]
    fn colours_hide_nothing(text in words(), (before, secret, after, _) in a_secret(), unseen in prop::collection::vec((any::<prop::sample::Index>(), select(UNSEEN.to_vec())), 0..20)) {
        let clean = format!("{text}{before}{secret}{after}\n{text}");
        let mut coloured: Vec<String> = clean.chars().map(String::from).collect();
        for (at, it) in unseen {
            let at = at.index(coloured.len());
            coloured[at].insert_str(0, it);
        }
        let coloured = coloured.concat();
        prop_assert_eq!(plain(&coloured), clean.as_str());
    }

    #[test]
    fn whatever_is_found_is_a_piece_of_the_text(text in anything()) {
        let all = found(&text);
        prop_assert!(all.iter().all(|it| !it.at.is_empty() && text.get(it.at.clone()).is_some()));
        prop_assert!(all.windows(2).all(|two| two[0].at.end <= two[1].at.start));
        let again = plain(&text).into_owned();
        prop_assert_eq!(plain(&again), again.as_str());
    }

    /// Whatever is written in a way that a shell, JSON or YAML has is read whole, and nothing around it.
    #[test]
    fn a_value_is_the_secret_whatever_is_in_it((before, value, after) in a_value()) {
        let text = format!("x\n{before}{value}{after}");
        let all = found(&text);
        let wanted = 2 + before.len()..2 + before.len() + value.len();
        // (it says the same without the quotes around it)
        let (from, to) = (all.first().map_or(0, |it| it.at.start), all.last().map_or(0, |it| it.at.end));
        prop_assert!(!all.is_empty() && from >= wanted.start && to <= wanted.end, "{:?} in {:?}", all, text);
        let rest = all.iter().fold(text.clone(), |text, it| masked(&text, [it.at.clone()]));
        let rest = rest[wanted].trim_matches(['*', '\'', '"', '\\']);
        prop_assert!(rest.is_empty(), "{:?} is left of {:?}", rest, text);
    }

    /// The generator knows where the secrets are: nobody asks `found`.
    #[test]
    fn the_end_of_a_text_has_nothing_of_a_secret(parts in prop::collection::vec((words(), a_secret()), 1..4), end in words(), lines in 0..9_usize, bytes in 0..300_usize, cut in any::<prop::sample::Index>()) {
        let mut text = String::new();
        let mut secrets = vec![];
        for (words, (before, secret, after, _)) in &parts {
            text += &format!("{}{before}", words.replace('"', ""));
            secrets.push(text.len()..text.len() + secret.len());
            text += &format!("{secret}{after}\n");
        }
        text += &end;
        let whole = masked(&text, secrets);
        prop_assert_eq!(masked_lines(&last_lines(&text, There, lines, bytes)), slow(&whole, lines, bytes), "{:?}", text);
        let cut = text.ceil_char_boundary(cut.index(text.len() + 1));
        let all = masked_lines(&last_lines(&text[cut..], Cut, 100, 100_000));
        prop_assert!(slow(&whole, 100, 100_000).ends_with(&all), "{:?} of {:?}", all, &text[cut..]);
    }

    /// Any text at all: the end of it says what the whole of it does.
    #[test]
    fn the_last_lines_are_those_of_the_whole_text(text in anything(), lines in 0..6_usize, bytes in 0..120_usize) {
        let whole = plain(&text);
        let whole = masked(&whole, found(&whole).into_iter().map(|it| it.at));
        let out = last_lines(&text, There, lines, bytes);
        prop_assert!(out.text.len() <= bytes);
        prop_assert_eq!(masked_lines(&out), slow(&whole, lines, bytes), "{:?}", text);
    }
}

/// A value as somebody wrote it, with what stands before it and after it.
fn a_value() -> impl Strategy<Value = (String, String, String)> {
    let piece = prop_oneof![
        "[A-Za-z0-9_.%+/@!?*~^-]{1,9}",
        // (after a letter, one before a space closes)
        "'[A-Za-z0-9(<{=$#-][A-Za-z0-9 ,;&|()<>{}=:$`\"\n\\\\#-]{0,12}[a-z]'",
        r#""[A-Za-z0-9(<{=$#-]([A-Za-z0-9 ,;&|()<>{}=:$'\n#-]|\\["\\$n]){0,12}""#,
        r"\\ [a-z0-9]{1,4}",
        r"\\\n[a-z0-9]{1,4}",
        // (`,name=` is the next one's)
        "[,;&|][a-z0-9]{1,9}[+/]",
        "[(\\[{<][a-z0-9]{0,4}[)\\]}>]",
    ];
    // (a sign, or a place to fill in, isn't the beginning of one)
    let shell = ("[A-Za-z0-9]{1,3}|'[a-z ]{1,9}[0-9]'|\"[a-z ]{1,9}[0-9]\"", prop::collection::vec(piece, 0..5), "[a-z0-9]{1,3}").prop_map(|(first, more, last)| first + &more.concat() + &last);
    let before = select(vec!["TOKEN=", "db_password=", "--password ", "--token=", "curl -sSu ", "mysql -h db -p", "sudo /usr/bin/redis-cli -a ", "$ docker login -u me -p "]);
    let after = select(vec![" next\n", "\n", "", " && x\n", "\t'a b'"]);
    let shell = (before, shell, after).prop_map(|(before, value, after)| (before.to_owned(), value, after.to_owned()));
    // the text within a text, up to three times
    let json = (any::<String>().prop_filter("one that is none", |it| it.len() > 8), 0..4_usize, select(vec!["token", "password", "clientSecret", "aws_secret_access_key"])).prop_map(
        |(value, depth, name)| {
            let within = |text: String| (0..depth).fold(text, |text, _| serde_json::to_string(&text).unwrap()[1..].strip_suffix('"').unwrap().to_owned());
            let value = serde_json::to_string(&value).unwrap();
            (within(format!("{{\"user\":\"me\",\"{name}\":")), within(value), within(",\"x\":[1,\"y\"]}".to_owned()))
        },
    );
    let yaml = ("[ ]{0,4}", prop::collection::vec("[a-z][!-~]{0,8}( [!-~]{1,9}){0,2}[0-9]", 1..5), select(vec!["|", ">-", "|2"])).prop_map(|(margin, lines, sign)| {
        let next = format!("\n{margin}  ");
        (format!("{margin}password: {sign}{next}"), lines.join(&next), format!("\n{margin}user: me\n"))
    });
    let address = ("[a-z]{0,8}", "[A-Za-z0-9'@:,;&=!$()*+.%_]{0,20}[a-z0-9]").prop_map(|(name, password)| (format!("postgres://{name}:"), password, "@db.local:5432/x?y=z".to_owned()));
    prop_oneof![shell, json, yaml, address]
}

/// Pieces of secrets and of what tells them, in any order.
fn anything() -> impl Strategy<Value = String> {
    #[rustfmt::skip]
    let pieces = [
        " ", " ", "\n", "\n", "\t", "\r", "\"", "'", "`", "\\", "\\\n", "\\n", "=", ":", ": ", "@", "/", "?", "&", ",", ";", ".", "-", "--", "(", "<", "$", "0", "7", "é", "雪", "abc", "hunter2",
        "password", "PASSWORD=", "token", "--token", "secret", "Authorization:", "Bearer", "Basic ", "Cookie: ", "X-Api-Key: ", "://", "mysql", " -p", "curl", " -u", "--user", "redis-cli", " -a ",
        "eyJ", "ghp_", "abcdefgh12345678", "sk-", "sk_live_", "AKIA", BEGIN, END, LONG, "\x1b", "\x1b[31m", "\x1b]", "\u{9b}", "\x07",
    ];
    prop::collection::vec(select(pieces.to_vec()), 0..24).prop_map(|all| all.concat())
}

// ---- ordinary texts

/// Nothing of these is one, and whoever reads them wants to see them.
#[test]
fn what_must_stay_stays() {
    let texts = [
        "commit d59b5cb65a89c3792d736f9e65b2b4518bfe5e07",
        "crates/deckhand-files/src/secrets/table.rs:12: token::regex",
        "token: Token::new(&self.random()),",
        "let secret = next_secret(all, 2);",
        "let token = Secret::new(random);",
        "Secret::from_hex(\"0f0f0f0f0f0f\"), Authorization::Allow, Cookie::parse(line)",
        "pub fn read(from: &Place, credentials: &Credentials, tokens: Vec<u8>)",
        "| token | password | auth |\n|---|---|---|\n| what it is | how long | who |",
        "docker run --user node:node alpine",
        "git -C /tmp/curl-src add -u src/lib.rs",
        "git -C /tmp/curl add -u src/lib.rs",
        ".sk-fading-circle .sk-circle-fade-dot { }",
        "The password: `[YOUR PASSWORD]`, or <the password>, or [API KEY]",
        "password=[YOUR PASSWORD] token=<my own token> secret=${{ secrets.X }} api_key={api_key}",
        "Basic HTTP authentication, a bearer token, Basic Auth and the basic idea",
        "println!(\"password: \"); x.starts_with(\"token=\") && \"Authorization: \".len() > 2",
        "git clone ssh://git@code.example/a/b && pip install git+https://git@code.example/a/b",
        "https://a.example/@me/post, http://[::1]:80/@x, me@a.example",
        "deckhand --print-token script DIR, --no-password here",
    ];
    for text in texts {
        assert_eq!(found(text).iter().map(|it| &text[it.at.clone()]).collect::<Vec<_>>(), [""; 0], "{text:?}");
    }
}

/// So many are there today, made up for tests almost all of them, and a tenth more may be. More than that says that ordinary
/// words are taken for secrets.
const IN_THE_REPOSITORY: usize = 84;

#[test]
fn few_are_found_in_ordinary_texts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    let mut files = vec![];
    texts(root, &mut files);
    // (its own tests are full of them)
    files.retain(|file| !file.starts_with(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/secrets")));
    assert!(files.len() > 500, "only {} texts", files.len());
    let mut all = vec![];
    for file in files {
        let name = file.strip_prefix(root).unwrap().to_str().unwrap().to_owned();
        let text = fs::read_to_string(&file).unwrap();
        for it in found(&text) {
            let first = text[..it.at.start].rfind('\n').map_or(0, |at| at + 1);
            let line = &text[first..text[it.at.end..].find('\n').map_or(text.len(), |at| it.at.end + at)];
            all.push(format!("{name}:{}: {}, {} bytes", text[..it.at.start].matches('\n').count() + 1, line.trim().chars().take(90).collect::<String>(), it.at.len()));
        }
    }
    println!("{} found", all.len());
    assert!(all.len() <= IN_THE_REPOSITORY + IN_THE_REPOSITORY / 10, "{} taken for a secret:\n{}", all.len(), all.join("\n"));
}

fn texts(folder: &Path, files: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let (path, name) = (entry.path(), entry.file_name());
        let name = name.to_str().unwrap();
        if entry.file_type().unwrap().is_dir() {
            if !name.starts_with('.') && !["target", "vendor", "node_modules", "build"].contains(&name) {
                texts(&path, files);
            }
        } else if name.ends_with(".md") || name.ends_with(".rs") {
            files.push(path);
        }
    }
}

// ---- time

/// What this thread has computed: on a busy machine it says the same.
fn cpu_time() -> Duration {
    rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime).try_into().unwrap()
}

/// The time for 1 MiB of this. A second and a third try, if the first took more than `limit`.
fn time_for(piece: &str, limit: Duration) -> Duration {
    let text = piece.repeat((1 << 20) / piece.len());
    let once = || {
        let start = cpu_time();
        let all = found(&plain(&text)).len();
        let time = cpu_time() - start;
        println!("{time:?} for {piece:?}, {all} found");
        time
    };
    let first = once();
    if first > limit { first.min(once()).min(once()) } else { first }
}

const LOG: &str = "2026-12-25T10:00:00Z INFO  deckhand_core::engine: turn 4711 took 12 µs, 3 views (https://a.example/x?y=1)\n   Compiling serde v1.0.230\n";

#[test]
fn an_ordinary_mebibyte_takes_no_time() {
    found(LOG); // (makes the patterns ready)
    let limit = Duration::from_millis(50);
    let time = time_for(LOG, limit);
    assert!(time <= limit, "{time:?}");
}

#[test]
fn no_text_of_a_mebibyte_takes_long() {
    #[rustfmt::skip]
    let hostile = [
        "a", "token", "token=", "password: ", "password:password:", "secret=\"", "--token ", "--token --token=", "curl ", "curl -u ", "curl ';", "mysql \"';", "mysql -p", "://", "://a:", "://a:b@", "://a:80/",
        "://a:b@c", "Bearer ", "Bearer aaaaaaaa ", "eyJ", "_eyJaaaaaaaaaa", "eyJaaaaaaaaaa.", "ghp_", "_ghp_aaaaaaa ", "sk-", "sk-a1", "-----BEGIN ", BEGIN, END, "Cookie: a=b; ", "Cookie:", "Authorization: ",
        "X-Token-", "?token", "&token=a", "\\\"", "\"\\", "'", "\\\n", "\n", " ", "\t-u", "\x1b[", "\x1b]", "\x1b[31ma", "\r", "a\r", "é", "$A", "--user ", " -ua:", "password='''", "A7", "=",
        "TOKEN='", "TOKEN=\"\n", "TOKEN='\n", "\"token\":\"", "\\\"token\\\":\\\"", "TOKEN=a'b", "TOKEN=$(", "token=<", "token: a,", "a,a,", "TOKEN=\\\n", "TOKEN=\\", "password: |\n", " password: |\n  a\n",
        "://a:b/", "://a:b/ ", "://a:$A@", "://a@", "'--password=", "\"--password=${A}", "docker run ", "kubectl create secret ", "/a/", "sudo ", "Bearer Basic ", "sk-aaaaaaaaaa ", "a;b=", "'a\\",
    ];
    found(LOG);
    let limit = Duration::from_millis(500);
    // (on lines of its own, and all on one)
    let pieces = hostile.into_iter().flat_map(|piece| [piece.to_owned(), format!("{piece}\n")]);
    let slow: Vec<_> = pieces.map(|piece| (time_for(&piece, limit), piece)).filter(|(time, _)| *time > limit).collect();
    assert!(slow.is_empty(), "{slow:?}");
}

// ---- what the first review found

/// There whatever comes is the secret, however short it is and whatever it looks like.
#[test]
fn after_a_flag_a_header_or_a_variable_no_look_decides() {
    let cases: &[Case] = &[
        ("token=", "abc", ""),
        ("Authorization: ", "abc", ""),
        ("Basic ", concat!("dT", "pw"), ""),
        ("Bearer ", concat!("ab", "c7"), ""),
        ("password = ", concat!("hunter", "(2)"), ""),
        ("TOKEN=", concat!("$", "ecret"), ""),
        ("{\"token\":\"", "abc", "\"}"),
        (r#"{"detail":"{\"token\":\""#, "abc", r#"\"}"}"#),
        ("token=", concat!("abcdefghijkl", ":123"), ""),
    ];
    cases.iter().for_each(|(before, secret, after)| finds(before, secret, after, Plain));
}

#[test]
fn a_value_is_read_to_its_end() {
    let cases: &[Case] = &[
        ("PGPASSWORD='", concat!("first", "\nsecond"), "' psql"),
        ("TOKEN=", concat!("first", "\\\nsecond"), ""),
        ("--password ", concat!("first", "\\ second"), " next"),
        ("password=", concat!("first", ",second"), " user=me"),
        ("Cookie: ", concat!("sid=\"", "abc123", "\""), "\nAccept: */*"),
        ("password: |\n  ", concat!("first", "\n  second"), "\nuser: me"),
        // (as a list, and as a change of a file is shown)
        ("- password: >-\n    ", concat!("first", "\n    second"), "\n- user: me"),
        ("+  password: |\n", concat!("+    first", "\n+\n+    second"), "\n+  user: me"),
    ];
    cases.iter().for_each(|(before, secret, after)| finds(before, secret, after, Plain));
}

#[test]
fn shorter_shapes_count_too() {
    finds("found ", concat!("sk-", "abc1234567"), " here", Plain);
    finds("found ", &format!("eyJ{}.", "a".repeat(20)), "", Jwt);
}

#[test]
fn an_address_is_read_to_its_last_at() {
    finds("postgres://app:", concat!("a@", "@b"), "@db", Plain);
    finds("postgres://app:", concat!("ab", "'cd"), "@db", Plain);
    let user = concat!("opaque", "Example7");
    let text = format!("origin https://{user}:x-oauth-basic@code.example/a/b (fetch)");
    let remaining = left(&last_lines(&text, There, 1, 1000));
    assert!(!remaining.contains(user) && remaining.contains("code.example/a/b"), "{remaining:?}");
}

#[test]
fn a_command_has_its_own_place_for_a_secret() {
    let cases: &[Case] = &[
        ("--user=", concat!("me:", "pass7"), ""),
        ("curl -U ", concat!("me:", "pass7"), " https://a.example"),
        ("cmd --token\n", "abc", "\n"),
        ("cmd --token Bearer ", "abc", ""),
        ("docker login -u me -p ", "abc", " registry.example"),
        ("aws configure set aws_secret_access_key ", "abc", ""),
        ("npm config set //registry.npmjs.org/:_authToken ", "abc", ""),
        ("kubectl create secret generic db --from-literal=pwd=", "abc", ""),
    ];
    cases.iter().for_each(|(before, secret, after)| finds(before, secret, after, Plain));
}

#[test]
fn a_key_is_whole_behind_what_a_log_writes() {
    for prefix in ["", "12:00 | "] {
        let text = format!("12:00 | {LONG}\n12:00 | abcd==\n{prefix}{END}\ndone");
        let remaining = left(&last_lines(&text, There, 20, 1000));
        assert!(!remaining.contains(LONG) && !remaining.contains("abcd==") && remaining.ends_with("done"), "{remaining:?}");
    }
}

#[test]
fn the_end_of_a_text_is_what_the_whole_of_it_says() {
    let value = "a".repeat(70_000);
    assert_eq!(shown(&format!("TOKEN={value}"), 1, 32), "");
    let text = format!("password:{}{}", " ".repeat(70_000), "hunter2");
    assert!(!left(&last_lines(&text, There, 1, 7)).contains("hunter2"));
    for end in ["", "\rinside"] {
        assert_eq!(shown(&format!("\x1b]0;{value}{end}\x07ok"), 1, 32), "ok");
    }
}

#[test]
fn a_folder_and_a_group_are_no_secrets() {
    for text in ["git -C /tmp/curl-src add -u src/lib.rs", "docker run --user node:node alpine"] {
        assert_eq!(found(text), [], "{text:?}");
    }
}
