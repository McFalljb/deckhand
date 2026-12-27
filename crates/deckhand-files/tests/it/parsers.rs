//! The small languages: what is read, what is refused, and that writing and reading give the same.

use deckhand_files::parsers::frontmatter::{self as front, BlankFirst, Split, Value};
use deckhand_files::parsers::shell::{self, Mode, Unfinished};
use deckhand_files::parsers::toml;
use proptest::prelude::*;

fn closed(header: &'static str, inner: &'static str, body: &'static str) -> Split<'static> {
    Split::Closed { header, front: inner, body }
}

#[test]
fn a_block_is_found_byte_for_byte() {
    use BlankFirst::{Block, Rule};
    let cases = [
        ("---\nid: a1\nenabled: true\n---\n# Body\n", Block, closed("---\nid: a1\nenabled: true\n---\n", "id: a1\nenabled: true\n", "# Body\n")),
        ("\u{feff}---\r\nid: a1\r\n---\r\nBody\r\n", Block, closed("\u{feff}---\r\nid: a1\r\n---\r\n", "id: a1\r\n", "Body\r\n")),
        ("\u{feff}---\r\n---", Rule, closed("\u{feff}---\r\n---", "", "")),
        ("--- \t\r\nname: w\r\n---\t\r\nPrompt", Rule, closed("--- \t\r\nname: w\r\n---\t\r\n", "name: w\r\n", "Prompt")),
        ("---x\nname: s\n---\nBody", Block, Split::None),
        ("no block", Block, Split::None),
        ("---", Block, Split::None),
        // a line across the page, or a block that starts with an empty line
        ("---\n\n# Heading\n\n---\nAfter", Rule, Split::None),
        ("---\n  \t \nname: a\n---\nBody", Rule, Split::None),
        ("---\n\nid: a1\n---\nBody", Block, closed("---\n\nid: a1\n---\n", "\nid: a1\n", "Body")),
        // dashes within a value don't end it
        ("---\nd: |-2\n  a\n  ---\n  b\n---\nBody", Block, closed("---\nd: |-2\n  a\n  ---\n  b\n---\n", "d: |-2\n  a\n  ---\n  b\n", "Body")),
        ("\u{feff}--- \nname: broken\nlocked: true\n", Block, Split::Unclosed { front: "name: broken\nlocked: true\n" }),
        // only one mark is a mark
        ("\u{feff}\u{feff}---\nname: a\n---\nBody", Block, Split::None),
    ];
    for (raw, blank, wanted) in cases {
        assert_eq!(front::split(raw, blank), wanted, "{raw:?}");
    }
}
/// **Half a pair of quotes is no key:** whoever read it as one, or as none and went on, would give more than the file does.
#[test]
fn a_line_has_a_key_or_says_nothing() {
    for (line, key) in [
        ("id : a", Some("id")),
        ("_x: 1", Some("_x")),
        ("scope-2:", Some("scope-2")),
        ("\"mode\": a", Some("mode")),
        ("'mode' \t: a", Some("mode")),
        ("url: http://a:1", Some("url")),
        ("\"mode: read-only", None),
        ("mode\": read-only", None),
        ("'mode\": read-only", None),
        ("\": a", None),
        ("\"\": a", None),
        ("my key: a", None),
        ("mode read-only", None),
        ("  id: a", None),
        ("- id: a", None),
        ("# id: a", None),
        ("2x: a", None),
        (": a", None),
        ("", None),
    ] {
        assert_eq!(front::key(line), key, "{line:?}");
    }
}
/// **There is one place where a comment begins,** whoever asks: what is told without it, and what is read of it, are the same.
#[test]
fn a_comment_begins_behind_what_is_quoted() {
    for (value, left) in [
        ("a, b # c", "a, b"),
        ("a#b", "a#b"),
        ("it's # c", "it's"),
        ("a, 'b # c'", "a, 'b"),
        ("# c", ""),
        ("\"a # b\"", "\"a # b\""),
        ("\"a\"#c", "\"a\""),
        ("\"a\", 'b # c' # d", "\"a\", 'b # c'"),
        ("\"a\", for all # c", "\"a\", for all"),
        ("\"a\" b # c", "\"a\" b"),
        ("\"a # b", "\"a"),
        ("[\"a # b\", c] # d", "[\"a # b\", c]"),
        ("[a, 'it''s, #1'] # d", "[a, 'it''s, #1']"),
    ] {
        assert_eq!(front::without_comment(&format!("  {value} ")), left, "{value:?}");
        assert_eq!(front::without_comment(left), left, "once more");
        assert_eq!(front::unquote(value), front::unquote(left), "{value:?}");
        assert_eq!(front::list(value), front::list(left), "{value:?}");
    }
    let bad = ["\"a\"#, b", "[\"a\"#, b]", "[\"a\", b # c, d]", "\"a # b"];
    assert!(bad.iter().all(|value| front::whole_list(value).is_none()));
    assert_eq!(front::whole_item("\"bash\" # why"), Some("bash".into()));
    assert!(["\"bash # x", "\"bash\"#x", "\"bash\" x", "'bash"].iter().all(|item| front::whole_item(item).is_none()));
}

#[test]
fn a_flat_block_is_read_or_refused_by_line_and_key() {
    let only = "only plain values, quoted strings and [a, b] lists are supported";
    let refused = [
        ("  indented: 1\n", "line 1: indented lines are not supported (flat key: value only)"),
        ("no colon line\n", "line 1: expected key: value"),
        (": 1\n", "line 1: expected key: value"),
        ("bad key: 1\n", "line 1: bad key \"bad key\""),
        ("key:nospace\n", "line 1: expected a space after key:"),
        ("id: a\n\n# c\nid: b\n", "line 4: id is set twice"),
        ("x: \"bad\\x\"\n", "line 1 (x): unsupported escape in a quoted string"),
        ("x: \"unclosed\n", "line 1 (x): a quoted string that never ends"),
        ("x: \"ok\" trailing\n", "line 1 (x): text after a quoted string"),
        ("x: \"ok\"#nospace\n", "line 1 (x): text after a quoted string"),
        ("x: [a, b\n", "line 1 (x): a list that never ends (lists stay on one line)"),
        ("x: [\"a\"\n", "line 1 (x): a list that never ends (lists stay on one line)"),
        ("x: [a] extra\n", "line 1 (x): text after a list"),
        ("x: [\"a\"] extra\n", "line 1 (x): text after a list"),
        ("x: [a, ]\n", "line 1 (x): an empty list item"),
        ("x: [,]\n", "line 1 (x): an empty list item"),
        ("x: [\"a\" extra]\n", "line 1 (x): text after a quoted list item"),
        ("x: [a:b]\n", "line 1 (x): nested values are not supported"),
        ("x: |\n", &format!("line 1 (x): {only}")),
        ("x: {a: 1}\n", &format!("line 1 (x): {only}")),
        ("x: - a\n", "line 1 (x): block lists are not supported (use [a, b])"),
    ];
    for (text, wanted) in refused {
        assert_eq!(front::parse_flat(text).unwrap_err().to_string(), format!("frontmatter {wanted}"), "{text:?}");
    }

    let text = "Id: a1 # comment\r\nsummary: \"line1\\r\\n\\t\\\"q\\\"\\\\\" # c\nsingle: 'it''s ok'\nitems: [\"src/a,b\", 'c''d', plain] # list\nnone: []\nempty:\n";
    let list = |items: &[&str]| Value::List(items.iter().map(|item| (*item).to_owned()).collect());
    let wanted = [
        ("Id", Value::Text("a1".into())),
        ("summary", Value::Text("line1\r\n\t\"q\"\\".into())),
        ("single", Value::Text("it's ok".into())),
        ("items", list(&["src/a,b", "c'd", "plain"])),
        ("none", list(&[])),
        ("empty", Value::Text(String::new())),
    ];
    assert_eq!(front::parse_flat(text).unwrap(), wanted.map(|(key, value)| (key.to_owned(), value)));
}

#[test]
fn a_loose_value_loses_its_quotes_and_its_comment() {
    let cases = [
        ("fix issue #42", "fix issue"),
        ("\"fix issue #42\"", "fix issue #42"),
        ("\"quoted\" # tail", "quoted"),
        ("'it''s' # tail", "it's"),
        ("bar#keep", "bar#keep"),
        ("\"abc\" trailing", "\"abc\" trailing"),
        ("\"a\\qb\"", "aqb"),
        ("# all of it", ""),
    ];
    for (value, wanted) in cases {
        assert_eq!(front::unquote(value), wanted, "{value:?}");
    }
    assert_eq!((front::parse_bool("Yes"), front::parse_bool("\"false\" # c"), front::parse_bool("on")), (Some(true), Some(false), None));
    let written = ["plain-1", "a #b", "a: b", "a:", "- a", "Yes", "", " a", "a,b", "#a"].map(front::scalar);
    assert_eq!(written, ["plain-1", "\"a #b\"", "\"a: b\"", "\"a:\"", "\"- a\"", "\"Yes\"", "\"\"", "\" a\"", "\"a,b\"", "\"#a\""]);
    assert_eq!(front::list("[a, \"b, c\", 'd', ] # e"), ["a", "b, c", "d"]);
    assert_eq!(front::list("a, 'b' ,, c"), ["a", "b", "c"]);
    assert_eq!(front::list("[]"), Vec::<String>::new());
    assert_eq!(front::list("[\"/w/site #2\", 'it''s, #1', c#, d] # e, \"f"), ["/w/site #2", "it's, #1", "c#", "d"], "a comment begins behind the list");
    assert_eq!(front::list("[\"a, b # c"), ["[\"a", "b"], "a quote that never ends hides no comment");
}

#[test]
fn values_of_several_lines_keep_their_place() {
    let read = |text: &str| {
        let lines = front::lines(text);
        let (_, value) = lines[0].split_once(':').unwrap();
        front::block_text(value.trim(), &lines, 1).map(|(text, next)| (text, lines.get(next).map(|line| (*line).to_owned())))
    };
    let next = Some("k: v".to_owned());
    assert_eq!(read("d: |\n  a\n    b\n\n  c\n\nk: v\n"), Some(("a\n  b\n\nc".into(), next.clone())));
    assert_eq!(read("d: >-\n  a\n  b\n\n  c\nk: v\n"), Some(("a b\nc".into(), next.clone())));
    assert_eq!(read("d: |2- # why\n    a\nk: v\n"), Some(("  a".into(), next.clone())));
    assert_eq!(read("d: |\n"), Some((String::new(), None)));
    assert_eq!(read("d: | a\n  b\n"), None);
    assert_eq!(read("d: a\n  b\n"), None);

    let lines = front::lines("tools:\n- a\n\n  - 'b' # c\n# d\n-\nk: v\n");
    assert_eq!(front::block_list(&lines, 1), (vec!["a".into(), "b".into()], 6));
    // what follows a key that nobody knows is kept with it
    assert_eq!(front::after_entry(&lines, 0, ""), 4);
    assert_eq!(front::after_entry(&front::lines("x: 1\n  y\n\nk: v"), 0, "1"), 2);
}

#[test]
fn a_toml_text_with_a_nul_is_refused_wherever_it_is() {
    assert!(toml::parse("a = \"b\"\n[c]\nd = ['e', { f = 1 }]\n").is_ok());
    for text in ["a = \"\\u0000\"", "a = [\"\\U00000000\"]", "a = { b = \"\\u0000\" }", "[a]\nb = \"\\u0000\"", "[[a]]\nb = \"\\u0000\"", "\"\\u0000\" = 1"] {
        assert!(toml::parse(text).is_err(), "{text}");
    }
    let good = toml::parse("[mod]\nid = 'hello_mod'\nname = \"Hello \\u004D\"\napi = 1\ncapabilities = ['display',]\n").unwrap();
    assert_eq!((good["mod"]["name"].as_str(), good["mod"]["capabilities"][0].as_str()), (Some("Hello M"), Some("display")));
    for text in ["a = \"\\q\"", "id = \"hello\" extra\napi = 1\n"] {
        assert!(toml::parse(text).is_err(), "{text}");
    }
}

#[test]
fn a_table_is_named_without_its_values() {
    let text = r##"
model = "o"
[mcp_servers.one] # [mcp_servers.comment]
env = { TOKEN = "[mcp_servers.secret]" }
[mcp_servers.one.env]
[ mcp_servers . "two" ]
note = """
[mcp_servers.in_text]
\""" [mcp_servers.still]
"""
args = [
  "[mcp_servers.in_list]", # ]
  "]",
]
[mcp_servers.'three']
[mcp_servers.only_below.env]
[mcp_servers.one]
[mcp_servers."has.dot"]
[mcp_servers."../escape"]
[mcp_servers."-leading-dash"]
["mcp_servers".quoted]
[mcp_servers.""]
this line is no TOML at all
[[mcp_servers.list]]
[mcp_servers]
[mcp_servers.]
[other.four]
[mcp_servers.last]"##;
    assert_eq!(toml::table_names(text, "mcp_servers"), ["one", "two", "three", "last"]);
    let long = |n| toml::table_names(&format!("[a.{}]", "x".repeat(n)), "a").len();
    assert_eq!((long(128), long(129)), (1, 0));
}

#[test]
fn a_digest_follows_the_user_and_not_the_program() {
    let is_own = |table: &[String], key: &str| (table == ["notice"]) || (matches!(table, [first, _] if first == "projects") && key == "trust_level");
    let digest = |text: &str| toml::digest(text, is_own);
    let base = digest("model = \"a\"\n[mcp_servers.x]\nargs = [\n  1,\n]\n");
    let same =
        ["# hi\nmodel = \"a\"\n\n[mcp_servers.x]\nargs = [\n  1,\n]", "model = \"a\"\n[notice]\nseen = true\n[projects.\"/w\"]\ntrust_level = \"trusted\"\n[mcp_servers.x]\nargs = [\n  1,\n]\n"];
    for text in same {
        assert_eq!(digest(text), base, "{text}");
    }
    let other = [
        "model = \"b\"\n[mcp_servers.x]\nargs = [\n  1,\n]\n",
        "model = \"a\"\n[mcp_servers.y]\nargs = [\n  1,\n]\n",
        "model = \"a\"\n[mcp_servers.x]\nargs = [\n  2,\n]\n",
        "model = \"a\"\n[projects.\"/w\"]\nother = 1\n[mcp_servers.x]\nargs = [\n  1,\n]\n",
        "model = \"a\"\n[mcp_servers.x]\n",
        // Codex writes its tables without quotes: with them it is the user's
        "model = \"a\"\n[\"notice\"]\nseen = true\n[mcp_servers.x]\nargs = [\n  1,\n]\n",
        "model = \"a\"\n['projects'.\"/w\"]\ntrust_level = \"trusted\"\n[mcp_servers.x]\nargs = [\n  1,\n]\n",
        "",
    ];
    for text in other {
        assert_ne!(digest(text), base, "{text}");
    }
    assert_ne!(digest("a = 1\n2"), digest("a = 12"));
}

#[test]
fn a_loosely_read_file_gives_its_first_keys() {
    let read = |text: &str| toml::root_values(text).map(|values| values.into_iter().map(|(key, value)| (key, value.to_string().trim().to_owned())).collect::<Vec<_>>());
    let wanted = |pairs: &[(&str, &str)]| Some(pairs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect::<Vec<_>>());
    assert_eq!(read("name = \"a\"\r\nmodel = gpt-5 # c\nlist = [\n 'b',\n]\n[x]\nafter ="), wanted(&[("name", "\"a\""), ("model", "\"gpt-5\""), ("list", "[\n 'b',\n]")]));
    assert_eq!(read("tools = [\n  \"bash\"\nsandbox_mode = \"read-only\"\n"), None);
    assert_eq!(read("a = \"\\q\""), None);
    for nul in ["a = \"b\\u0000c\"", "a = \"\\U00000000\"", "a = [\"\\u0000\"]", "b = 1\na = { c = \"\\u0000\" }\n[d]", "a = \"\"\"\n\\u0000\"\"\""] {
        assert_eq!(read(nul), None, "{nul}");
    }
    assert_eq!(read("a = '\\u0000'").unwrap()[0].1, "'\\u0000'");

    // a helper agent of Codex's as v1 read it: with a mark, a NUL, all three ends of a line, a value without quotes,
    // a text over several lines, and nonsense after the first table
    let agent = "\u{feff}name = \"reviewer\"\r\ndescription = 'Checks diffs'\rmodel = \"gpt-5\" # inline comment\0\nsandbox_mode = read-only # bare value\ndeveloper_instructions = \"\"\"\r\nFollow \\\r\n  the rules \"strictly\" \"\"\"\"\r\n[features]\nname = \"must_not_override\"\nbroken = \"unclosed\n";
    let values: Vec<_> = toml::root_values(agent).unwrap().into_iter().map(|(key, value)| (key, value.as_str().unwrap().to_owned())).collect();
    let wanted = [("name", "reviewer"), ("description", "Checks diffs"), ("model", "gpt-5"), ("sandbox_mode", "read-only"), ("developer_instructions", "Follow the rules \"strictly\" \"")];
    assert_eq!(values, wanted.map(|(key, value)| (key.to_owned(), value.to_owned())));
    for broken in ["name = \"ok\"\ndescription = \"unclosed\n", "name = \"ok\" junk\n"] {
        assert_eq!(read(broken), None, "{broken}");
    }
}

fn meaning(line: &str) -> Vec<String> {
    shell::commands(line, Mode::Meaning)
}

fn secrets(line: &str) -> Vec<String> {
    shell::commands(line, Mode::Secrets)
}

fn texts(command: &str, mode: Mode) -> Vec<String> {
    shell::words(command, mode).into_iter().map(|word| word.text).collect()
}

#[test]
fn looking_for_secrets_sees_what_looking_for_the_meaning_leaves_out() {
    let line = "# leading comment\necho \"$(cat .env)\" `printenv` '$(literal)'";
    assert_eq!(secrets(line), ["# leading comment", "cat .env", "printenv", "echo \"$(cat .env)\" `printenv` '$(literal)'"]);
    assert_eq!(meaning(line), ["echo \"$(cat .env)\" `printenv` '$(literal)'"]);
    assert_eq!(secrets("echo hi # ; cat .env").len(), 2);
    assert_eq!(meaning("echo hi # ; cat .env"), ["echo hi"]);
    assert_eq!(meaning("cat `echo a; echo b` /R/slug/SKILL.md").len(), 1);

    let words = "FOO=$(git rev-parse HEAD) bar#keep # ~/.ssh/id_rsa";
    assert_eq!(texts(words, Mode::Meaning), ["FOO=$(git rev-parse HEAD)", "bar#keep"]);
    assert_eq!(texts(words, Mode::Secrets), ["FOO=$(git", "rev-parse", "HEAD)", "bar#keep", "#", "~/.ssh/id_rsa"]);

    let documents = "cat <<'EOF'\nrm -rf / # inside\nEOF\ncat <<-END\n\t\tinner line\n\tEND\ngrep foo <<< \"bar\"\n";
    assert_eq!(meaning(documents), ["cat <<'EOF'", "cat <<-END", "grep foo <<< \"bar\""]);
    assert!(secrets(documents).iter().any(|command| command == "rm -rf / # inside"));

    let nested = secrets("a $(b $(c $(d $(e $(too_deep)))))");
    assert!(nested.iter().any(|command| command == "e $(too_deep)") && !nested.iter().any(|command| command == "too_deep"));
}

#[test]
fn a_line_is_parted_where_a_shell_parts_it() {
    let line = "cmd1 2>&1 | cmd2 || cmd3 && cmd4 <&0 & cmd5; cmd6\ncmd7";
    let wanted = ["cmd1 2>&1", "cmd2", "cmd3", "cmd4 <&0", "cmd5", "cmd6", "cmd7"];
    assert_eq!((meaning(line), secrets(line)), (wanted.map(str::to_owned).to_vec(), wanted.map(str::to_owned).to_vec()));
    assert_eq!(meaning("a ';' \"&&\" \\; é\\é;b"), ["a ';' \"&&\" \\; é\\é", "b"]);
}

#[test]
fn words_are_read_as_a_shell_reads_them() {
    let words = shell::words("while \"while\" 'until' foo\"bar\" a\\ b", Mode::Meaning);
    let words: Vec<_> = words.iter().map(|word| (&*word.text, word.quoted)).collect();
    assert_eq!(words, [("while", false), ("while", true), ("until", true), ("foobar", true), ("a b", false)]);
    for mode in [Mode::Meaning, Mode::Secrets] {
        assert_eq!(texts("\"\\\" \\\\ \\$ \\` \\n \\a\"", mode), ["\" \\ $ ` \\n \\a"]);
        assert_eq!(texts("a\nb\rc", mode), ["a", "b", "c"]);
        // an unfinished line loses nothing
        assert_eq!(texts("cat .env \"unclosed\\", mode), ["cat", ".env", "unclosed\\"]);
        assert_eq!(texts("foo\\", mode), ["foo\\"]);
    }
    let refused = [("a 'b", Unfinished::SingleQuote), ("a \"b", Unfinished::DoubleQuote), ("a\\", Unfinished::Backslash)];
    for (line, why) in refused {
        assert_eq!(shell::arguments(line), Err(why), "{line}");
    }
    assert_eq!(shell::arguments("--model opus -c \"a \\\"b\\\"\" ''").unwrap(), ["--model", "opus", "-c", "a \"b\"", ""]);
}

#[test]
fn a_group_loses_its_parentheses_and_a_name_does_not() {
    let bare = |line| shell::without_group(&shell::words(line, Mode::Meaning));
    assert_eq!(bare("( (git status) )"), ["git", "status"]);
    assert_eq!(bare("((git -C \"a b\" status)) # c"), ["git", "-C", "a b", "status"]);
    assert_eq!(bare("(echo foo(bar))"), ["echo", "foo(bar)"]);
    assert_eq!(bare("\"(\" \")\""), ["(", ")"]);
    assert_eq!(bare("( () )"), Vec::<String>::new());
}

#[test]
fn a_word_that_is_shown_keeps_its_tilde() {
    let words = ["", "plain-1_2.3/4:5+6@7,8=9%", "~", "~/path", "~/a b", "it's", "\"q\"", "a\\b", "$(id)", "`id`", "a;b|c&d#e", "#hash"];
    let line = |quote: fn(&str) -> String| words.map(quote).join(" ");
    let (run, shown) = (line(shell::quote), line(shell::quote_for_reading));
    // a shell would make the home folder of a bare one
    assert!(run.contains(" '~' '~/path' '~/a b' ") && shown.contains(" ~ ~/path '~/a b' "), "{run} {shown}");
    for line in [run, shown] {
        assert_eq!((texts(&line, Mode::Secrets), shell::arguments(&line).unwrap()), (words.map(str::to_owned).to_vec(), words.map(str::to_owned).to_vec()));
    }
}

/// What this thread has computed: on a busy machine a long text waits more often than a short one.
fn cpu_time() -> std::time::Duration {
    rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime).try_into().unwrap()
}

