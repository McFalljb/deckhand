//! Secrets in a text: every one that v1 knew, those that only one of its lists knew, and what is none. All of them are made up,
//! and put together from pieces, so that nobody who searches this repository for secrets finds one.

use super::{
    Begins::{Cut, There},
    Found,
    Kind::{self, Jwt, Plain, PrivateKey},
    found, hidden, hidden_in_a_prompt, last_lines, plain,
};
use proptest::{prelude::*, sample::select, strategy::Union};
use std::{borrow::Cow, fs, ops::Range, path::Path, time::Duration};

const BEGIN: &str = concat!("-----BEGIN RSA ", "PRIVATE KEY-----");
const END: &str = concat!("-----END RSA ", "PRIVATE KEY-----");
const JWT: &str = concat!("eyJ", "hbGciOiJIUzI1NiJ9.", "eyJ", "zdWIiOiIxMjM0NTY3ODkwIn0.", "abcdefghijklmnop");
const GITHUB: &str = concat!("ghp_", "abcdefghijklmnopqrstuvwxyz0123456789AB");
const LONG: &str = "abcdefghijklmnopqrstuvwxyz0123456789abcdef";

/// v1's words, in two parts: this repository is searched for what was hidden, too.
const PLAIN: &str = concat!("[REDA", "CTED]");
const WORDS: [&str; 3] = [PLAIN, concat!("[REDA", "CTED JWT]"), concat!("[REDA", "CTED PRIVATE KEY]")];

fn word(kind: Kind) -> &'static str {
    WORDS[[Plain, Jwt, PrivateKey].iter().position(|it| *it == kind).unwrap()]
}