/// A text sixteen times as long may take that much longer, and some. Work for each pair would take 256 times as long.
#[test]
fn a_long_text_takes_as_long_as_its_length() {
    let lines = |n: usize, line: &dyn Fn(usize) -> String| (0..n).map(line).collect::<String>();
    let group = |text: &str| drop(shell::without_group(&shell::words(text, Mode::Meaning)));
    type Case<'a> = (&'a str, &'a dyn Fn(usize) -> String, &'a dyn Fn(&str));
    let cases: [Case; 12] = [
        ("keys", &|n| lines(n, &|n| format!("k{n}: 1\n")), &|text| drop(front::parse_flat(text).unwrap())),
        ("one list", &|n| format!("[{}]", "a, ".repeat(n)), &|text| drop(front::list(text))),
        ("a list before spaces", &|n| format!("[{}{}]", "a,".repeat(n), " ".repeat(n)), &|text| drop(front::list(text))),
        ("block lists", &|n| "- a\n".repeat(n), &|text| drop(front::block_list(&front::lines(text), 0))),
        ("tables", &|n| lines(n, &|n| format!("[m.k{n}]\n")), &|text| drop(toml::table_names(text, "m"))),
        ("unclosed values", &|n| "a = [\n".repeat(n), &|text| assert_eq!(toml::digest(text, |_, _| false).len(), 32)),
        ("root values", &|n| lines(n, &|n| format!("k{n} = 1\n")), &|text| drop(toml::root_values(text).unwrap())),
        ("one word's end", &|n| format!("(x{}", ")".repeat(n)), &group),
        ("words before", &|n| "( ".repeat(n), &group),
        ("words after", &|n| format!("x{}", " )".repeat(n)), &group),
        ("commands", &|n| "a $(b `c`; d) <<E\n".repeat(n), &|text| drop((shell::commands(text, Mode::Meaning), shell::commands(text, Mode::Secrets)))),
        ("unclosed commands", &|n| "$( ` \" ".repeat(n), &|text| drop((shell::commands(text, Mode::Secrets), shell::words(text, Mode::Meaning)))),
    ];
    for (name, text, read) in cases {
        let fastest = |n: usize| {
            let text = text(n);
            let once = || {
                let start = cpu_time();
                read(&text);
                cpu_time() - start
            };
            (0..3).map(|_| once()).min().unwrap()
        };
        let (short, long) = (fastest(1000), fastest(16 * 1000));
        assert!(long < 80 * short, "{name}: {short:?}, then {long:?}");
    }
}

/// So many cases by day. A long test says more with `PROPTEST_CASES`.
fn by_day(few: u32) -> u32 {
    match ProptestConfig::default().cases {
        256 => few,
        many => many,
    }
}
#[test]
#[ignore = "the same for long: many more texts"]
fn each_at_length() {
    let done = std::process::Command::new(std::env::current_exe().unwrap()).arg("parsers::").env("PROPTEST_CASES", "4096").status().unwrap();
    assert!(done.success(), "{done}");
}
proptest! {
    #![proptest_config(ProptestConfig { cases: by_day(150), failure_persistence: None, ..Default::default() })]

    #[test]
    fn frontmatter_reads_what_it_wrote(value in r#"[ a-c#:'"\\\n\r\t,\[\]{}~é-]{0,12}"#) {
        prop_assert_eq!(&front::unquote(&front::quote(&value)), &value);
        prop_assert_eq!(&front::unquote(&front::scalar(&value)), &value);
        let flat = front::parse_flat(&format!("k: {}\n", front::scalar(&value))).unwrap();
        prop_assert_eq!(flat, vec![("k".to_owned(), Value::Text(value))]);
    }

    #[test]
    fn a_block_text_reads_what_it_wrote(lines in prop::collection::vec("|[ -]{0,3}[a:#-][ a:]{0,3}", 0..6), last in "[ -]{0,3}[a:#]") {
        // (empty lines at the end aren't kept, nor are spaces in an empty line)
        let value = [lines, vec![last]].concat().join("\n");
        let text = front::block("k", &value);
        let lines = front::lines(&text);
        prop_assert_eq!(front::block_text(&lines[0]["k: ".len()..], &lines, 1), Some((value, lines.len())));
    }

    #[test]
    fn toml_and_shell_read_what_they_wrote(value in "[\\x01-\\x7f\u{80}-\u{2ff}😀]{0,12}") {
        let text = format!("k = {}", toml::quote(&value));
        let document = toml::parse(&text).unwrap();
        prop_assert_eq!(document["k"].as_str(), Some(&*value));
        let word = shell::quote(&value);
        prop_assert_eq!(shell::arguments(&format!("{word} {word}")).unwrap(), vec![value.clone(), value.clone()]);
        prop_assert_eq!(texts(&word, Mode::Secrets), vec![value]);
    }

    /// Whatever a file or a command has in it, all of these answer, and the parts of a block make up the text.
    #[test]
    fn nothing_panics(text in "(---\n|\u{feff}|\\$\\(|`|<<-?|'|\"\"\"|\"|\\\\|\\[|\\]|\\||>|#|=|:|\\(|\\)|&|;|,|\n|\r|\t| |a|é|-|2){0,24}") {
        for blank in [BlankFirst::Block, BlankFirst::Rule] {
            if let Split::Closed { header, front: inner, body } = front::split(&text, blank) {
                prop_assert_eq!([header, body].concat(), text.clone());
                prop_assert!(header.contains(inner));
            }
        }
        let lines = front::lines(&text);
        for start in 0..=lines.len() + 1 {
            front::block_list(&lines, start);
            front::block_text("|", &lines, start);
            front::block_text(&text, &lines, start);
            front::after_entry(&lines, start, "");
        }
        let _ = (front::parse_flat(&text), front::list(&text), front::whole_list(&text), front::key(&text), front::without_comment(&text));
        let _ = (toml::table_names(&text, "a"), toml::digest(&text, |_, _| false), toml::root_values(&text));
        let parted = shell::commands(&text, Mode::Secrets);
        prop_assert!(parted.iter().all(|command| text.contains(command.as_str())));
        shell::commands(&text, Mode::Meaning);
        shell::without_group(&shell::words(&text, Mode::Meaning));
        shell::words(&text, Mode::Secrets);
    }
}