/// Exactly this is found in it, and nothing else. A word stands for it, and is no secret itself.
fn finds(before: &str, secret: &str, after: &str, kind: Kind) {
    let text = format!("{before}{secret}{after}");
    let wanted = Found { at: before.len()..before.len() + secret.len(), kind };
    assert_eq!(found(&text), [wanted], "{text:?}");
    let without = format!("{before}{}{after}", word(kind));
    assert_eq!(hidden(&text), without);
    assert_eq!(hidden(&without), without, "hidden twice");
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
    "password: ? token=, --token ... x, PASSWORD=* Authorization: Basic",
    "API_TOKEN=$(cat token.txt) TOKEN=\"$(pass show it)\" PASSWORD=$(f $(g) x) secret=$(\n  cat x)",
    "mysql -p --host=db.local, --token --name=x",
    "docker run --user 1000:1000 -u 1000:1000 alpine",
    "set -x TOKEN; set password policy; machine login with password then",
    "usage: x <token> name1, <password></password> <secret>false</secret>",
    "openssl rsa -key a.pem -in b -passin env:SECRET -passout file:a.txt",
    // only words about keys
    concat!("A key begins with -----BEGIN ", "PRIVATE KEY----- and a certificate doesn't.\nIt ends with -----END ", "PUBLIC KEY-----, or so."),
    concat!("The line -----END ", "PRIVATE KEY----- ends it."),
    concat!(".env:TLS_KEY=-----BEGIN ", "PRIVATE KEY-----"),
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

/// All of them in one text: none takes anything of the next.
#[test]
fn v1s_cases_in_one_text_are_all_hidden() {
    let all: Vec<_> = [JOBS, MEMORY, COMMANDS, HOOKS, PI].concat();
    let text = all.iter().map(|(before, secret, after)| format!("{before}{secret}{after}")).collect::<Vec<_>>().join("\n雪 ");
    let without = all.iter().map(|(before, _, after)| format!("{before}{PLAIN}{after}")).collect::<Vec<_>>().join("\n雪 ");
    assert_eq!(hidden(&text), without);
}

/// Each case of v1's `events_prompt_preview_redaction_and_truncation`: what goes, and how it reads then.
#[test]
fn what_somebody_tells_in_words_is_hidden_in_a_prompt() {
    let cases: &[(&str, &str, &str)] = &[
        ("Use key ", concat!("sk-", "ant-api03-abcdefghijklmnopqrst"), " please"),
        ("API_KEY=", "supersecretvalue123", " check auth"),
        ("password: ", "my-secret-password", ""),
        ("token ", concat!("ghp_", "1234567890abcdefghijklmnop"), ""),
        ("Authorization: Bearer ", "abc123def456", ""),
        ("connect postgres://admin:", "s3cretpw", "@db:5432/app"),
        ("aws secret ", "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", ""),
        ("login --password ", "hunter2", " now"),
        ("my password is ", "hunter2", ""),
        ("[reset](https://app.example/reset?", "token=Ab3xYz", ")"),
        ("(postgres://db/app?", "password=hunter2", ")"),
        ("redis://h/0?", "password=short", ""),
        ("https://app.example/cb#", "access_token=xyz123", ""),
        // and what its rules say beside them
        ("the token is ", "missing", " here"),
        ("my \"password\" is = ", "swordfish", ", try it"),
        ("API key is bearer ", "swordfish", ""),
        ("password: ", "swordfish", " for ada"),
        ("Token ", "abc123", " works"),
        ("https://a.example/login?", "code=swordfish&state=1", " fails"),
        ("npm says ", concat!("npm_", "abcd1234"), ""),
        ("deploy with ", "0123456789abcdef01234567", " now"),
    ];
    for (before, secret, after) in cases {
        let without = format!("{before}{PLAIN}{after}");
        assert_eq!(hidden_in_a_prompt(&format!("{before}{secret}{after}")), without);
        assert_eq!(hidden_in_a_prompt(&without), without, "hidden twice");
    }
    assert_eq!(hidden_in_a_prompt(concat!("Bearer eyJ", "hbGciOiJIUzI1NiJ9.payload.sig")), format!("Bearer {}", word(Jwt)));
    for stays in [
        "Fix the sidebar sort bug",
        "Edit src/core/events.odin please",
        "fix(auth): refresh the token first",
        "Session: restore the tabs of 2 windows",
        "Basic auth, a token bucket and the key bindings",
        "See https://a.example/docs#install and /Users/ada/Projects/Some-Thing/README2",
        "Password::new is slow",
    ] {
        assert_eq!(hidden_in_a_prompt(stays), stays);
    }
    // Any other text says that in words, and is read as it is.
    for stays in ["the token is missing", "password is required", "https://a.example/search?q=tea"] {
        assert_eq!(hidden(stays), stays);
    }
}

/// `is_secret_next_token_flag` of the CLI's hooks: whatever stands after one of these.
#[test]
fn each_flag_that_v1s_hooks_knew_is_followed_by_a_secret() {
    let names = ["password", "passwd", "token", "api-key", "apikey", "api_key", "secret", "auth-token", "access-token", "refresh-token", "bearer"];
    let flags = names.iter().flat_map(|name| [format!("--{name}"), format!("--{}", name.to_uppercase())]);
    for flag in flags.chain(["curl --user", "CURL --USER", "curl -u", "/usr/bin/curl -s -u"].map(String::from)) {
        for value in ["abc", "a", "1234", "me:hunter2", "correct-horse"] {
            for (before, after) in [("", ""), ("cmd ", " https://a.example")] {
                finds(&format!("{before}{flag} "), value, after, Plain);
            }
        }
    }
    for scheme in ["Bearer", "Basic"] {
        // alone it is a word like others, and what comes has to look like one
        finds(&format!("Authorization: {scheme} "), "abc", "", Plain);
        finds(&format!("curl -H 'authorization: {} ", scheme.to_lowercase()), "abc", "' https://a.example", Plain);
        for value in ["abc7", "aBCD", "abcdefghijklmnop"] {
            finds(&format!("x {scheme} "), value, " y", Plain);
        }
        for value in ["idea", "Idea", "HTTP", "abcdefghijklmno", "a1B"] {
            assert_eq!(found(&format!("x {scheme} {value}")), []);
        }
    }
}

#[test]
fn what_is_no_secret_isnt_found() {
    for text in NONE {
        assert_eq!(found(text), [], "{text:?}");
        assert!(matches!(hidden(text), Cow::Borrowed(same) if same == *text), "{text:?}");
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
        // the first of two, too, and the second
        ("http -utoken -u", "me:hunter2", " a.example"),
        ("pip install --user -u", "me:hunter2", " x"),
        ("mysql -p", "hunter", " db # ssh -p"),
        // what looks like a flag, where none can be
        ("--token=", "-a1", ""),
        ("password: ", "-hunter2", ""),
        ("password: ", "$AB12CD34", ""),
        ("Bearer ", "-Abcdefghijk_lmno", ""),
        ("--token '", "--abc", "'"),
        // a cookie of any name
        ("> Cookie: a=", "b/c=d", "\n> Accept: */*"),
        ("< set-cookie: sid=", "abc", "; HttpOnly"),
        ("proxy-authorization: basic ", "bWU6aHVudGVy", ""),
        ("{\"Authorization\": \"Bearer ", "abc", "\"}"),
        // shorter ones of a kind, which a cut may have left
        ("", concat!("ghs_", "abcd1234"), " x"),
        ("a_", concat!("ghp_", "abcd1234"), " x"),
        ("{\"x\":\"one\\n", GITHUB, "\"}"),
        ("rk ", concat!("rk_test_", "abc"), ""),
        ("across a line: Authorization: Bearer\n  ", "abcdefgh", ""),
        ("password:\n  ", "abcdefghijkl", "\n"),
        // a quote within quotes, as a shell has it
        ("PASSWORD='", r"it'\''s2ecret", "' make"),
        ("--password '", r"'\''two words'\''", "' next"),
        // variables of other shells
        ("set -gx DB_PASSWORD ", "abc", "; make"),
        ("setx API_TOKEN \"", "abc", "\" /M"),
        ("setenv DB_PASSWORD '", "abc", "'"),
        // `.netrc`, a password in XML, and what OpenSSL is given
        ("machine a.example\n  login me\n  password ", "abc", "\nmachine b.example"),
        ("<server><id>a</id><password>", "correct horse", "</password></server>"),
        // and one whose end was cut off
        ("<server><id>a</id><password>", "correct horse", ""),
        ("<a:dbPassword>", "p@ss, word\nand more", "\n"),
        ("<passphrase>", "abc", ""),
        // keys that open others
        ("RAILS_MASTER_KEY=", "abc", " bin/rails server"),
        ("ENCRYPTION_KEY: ", LONG, ""),
        ("jwt-signing-key: ", LONG, "\nx: y"),
        ("openssl enc -aes-256-cbc -k ", "abc", " -in a"),
        ("openssl pkcs12 -in a -passin pass:", "abc", " -nodes"),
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
    // what stands before it stays, and what is more than a key is one, too
    finds("  ", &format!("{body}\n  {END}"), "\ndone", PrivateKey);
    finds("--password ", &format!("x{BEGIN}\n{body}\n{END}"), "\ndone", PrivateKey);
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
    assert!(matches!(plain("nothing to do\n"), Cow::Borrowed(_)));
}

/// A list or an object under a secret's name is the secret as a whole. What is left is still the same list or object.
#[test]
fn all_that_a_secrets_name_holds_is_hidden() {
    let word = concat!("[REDA", "CTED]");
    let pass = concat!("pass", "word");
    for (text, left) in [
        (format!(r#"{{"{pass}": ["one", "two"], "x": "y"}}"#), format!(r#"{{"{pass}": ["{word}", "{word}"], "x": "y"}}"#)),
        (r#"{"token":{"kind":"x","text":["a","b"],"n":5},"x":["y"]}"#.into(), format!(r#"{{"token":{{"kind":"{word}","text":["{word}","{word}"],"n":5}},"x":["y"]}}"#)),
        (r#"{"a":"{\"token\": [\"one\", \"two\"], \"x\": \"y\"}"}"#.into(), format!(r#"{{"a":"{{\"token\": [\"{word}\", \"{word}\"], \"x\": \"y\"}}"}}"#)),
        // (and these are none)
        (r#"{"tokens": {"input": 5, "kind": "cached"}}"#.into(), r#"{"tokens": {"input": 5, "kind": "cached"}}"#.into()),
        (r#"{"token": [], "x": "y"}"#.into(), r#"{"token": [], "x": "y"}"#.into()),
        (r#"{"token": {"needed": "yes"}, "x": "y"}"#.into(), r#"{"token": {"needed": "yes"}, "x": "y"}"#.into()),
    ] {
        assert_eq!(hidden(&text), left, "{text}");
        assert_eq!(hidden(&left), left, "a second time");
    }
}

/// However long it is, and however deep. If nobody closes it, that goes for all that comes.
#[test]
fn a_long_secret_container_is_cleaned_through_its_closing_bracket() {
    let name = concat!("tok", "en");
    let tail = concat!("second", "Value42");
    for first in [" ".repeat(4097), format!("\"{}\", ", "a".repeat(4097)), "[".repeat(5_000) + "\"a\"" + &"]".repeat(5_000) + ","] {
        let text = format!(r#"{{"{name}":[{first}"{tail}"],"after":"ordinary"}}"#);
        let left = hidden(&text);
        assert!(!left.contains(tail) && left.contains(r#""after":"ordinary""#));
        assert_eq!(hidden(&left), left);
        for open in [format!(r#"{{"{name}":[{first}"{tail}","#), format!(r#"{{"{name}":[{first}"{tail}"#)] {
            assert!(!hidden(&open).contains(tail));
        }
    }
    // (nor does it matter which quotes they are)
    let open = format!("{{'{name}': ['{tail}");
    assert!(!hidden(&open).contains(tail));
    // (each of many that are never closed isn't read to the end again)
    let many = format!(r#"{{"{name}":["#).repeat(100_000);
    let left = hidden(&many);
    assert_eq!(hidden(&left), left);
}

// ---- the end of a text

fn shown(text: &str, lines: usize, bytes: usize) -> String {
    last_lines(text, There, lines, bytes)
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
        assert_eq!(last_lines(text, There, lines, bytes), "");
    }
}

/// What stands beside a word for a secret doesn't make it one again: it was looked at before.
#[test]
fn what_was_hidden_stays_as_it_is() {
    for word in WORDS {
        let headers = [("Cookie: ", "; a"), ("Authorization: Bearer ", ", b"), ("Bearer ", "=x12345")];
        let quotes = [("TOKEN='", "\nx y'"), ("{\"token\":\"", "\\n\"}"), ("\"--token=", " x\"")];
        let others = [("TOKEN=", "x"), ("Basic password=", ""), ("http -u me:", " x"), ("token: ab1[", "]cdefghijkl"), ("://me:", "@db")];
        for (before, after) in headers.into_iter().chain(quotes).chain(others) {
            let text = format!("{before}{word}{after}");
            assert_eq!(hidden(&text), text);
        }
    }
}

/// What the random texts have found: once it read differently beside the word than beside the secret.
#[test]
fn beside_its_word_all_reads_as_beside_the_secret() {
    let texts = [
        format!("{JWT}-'abc PASSWORD=.'\\"),
        format!("{GITHUB}://mysql -pabc"),
        format!("Cookie: a\\n{PLAIN}PASSWORD=:b"),
        format!("{BEGIN}{JWT}\n{JWT} {LONG}"),
        "://abc@Authorization:hunter2@b.example".to_owned(),
        format!("Authorization:0,{JWT}PASSWORD=hunter2"),
    ];
    for text in texts {
        let once = hidden(&text).into_owned();
        assert_eq!(hidden(&once), once, "{:?}", named(&text));
    }
}

/// Somebody else may have hidden a part of a text before.
#[test]
fn beside_what_was_hidden_a_secret_is_one_too() {
    finds(PLAIN, GITHUB, " x", Plain);
    finds(&format!("TOKEN={PLAIN} --password "), "hunter2", " x", Plain);
    finds(&format!("https://{PLAIN}abcdefghijklmnop1:"), "hunter2", "@b.example", Plain);
    // so much is no word beside it
    finds("TOKEN=", &format!("{}{PLAIN}", LONG.repeat(4)), " x", Plain);
}

/// First hidden, then cut: a key is one line, and no word for a secret is cut in two.
#[test]
fn the_word_for_a_secret_is_there_whole_or_not_at_all() {
    let text = format!("start\n{BEGIN}\n{LONG}\n\n{LONG}\n{END}  \ndone");
    let key = word(PrivateKey);
    assert_eq!(shown(&text, 2, 1000), format!("{key}\ndone"));
    assert_eq!(shown(&text, 2, key.len() + 5), format!("{key}\ndone"));
    assert_eq!(shown(&text, 2, key.len() + 4), "done");
    // the end of a long line
    let text = format!("x --token {LONG} and more");
    assert_eq!(shown(&text, 1, 9 + PLAIN.len()), format!("{PLAIN} and more"));
    for bytes in 9..9 + PLAIN.len() {
        assert_eq!(shown(&text, 1, bytes), " and more", "{bytes}");
    }
    assert_eq!(shown(&format!("x --token {LONG}"), 1, 9), "");
    // the spaces at a line's end go, and those that are a secret's go with it
    assert_eq!(shown("PASSWORD=\"hunter2  \nlast ", 9, 100), format!("PASSWORD=\"{PLAIN}\nlast"));
}

type Place = (Range<usize>, Kind);

/// The text with a word for each of these, by somebody who knows where they are and asks nobody.
fn without(text: &str, secrets: &[Place]) -> String {
    let mut out = text.to_owned();
    secrets.iter().rev().for_each(|(at, kind)| out.replace_range(at.clone(), word(*kind)));
    out
}

/// The last lines, by somebody who has time: of a text in which there are only words for its secrets.
fn slow(text: &str, lines: usize, bytes: usize) -> String {
    let all: Vec<_> = text.split('\n').map(str::trim_ascii_end).filter(|line| !line.trim().is_empty()).collect();
    let fits = |from: &usize| all[*from..].join("\n").len() <= bytes;
    match (all.last(), (all.len().saturating_sub(lines)..all.len()).find(fits)) {
        (Some(_), Some(from)) => all[from..].join("\n"),
        (Some(last), None) if lines > 0 => {
            let is_in_one = |at: usize| WORDS.iter().any(|word| last.match_indices(word).any(|(from, _)| from < at && at < from + word.len()));
            let from = (0..=last.len()).find(|at| last.len() - at <= bytes && last.is_char_boundary(*at) && !is_in_one(*at)).unwrap();
            last[from..].to_owned()
        }
        _ => String::new(),
    }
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
        ("password: | # from it\n  ", "correct horse\n  battery staple\n  and a third", ""),
        ("+password: |\n", "+  correct horse\n+\n+  battery staple\n+  and a third", "\n+user: me"),
        ("PGPASSWORD='", "correct horse\n\"battery\" staple\nand \"a\" third", "' psql"),
        ("PGPASSWORD=\"", "correct 'horse'\nit's \\\"battery\\\"\nand a third", "\" psql"),
        ("", GITHUB, " it's"),
        ("", JWT, ""),
        ("", &key, ""),
    ];
    for (before, secret, after) in cases {
        let head = format!("first line\n{before}");
        let text = format!("{head}{secret}{after}\nyet another line\nand the last one\nof all");
        let kinds = [(JWT, Jwt), (&key, PrivateKey)];
        let kind = kinds.iter().find(|(it, _)| *it == secret).map_or(Plain, |(_, kind)| *kind);
        let whole = slow(&without(&text, &[(head.len()..head.len() + secret.len(), kind)]), 100, 1000);
        assert_eq!(last_lines(&text, There, 100, 1000), whole, "{before:?}");
        for cut in 1..text.len() {
            let all = last_lines(&text[cut..], Cut, 100, 1000);
            assert!(whole.ends_with(&all), "{before:?} cut at {cut}: {all:?}");
            // (it begins with a line, or after a secret)
            assert!(all.is_empty() || whole[..whole.len() - all.len()].ends_with('\n') || all.starts_with(after), "{before:?} cut at {cut}: {all:?}");
            assert!(cut > head.len() + secret.len() || all.ends_with("and the last one\nof all"), "{before:?} cut at {cut}: {all:?}");
        }
    }
}

/// Only what may belong to the secret goes with the cut.
#[test]
fn a_cut_takes_no_more_than_it_must() {
    let of = |text: &str| last_lines(text, Cut, 100, 1000);
    assert_eq!(of("half of a line\nsecond\nthird"), "second\nthird");
    assert_eq!(of("half of a line\ndon't\nthird"), "don't\nthird");
    // the line after a name, lines that go on, and those that stand further in
    assert_eq!(of("word:\nsecond\nthird"), "third");
    assert_eq!(of("half of \\\nsecond \\\nthird\nfourth"), "fourth");
    assert_eq!(of("half of a line\n  second\n  third\nfourth"), "fourth");
    let long = format!("half of a line\n{}end", "  a block of so many bytes\n".repeat(200));
    assert_eq!(last_lines(&long, Cut, 1000, 100_000).lines().count(), 201 - (4_usize << 10).div_ceil(27));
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
    for (before, after) in [("TOKEN=", " x"), ("--password '", "' x"), ("{\"token\":\"", "\"}"), ("postgres://me:", "@db x"), ("Cookie: ", "")] {
        let text = format!("{before}{long}{after}\nlast");
        assert_eq!(shown(&text, 1, 1000), "last");
        for bytes in [1, 5, 32, 70_000] {
            let all = shown(text.strip_suffix("\nlast").unwrap(), 1, bytes);
            assert!(!all.contains("b1") && format!("{before}{PLAIN}{after}").ends_with(&all), "{before:?}, {bytes}: {all:?}");
        }
    }
    let long = "word ".repeat(40_000);
    assert_eq!(shown(&format!("{long}\ndone"), 1, 10), "done");
    assert_eq!(shown(&long, 1, 9), "word word");
    assert_eq!(shown(&format!("{}100%", "50%\r".repeat(40_000)), 9, 99), "100%");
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
        ("Cookie: abc=", "[A-Za-z0-9]{8}", ""),
        (concat!("Cookie: a=[REDA", "CTED]; b=\""), "[A-Za-z0-9]{8}", "\"; Secure"),
        ("--password ", BARE, ""),
        ("--token=", BARE, ""),
        ("--secret '", QUOTED, "'"),
        ("--api-key \\\n  ", BARE, " \\\n"),
        ("PGPASSWORD=", BARE, " psql"),
        ("export RAILS_MASTER_KEY=", BARE, " x"),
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
        ("cmd '--token',\n  '", "[a-z]{2,8}[0-9]", "', 'x'"),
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

/// So many cases by day. A long test says more with `PROPTEST_CASES`.
fn by_day(few: u32) -> u32 {
    match ProptestConfig::default().cases {
        256 => few,
        many => many,
    }
}
#[test]
#[ignore = "the same for long: sixteen times as many texts"]
fn each_at_length() {
    let done = std::process::Command::new(std::env::current_exe().unwrap()).arg("secrets::tests::").env("PROPTEST_CASES", "4096").status().unwrap();
    assert!(done.success(), "{done}");
}
proptest! {
    #![proptest_config(ProptestConfig { cases: by_day(256), max_global_rejects: 4096, failure_persistence: None, ..Default::default() })]

    #[test]
    fn a_secret_is_found_wherever_it_stands(parts in prop::collection::vec((words(), a_secret()), 1..4), end in words()) {
        let mut text = String::new();
        let mut wanted = vec![];
        for (words, (before, secret, after, kind)) in &parts {
            // (each on a line of its own: a command goes on to the end of its line)
            text += &format!("{}{before}", words.replace('"', ""));
            wanted.push((text.len()..text.len() + secret.len(), *kind));
            text += &format!("{secret}{after}\n");
        }
        text += &end;
        let all: Vec<_> = found(&text).into_iter().map(|it| (it.at, it.kind)).collect();
        prop_assert_eq!(&all, &wanted, "{:?}", text);
        let once = without(&text, &wanted);
        prop_assert_eq!(hidden(&text), once.as_str(), "{:?}", text);
        prop_assert_eq!(hidden(&once), once.as_str(), "hidden twice: {:?}", text);
    }

    /// An element whose end was cut off.
    #[test]
    fn a_cut_password_is_hidden_to_the_end(text in words(), value in "[A-Za-z0-9!#$*-][ -;=-~\n]{0,40}[0-9]", end in select(vec!["", " ", "\n"])) {
        let before = format!("{text}<db:password>");
        let once = format!("{before}{PLAIN}{end}");
        let all = format!("{before}{value}{end}");
        prop_assert_eq!(hidden(&all), once.as_str(), "{:?}", all);
        prop_assert_eq!(hidden(&once), once.as_str(), "hidden twice: {:?}", all);
    }

    #[test]
    fn colours_hide_nothing(text in words(), (before, secret, after, kind) in a_secret(), unseen in prop::collection::vec((any::<prop::sample::Index>(), select(UNSEEN.to_vec())), 0..20)) {
        let text = text.replace('"', "");
        let clean = format!("{text}{before}{secret}{after}\n{text}");
        let mut coloured: Vec<String> = clean.chars().map(String::from).collect();
        for (at, it) in unseen {
            let at = at.index(coloured.len());
            coloured[at].insert_str(0, it);
        }
        let coloured = coloured.concat();
        prop_assert_eq!(plain(&coloured), clean.as_str());
        let at = text.len() + before.len();
        prop_assert_eq!(hidden(&coloured), without(&clean, &[(at..at + secret.len(), kind)]));
    }

    #[test]
    fn whatever_is_found_is_a_piece_of_the_text(text in anything(&WORDS)) {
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
        let rest: String = (wanted.clone()).filter(|at| !all.iter().any(|it| it.at.contains(at))).map(|at| text.as_bytes()[at] as char).collect();
        prop_assert!(rest.trim_matches(['\'', '"', '\\']).is_empty(), "{:?} is left of {:?}", rest, text);
        let once = hidden(&text).into_owned();
        prop_assert_eq!(hidden(&once), once.as_str(), "{:?}", text);
    }

    /// The generator knows where the secrets are: nobody asks `found`.
    #[test]
    fn the_end_of_a_text_has_nothing_of_a_secret(parts in prop::collection::vec((words(), a_secret()), 1..4), end in words(), lines in 0..9_usize, bytes in 0..300_usize, cut in any::<prop::sample::Index>()) {
        let mut text = String::new();
        let mut secrets = vec![];
        for (words, (before, secret, after, kind)) in &parts {
            text += &format!("{}{before}", words.replace('"', ""));
            secrets.push((text.len()..text.len() + secret.len(), *kind));
            text += &format!("{secret}{after}\n");
        }
        text += &end;
        let whole = without(&text, &secrets);
        prop_assert_eq!(last_lines(&text, There, lines, bytes), slow(&whole, lines, bytes), "{:?}", text);
        let cut = text.ceil_char_boundary(cut.index(text.len() + 1));
        let all = last_lines(&text[cut..], Cut, 100, 100_000);
        prop_assert!(slow(&whole, 100, 100_000).ends_with(&all), "{:?} of {:?}", all, &text[cut..]);
    }

    /// Any text at all: the end of it says what the whole of it does.
    #[test]
    fn the_last_lines_are_those_of_the_whole_text(text in anything(&WORDS), lines in 0..6_usize, bytes in 0..120_usize) {
        let out = last_lines(&text, There, lines, bytes);
        prop_assert!(out.len() <= bytes);
        prop_assert_eq!(out, slow(&hidden(&text), lines, bytes), "{:?}", text);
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
    let shell = ("[A-Za-z0-9]{1,3}|'[a-z ]{1,9}[0-9]'|\"[a-z ]{1,9}[0-9]\"", prop::collection::vec(piece, 0..5), "[a-z]{0,2}[0-9]").prop_map(|(first, more, last)| first + &more.concat() + &last);
    // (`"abc".to_owned()` is code, and what follows the quotes there is none of the secret)
    let call = regex::Regex::new(r#"["']\.[a-z_]+\("#).unwrap();
    let shell = shell.prop_filter("code", move |value| !call.is_match(value));
    let before = select(vec!["TOKEN=", "db_password=", "--password ", "--token=", "curl -sSu ", "mysql -h db -p", "sudo /usr/bin/redis-cli -a ", "$ docker login -u me -p "]);
    let after = select(vec![" next\n", "\n", "", " && x\n", "\t'a b'"]);
    let shell = (before, shell, after).prop_map(|(before, value, after)| (before.to_owned(), value, after.to_owned()));
    // the text within a text, up to three times
    let json = (
        any::<String>().prop_filter("one that is none", |it| it.len() > 8 && !it.starts_with(['<', '$', '{', '['])),
        0..4_usize,
        select(vec!["token", "password", "clientSecret", "aws_secret_access_key"]),
    )
        .prop_map(|(value, depth, name)| {
            let within = |text: String| (0..depth).fold(text, |text, _| serde_json::to_string(&text).unwrap()[1..].strip_suffix('"').unwrap().to_owned());
            let value = serde_json::to_string(&value).unwrap();
            (within(format!("{{\"user\":\"me\",\"{name}\":")), within(value), within(",\"x\":[1,\"y\"]}".to_owned()))
        });
    let yaml = ("[ ]{0,4}", prop::collection::vec("[a-z][!-~]{0,8}( [!-~]{1,9}){0,2}[0-9]", 1..5), select(vec!["|", ">-", "|2"])).prop_map(|(margin, lines, sign)| {
        let next = format!("\n{margin}  ");
        (format!("{margin}password: {sign}{next}"), lines.join(&next), format!("\n{margin}user: me\n"))
    });
    // (nobody is called `auth` or `token` here: then it is a name of a value, too)
    let address = ("[a-z]{0,3}", "[A-Za-z0-9'@:,;&=!$()*+.%_]{0,20}[0-9]").prop_map(|(name, password)| (format!("postgres://{name}:"), password, "@db.local:5432/x?y=z".to_owned()));
    prop_oneof![shell, json, yaml, address]
}

/// For whoever reads what failed: the longer ones by their names.
fn named(text: &str) -> String {
    let names = [(BEGIN, "<begin>"), (END, "<end>"), (JWT, "<jwt>"), (GITHUB, "<github>"), (LONG, "<long>"), (WORDS[0], "<hidden>"), (WORDS[1], "<hidden jwt>"), (WORDS[2], "<hidden key>")];
    names.iter().fold(text.to_owned(), |text, (it, name)| text.replace(it, name))
}

/// Pieces of secrets and of what tells them, in any order.
fn anything(more: &[&'static str]) -> impl Strategy<Value = String> {
    #[rustfmt::skip]
    let pieces = [
        " ", " ", "\n", "\n", "\t", "\r", "\"", "'", "`", "\\", "\\\n", "\\n", "=", ":", ": ", "@", "/", "?", "&", ",", ";", ".", "-", "--", "(", "<", "$", "0", "7", "é", "雪", "abc", "hunter2",
        "password", "PASSWORD=", "token", "--token", "secret", "Authorization:", "Bearer", "Basic ", "Cookie: ", "X-Api-Key: ", "://", "mysql", " -p", "curl", " -u", "--user", "redis-cli", " -a ",
        JWT, GITHUB, "{", "}", ")", "|", ">", "password: |\n  ", "eyJ", "ghp_", "abcdefgh12345678", "sk-", "sk_live_", "AKIA", BEGIN, END, LONG, "\x1b", "\x1b[31m", "\x1b]", "\u{9b}", "\x07",
    ];
    prop::collection::vec(select([&pieces, more].concat()), 0..24).prop_map(|all| all.concat())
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
        "the master key to this",
        "master_key == other && let master_key = MasterKey::new(1);",
        "The master-key: see the notes",
        "an encryption key is made for each file",
        "encryption_key: None, encryption_key: &Key",
        "ENCRYPTION_KEY=$KEY make",
        "each release has a signing key of its own",
        "signing_key=${SIGNING_KEY} signing-key: <your key>",
        "fn signing_key(&self) -> SigningKey",
        "mysql -p<password> db",
        "Type <password>, or `<password>`, and then <passphrase>.",
        "https://me:<password>@db.local/x",
        "usage: login <user> <password> [--force]",
        "a <password>x and <token>y stand for something",
    ];
    for text in texts {
        assert_eq!(found(text).iter().map(|it| &text[it.at.clone()]).collect::<Vec<_>>(), [""; 0], "{text:?}");
    }
}

/// So many are there today, made up for tests almost all of them, and a tenth more may be. More than that says that ordinary
/// words are taken for secrets.
const IN_THE_REPOSITORY: usize = 127;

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
        let places: Vec<_> = found(&text).into_iter().map(|it| (it.at, it.kind)).collect();
        assert!(hidden(&text) == plain(&without(&text, &places)), "{name}: more has changed");
        for (at, _) in places {
            let first = text[..at.start].rfind('\n').map_or(0, |line| line + 1);
            let line = &text[first..text[at.end..].find('\n').map_or(text.len(), |line| at.end + line)];
            all.push(format!("{name}:{}: {}, {} bytes", text[..at.start].matches('\n').count() + 1, line.trim().chars().take(90).collect::<String>(), at.len()));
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

/// The time for so many bytes of this. A second and a third try, if the first took more than `limit`.
fn time_for(piece: &str, bytes: usize, limit: Duration) -> Duration {
    let text = piece.repeat(bytes / piece.len());
    let once = || {
        let start = cpu_time();
        let out = hidden(&text).len();
        let time = cpu_time() - start;
        println!("{time:?} for {:?}, {out} bytes are left", piece.chars().take(150).collect::<String>());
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
    let time = time_for(LOG, 1 << 20, limit);
    assert!(time <= limit, "{time:?}");
}

#[test]
fn no_text_takes_long() {
    none_takes_long(1 << 16, Duration::from_millis(32));
}
#[test]
#[ignore = "the same for long: a mebibyte of each"]
fn no_text_of_a_mebibyte_takes_long() {
    none_takes_long(1 << 20, Duration::from_millis(500));
}
fn none_takes_long(bytes: usize, limit: Duration) {
    #[rustfmt::skip]
    let hostile = [
        "a", "token", "token=", "password: ", "password:password:", "secret=\"", "--token ", "--token --token=", "curl ", "curl -u ", "curl ';", "mysql \"';", "mysql -p", "://", "://a:", "://a:b@", "://a:80/",
        "://a:b@c", "Bearer ", "Bearer aaaaaaaa ", "eyJ", "_eyJaaaaaaaaaa", "eyJaaaaaaaaaa.", "ghp_", "_ghp_aaaaaaa ", "sk-", "sk-a1", "-----BEGIN ", BEGIN, END, "Cookie: a=b; ", "Cookie:", "Authorization: ",
        "X-Token-", "?token", "&token=a", "\\\"", "\"\\", "'", "\\\n", "\n", " ", "\t-u", "\x1b[", "\x1b]", "\x1b[31ma", "\r", "a\r", "é", "$A", "--user ", " -ua:", "password='''", "A7", "=",
        "TOKEN='", "TOKEN=\"\n", "TOKEN='\n", "\"token\":\"", "\\\"token\\\":\\\"", "TOKEN=a'b", "TOKEN=$(", "token=<", "token: a,", "a,a,", "TOKEN=\\\n", "TOKEN=\\", "password: |\n", " password: |\n  a\n",
        "://a:b/", "://a:b/ ", "://a:$A@", "://a@", "'--password=", "\"--password=${A}", "docker run ", "kubectl create secret ", "/a/", "sudo ", "Bearer Basic ", "sk-aaaaaaaaaa ", "a;b=", "'a\\",
        "Cookie: a; ", "Cookie: a=b, c; ", "Cookie: a=$A; ", "\"Cookie: \"a=", "docker -a ", "docker login ", "aws --a b ", "curl -s", "curl -sSu", "TOKEN=a' ", "TOKEN=a\" '", "token:\\n",
    ];
    found(LOG);
    // (on lines of its own, and all on one)
    let pieces = hostile.into_iter().flat_map(|piece| [piece.to_owned(), format!("{piece}\n")]);
    // (one with something hidden in it is read again, but not all of it)
    let marked = ["token=", "token=a\\ ", "TOKEN='a ", "Bearer a\\ "].map(|piece| format!("{}{PLAIN}'\n", piece.repeat((1 << 14) / piece.len())));
    // (and so is a long row of the same sign)
    let marked = marked.into_iter().chain([r"\", "'", "(", "[", "<", "$(", "-"].map(|sign| format!("TOKEN=a{}\n", sign.repeat(1 << 14))));
    let pieces = pieces.chain(marked).chain(["]ghp_aaaaaaaa ".to_owned(), format!("{PLAIN}ghp_aaaaaaaa"), format!("TOKEN={PLAIN}")]);
    let slow: Vec<_> = pieces.map(|piece| (time_for(&piece, bytes, limit), piece.chars().take(150).collect::<String>())).filter(|(time, _)| *time > limit).collect();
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
        // (no command, since it never ends)
        ("postgres://me:", "$(a", "@db"),
        ("{\"token\":\"", "$(a b", "\"}"),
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
        ("TOKEN=", concat!("'first'", "second"), ""),
        ("TOKEN='", concat!("first'", "\"b\"'second"), "' x"),
        ("--password ", concat!("first", "\\ second"), " next"),
        ("password=", concat!("first", ",second"), " user=me"),
        ("Cookie: sid=\"", concat!("abc", "123"), "\"\nAccept: */*"),
        ("password: |\n  ", concat!("first", "\n  second"), "\nuser: me"),
        // (as a list, and as a change of a file is shown)
        ("- password: >-\n    ", concat!("first", "\n    second"), "\n- user: me"),
        ("+  password: |\n", concat!("+    first", "\n+\n+    second"), "\n+  user: me"),
    ];
    cases.iter().for_each(|(before, secret, after)| finds(before, secret, after, Plain));
}

/// A quote that nothing closes for so long is a mistake, and takes only its own line.
#[test]
fn quotes_hold_at_most_4_kib_of_lines() {
    let more = |bytes: usize| format!("first\n{}", "word ".repeat(bytes / 5));
    finds("TOKEN='", &more(4000), "' x", Plain);
    finds("TOKEN='", "first", &format!("{}' x", &more(4200)["first".len()..]), Plain);
    // on one line there is no limit
    finds("TOKEN='", &"word ".repeat(4000), "' x", Plain);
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
    // one right after another
    finds("x://a://me:", "hunter2", "@b.example", Plain);
    // no address goes on over quotes or a query, so what stands between one and a later @ is looked at
    finds(r#"{"url":"http://a.example:80","X-Auth-Key":""#, "abc", r#"","mail":"me@b.example"}"#, Plain);
    finds("http://a.example:80?authorization:", "hunter2", " me@b.example", Plain);
    // (its name is none of a value: where it leads to stays)
    finds("git clone https://x-access-token:", concat!("abc123", "def456"), "@code.example/a/b.git x", Plain);
    let user = concat!("opaque", "Example7");
    let text = format!("origin https://{user}:x-oauth-basic@code.example/a/b (fetch)");
    assert_eq!(shown(&text, 1, 1000), format!("origin https://{PLAIN}@code.example/a/b (fetch)"));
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
        assert_eq!(shown(&text, 20, 1000), format!("{}\ndone", word(PrivateKey)));
    }
}

#[test]
fn the_end_of_a_text_is_what_the_whole_of_it_says() {
    let value = "a".repeat(70_000);
    assert_eq!(shown(&format!("TOKEN={value}"), 1, 32), format!("TOKEN={PLAIN}"));
    let text = format!("password:{}{}", " ".repeat(70_000), "hunter2");
    assert_eq!(shown(&text, 1, 7), "");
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

// ---- what the last review found

#[test]
fn a_gap_leaves_nothing_of_a_value_over_lines() {
    let of = |text: &str| last_lines(text, Cut, 100, 1000);
    // the quote that closes, behind quotes of the other sort
    assert_eq!(of(concat!("first half\nsecond \"line\"\n", "final", "Part7", "'\ndone")), "done");
    assert_eq!(of(concat!("first half\nit's 'one'\n", "final", "Part7", "\"\ndone")), "done");
    // a change of a file
    assert_eq!(of(concat!("+  first half\n+  ", "final", "Part7", "\n+user: me")), "+user: me");
    // but a list is none
    assert_eq!(of("half of a line\n- one\n- two"), "- one\n- two");
}

#[test]
fn a_reader_goes_on_to_the_end_of_the_value() {
    let cases: &[Case] = &[
        ("PGPASSWORD=", concat!("first", "' second7'"), " psql"),
        ("PGPASSWORD=", concat!("first", "\" second7\""), " psql 'x y'"),
        ("password: | # supplied by the service\n  ", concat!("first", "\n  second7"), "\nuser: me"),
        (r#"{"detail":"{\"token\":\n  \""#, concat!("blue", "47"), r#"\"}"}"#),
        (r#"{"a":"{\"b\":\"{\\\"token\\\":\\n\\\""#, concat!("blue", "47"), r#"\\\"}\"}"}"#),
    ];
    cases.iter().for_each(|(before, secret, after)| finds(before, secret, after, Plain));
    // the quote of a line before this one closes here
    finds("echo '\nTOKEN=", "abc7", "' -H 'x: y'", Plain);
}

/// Each value of a cookie by itself, whatever stands beside it.
#[test]
fn a_cookie_is_a_list_of_fields() {
    let value = concat!("session", "47");
    let hides = |text: &str, all: &str| {
        assert_eq!(hidden(text), all);
        assert_eq!(hidden(all), all, "hidden twice");
    };
    hides(&format!("Cookie: a=b; mode=\"blue\"; sid={value}"), &format!("Cookie: a={PLAIN}; mode=\"{PLAIN}\"; sid={PLAIN}"));
    // another program hid one
    hides(&format!("Cookie: a={PLAIN}; sid={value}"), &format!("Cookie: a={PLAIN}; sid={PLAIN}"));
    // one without a name between them
    hides(&format!("set-cookie: a=b; Secure; sid={value}; HttpOnly\nx: y"), &format!("set-cookie: a={PLAIN}; Secure; sid={PLAIN}; HttpOnly\nx: y"));
    hides(&format!(r#"{{"Cookie": "a=b; sid={value}", "x": "y; z=1"}}"#), &format!(r#"{{"Cookie": "a={PLAIN}; sid={PLAIN}", "x": "y; z=1"}}"#));
    hides(&format!("curl -H 'Cookie: a=b;sid={value}' -H 'x: y; z=1'"), &format!("curl -H 'Cookie: a={PLAIN};sid={PLAIN}' -H 'x: y; z=1'"));
    // a text within a text, and one cookie after another, with a date between them
    hides(&format!(r#"{{"h":"{{\"Cookie\":\"a=b; sid={value}\",\"x\":\"y; z=1\"}}"}}"#), &format!(r#"{{"h":"{{\"Cookie\":\"a={PLAIN}; sid={PLAIN}\",\"x\":\"y; z=1\"}}"}}"#));
    hides(
        &format!("{{'Set-Cookie': 'a=b; expires=Wed, 21 Oct 2026 07:28:00 GMT; path=/, sid={value}; Secure', 'x': 'y; z=1'}}"),
        &format!("{{'Set-Cookie': 'a={PLAIN}; expires={PLAIN}, 21 Oct 2026 07:28:00 GMT; path={PLAIN}, sid={PLAIN}; Secure', 'x': 'y; z=1'}}"),
    );
    // without a name it is all of it, also with the signs that fill up base64
    finds("Cookie: ", concat!("c2Vzc2lvbj", "Q3Cg=="), "\nx: y", Plain);
    finds("curl -H 'Cookie: ", concat!("c2Vzc2lvbj", "Q3CgA="), "' https://a.example", Plain);
    finds("{\"Cookie\":\"", concat!("c2Vzc2lvbj", "Q3CgA="), "\",\"x\":1}", Plain);
    hides(&format!("Cookie: a={value}==; b={value}="), &format!("Cookie: a={PLAIN}; b={PLAIN}"));
    // what another header has is one, too
    hides("Authorization: Digest username=\"me\", response=\"abc\", qop=auth", &format!("Authorization: Digest {PLAIN}, response=\"{PLAIN}\", qop={PLAIN}"));
}

#[test]
fn a_command_has_options_before_its_place_and_values_without_a_space() {
    let value = concat!("blue", "47");
    let cases = [
        ("aws --profile demo configure set aws_secret_access_key ", ""),
        ("aws --profile \"my own\" --debug configure set aws_secret_access_key ", ""),
        ("docker --context demo login -u me -p ", " registry.example"),
        ("docker --debug login -u me -p", " registry.example"),
        ("npm --location user config set //registry.npmjs.org/:_authToken ", ""),
        ("kubectl -n web --context=demo create secret generic db --from-literal=pwd=", ""),
        ("curl -sSu", " https://a.example"),
        ("curl -kvu ", " https://a.example"),
        ("docker --tls \\\n  login -u me -p ", ""),
        ("$ sudo podman --log-level=debug login --username me -p=", " registry.example"),
        ("npm --silent set _authToken ", ""),
        ("mysql -h db -Nsp", " db"),
    ];
    cases.iter().for_each(|(before, after)| finds(before, value, after, Plain));
    finds("curl -sSu", concat!("me:", "blue", "47"), " https://a.example", Plain);
    // what isn't one
    for text in ["docker --context demo run --user node:node alpine", "curl -ooutput.txt -fsSLO https://a.example/x", "aws --profile demo s3 ls"] {
        assert_eq!(found(text), [], "{text:?}");
    }
}

/// Nothing decides there but the place.
#[test]
fn a_certain_password_can_be_a_word_or_a_sign() {
    for value in ["none", "!", "yes"] {
        finds("postgres://app:", value, "@db.example/x", Plain);
        finds("--password ", value, " next", Plain);
        finds("PGPASSWORD=", value, " psql", Plain);
    }
    // but what stands for one, or says that there is none where its look decides
    for text in ["password: none", "token: ************", "postgres://app:***@db.example/x", "--password '$TOKEN' --token '<password>'", r#"{"password":"true"}"#] {
        assert_eq!(found(text), [], "{text:?}");
    }
}

#[test]
fn an_open_quote_is_looked_for_once() {
    let piece = "--token=a,b=";
    let text = format!("\"{}", piece.repeat((super::MOST - 1) / piece.len()));
    found(LOG);
    let limit = Duration::from_millis(500);
    let time = time_for(&text, 1 << 20, limit);
    assert!(time <= limit, "{time:?}");
}

#[test]
fn a_mail_address_is_hidden_where_that_is_asked_for() {
    use super::{hidden, hidden_with_addresses};
    let word = concat!("[REDA", "CTED EMAIL]");
    let cases = [
        ("ask ada.l+x@mail.example.org, please", format!("ask {word}, please")),
        ("fürada@example.org <bob@example.org>", format!("fü{word} <{word}>")),
        (r#"{"to":"a@b.example"}"#, format!(r#"{{"to":"{word}"}}"#)),
    ];
    for (text, wanted) in cases {
        assert_eq!((&*hidden(text), &*hidden_with_addresses(text)), (text, &*wanted));
        assert_eq!(hidden_with_addresses(&wanted), wanted);
    }
    // no addresses: `user@host` without a dot, a decorator, a version
    for text in ["ssh ada@desk", "@dataclass", "npm i left-pad@1.3.0"] {
        assert_eq!(hidden_with_addresses(text), text);
    }
    // a secret goes, too
    let both = hidden_with_addresses("--password blue47 for ada@example.org").into_owned();
    assert!(!both.contains("blue47") && !both.contains("ada@"), "{both}");
    // and many signs that are nearly one take no time
    let limit = Duration::from_millis(500);
    for piece in ["a@", "a@b.", "a.1@b-1.1"] {
        let text = piece.repeat(super::MOST / piece.len());
        hidden_with_addresses(LOG);
        let begin = cpu_time();
        hidden_with_addresses(&text);
        let took = cpu_time() - begin;
        assert!(took <= limit, "{piece}: {took:?}");
    }
}
