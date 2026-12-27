//! One field of a head is changed, and all else stays byte for byte: of every head that Deckhand comes with, of those that v1's parsers were
//! tested with (`parser_callers_test.odin`), and of any that are put together of the same kinds of lines.

use std::path::Path;

use proptest::prelude::*;

use super::{
    super::head::{Field, Head, Of, ProfileSays, SkillSays, Value, harness as harness_named, is_locked},
    *,
};
use deckhand_protocol::{command::library::SkillStatus, number::Count, which::OrAll};

const SKILLS: [Field; 9] = [Field::NAME, Field::DESCRIPTION, Field::VERSION, Field::STATUS, Field::LOCKED, Field::EVIDENCE, Field::SCOPE_FOLDERS, Field::SCOPE_HARNESSES, Field::SCOPE_MODELS];
const PROFILES: [Field; 10] = [Field::NAME, Field::DESCRIPTION, Field::MODE, Field::MODEL, Field::FALLBACK_MODELS, Field::TOOLS, Field::SKILLS, Field::MCP_SERVERS, Field::HARNESSES, Field::FOLDERS];
fn fields(of: Of) -> &'static [Field] {
    if of == Of::Skill { &SKILLS } else { &PROFILES }
}
fn values() -> Vec<Value> {
    let text = |text: &str| Value::Text(text.into());
    let all = |all: &[&str]| all.iter().map(|it| String::from(*it)).collect::<Vec<_>>();
    vec![
        text("plain words"),
        text("yes: a # and \"both\" 'quotes' \\ "),
        text("two lines\n\n  # no comment\nand: more"),
        text(""),
        Value::Plain("true".into()),
        Value::List(all(&["a", "b, c", "d # e", "f: 'g'"])),
        Value::List(vec![]),
        Value::Names(all(&["/w/one", "/w/two #2", "/w/it's"])),
    ]
}
fn says(head: &Head<'_>, field: Field, value: &Value) -> bool {
    match value {
        Value::Text(text) | Value::Plain(text) => head.text(field).unwrap().as_ref() == Some(text),
        Value::List(all) => head.list(field).unwrap().as_ref() == Some(all),
        Value::Names(all) => head.one_line(field).unwrap().map(|line| line.split(',').map(|it| it.trim().to_string()).collect::<Vec<_>>()).as_ref() == Some(all),
    }
}
/// What a field says, however it is meant.
fn read(head: &Head<'_>, field: Field) -> String {
    format!("{:?} {:?}", head.text(field), head.list(field))
}

/// **This knows nothing of how it is written:** what is new stands in one place, all before and after it is as it was, and what is gone is one
/// key, the lines that are further in or begin with a dash, and nothing between them that said something. Comments among them are still there.
fn only_there(raw: &str, now: &str, field: Field) {
    let (before, after): (Vec<_>, Vec<_>) = (raw.split_inclusive('\n').collect(), now.split_inclusive('\n').collect());
    let same = before.iter().zip(&after).take_while(|(a, b)| a == b).count();
    let most = before.len().min(after.len()) - same;
    let same_end = before.iter().rev().zip(after.iter().rev()).take(most).take_while(|(a, b)| a == b).count();
    let (gone, new) = (&before[same..before.len() - same_end], &after[same..after.len() - same_end]);
    let is_key = |line: &str| line.split_once(':').is_some_and(|(key, _)| field.0.iter().any(|name| name.eq_ignore_ascii_case(key.trim_matches(['"', '\'']))));
    for line in gone {
        let belongs = is_key(line) || line.starts_with([' ', '\t', '-', '#']) || line.trim().is_empty();
        assert!(belongs, "{line:?} isn't `{}`'s, and is gone\n{raw}\n=>\n{now}", field.0[0]);
        if line.trim_start().starts_with('#') && !gone[0].contains('|') && !gone[0].contains('>') {
            assert!(new.iter().any(|it| it.trim() == line.trim()), "the comment {line:?} is gone\n{raw}\n=>\n{now}");
        }
    }
}
/// Everything that is claimed of one file. `false`: nobody can read it, so nobody changes one thing in it.
fn holds(raw: &str, of: Of) -> bool {
    let Ok(head) = Head::read(raw, of) else { return false };
    for field in fields(of) {
        if head.text(*field).is_err() && head.list(*field).is_err() {
            continue; // (it is there twice: with one of them more, still one is right)
        }
        let without = head.with(*field, None);
        only_there(raw, &without, *field);
        // **Whatever else it said, it still says.** (If a line that says nothing is all that is left, nobody can read it, and nobody gets it.)
        match Head::read(&without, of) {
            Err(why) => assert!(head.stray().is_some(), "without {}: {why}\n{raw}\n=>\n{without}", field.0[0]),
            Ok(left) => {
                assert_eq!((left.text(*field), left.body()), (Ok(None), head.body()), "without {}\n{raw}\n=>\n{without}", field.0[0]);
                for other in fields(of).iter().filter(|other| *other != field) {
                    // (a list that has a line behind it now that says nothing is none any more: that line stood behind the field that is gone)
                    let is_none_now = left.has_stray_after(*other) && !head.has_stray_after(*other) && left.list(*other).is_err() && left.text(*other) == head.text(*other);
                    assert!(is_none_now || read(&left, *other) == read(&head, *other), "without {} another {}\n{raw}\n=>\n{without}", field.0[0], other.0[0]);
                }
            }
        }
        // (what follows it says nothing, so nobody can tell whether it was a part of it)
        for value in values().into_iter().filter(|it| !matches!(it, Value::Names(_) | Value::List(_)) || !head.has_stray_after(*field)) {
            let now = head.with(*field, Some(&value));
            let next = Head::read(&now, of).unwrap_or_else(|why| panic!("{why}\n{now}"));
            assert!(says(&next, *field, &value), "{} isn't {value:?} in\n{now}", field.0[0]);
            only_there(raw, &now, *field);
            assert_eq!(next.with(*field, Some(&value)), now, "it says that already");
            assert!(raw.ends_with(next.body().trim_start_matches(['\r', '\n'])) || next.body() == head.body(), "the text is another");
            if raw.starts_with("---") || raw.starts_with('\u{feff}') && raw.contains("---") {
                assert_eq!(next.body(), head.body());
                // (a comment behind a text on several lines can't be further in: it would be a part of that)
                let plain = |raw: &str| raw.lines().map(|line| line.trim_start().to_string()).collect::<Vec<_>>();
                assert_eq!(plain(&next.with(*field, None)), plain(&without), "taken out again");
            }
            for other in fields(of).iter().filter(|other| *other != field) {
                assert_eq!(read(&next, *other), read(&head, *other), "{} changed {}\n{raw}\n=>\n{now}", field.0[0], other.0[0]);
            }
        }
    }
    true
}

#[test]
fn every_head_that_deckhand_comes_with_keeps_all_but_what_is_changed() {
    fn files(at: &Path, all: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(at).unwrap().map(|it| it.unwrap().path()) {
            if entry.is_dir() {
                files(&entry, all);
            } else if entry.extension().is_some_and(|it| it == "md") {
                all.push(entry);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut all = vec![];
    for folder in ["crates/deckhand-protocol/templates", "integrations/pi/skills", "integrations/pi/lib/agent-defaults", "integrations/claude-code/agents", "integrations/claude-code/skills"] {
        files(&root.join(folder), &mut all);
    }
    let mut heads = 0;
    for file in &all {
        let raw = std::fs::read_to_string(file).unwrap();
        for of in [Of::Skill, Of::Profile] {
            heads += usize::from(holds(&raw, of) && raw.starts_with("---"));
            holds(&raw.replace('\n', "\r\n"), of);
        }
    }
    assert!(heads >= 40, "there were {heads} heads in {} files", all.len());
}
/// The heads in `parser_callers_test.odin`, and what v1 made of them.
#[test]
fn what_v1s_parsers_were_tested_with_is_read_and_kept() {
    let mark = "\u{feff}";
    let crlf = format!("{mark}---\r\nname: reviewer\r\n# keep comment\r\n---\r\nBody\r\n");
    let good = [
        &*crlf,
        "--- \t\nname: x # note\n---\t\nBody",
        "---\n---\nBody",
        "---\nmode:\n- writer\n---\nBody.\n",
        "---\ncustom_list: # allowed\n- one\n---\nBody.\n",
        "---\nmode: # default\n- writer\n---\nBody.\n",
        "---\ncustom_list:\n# note\n- one\n---\nBody.\n",
        "---\nmode:\n# note\n- writer\n---\nBody.\n",
        "---\nname:\n  # user comment\nmode: writer\n---\nBody.\n",
        "---\nmode: bogus\nnot yaml\n---\nBody\n",
        "---\nname: guard\ndisallowedTools: \"Bash\", \"Edit\"\neffort: high # keep note\n---\nBody.\n",
        "---\nscope_projects: \"/tmp/a\\\\b\" # comment\n---\n",
        "---\nscope_projects: '/tmp/it''s'\n---\n",
        "---\nscope_projects: \"/tmp/project #2\"\n---\n",
        "---\ntools: [\"a # b\", c] # why\nskills:\n  - one # first\n  # second\n  - two\n\nmcpServers: []\n---\n",
        "---\ndescription: >-\n  folded\n  words\n\nmodel: 'x'\n---\nBody",
        "---\nname: a\n\n\nmode: read-only\nprojects: [/w/a]\n---\nBody",
        "---\nmode: read-only\n# why\n---\nBody",
        "---\nmode: read-only\n\"skills\": [a]\n---\nBody",
        "---\nname: |\n  a\ndescription:\n  - b\n  # why\n  - c\n---\nBody",
    ];
    for raw in good {
        assert!(holds(raw, Of::Skill), "{raw:?}");
        assert!(raw.contains("custom_list") || holds(raw, Of::Profile), "{raw:?}");
    }
    let skill = |raw| Head::read(raw, Of::Skill).map(|head| (head.text(Field::NAME).unwrap(), head.body())).ok();
    assert_eq!(skill(&crlf), Some((Some("reviewer".into()), "Body\r\n")));
    assert_eq!(skill(good[1]), Some((Some("x".into()), "Body")));
    for bad in ["---x\nname: x\n---\nBody", "---\nname: x\n", "plain"] {
        assert!(skill(bad).is_none(), "{bad:?}");
    }
    // A rule at the top of a text is no head, but one that begins and never ends is one that can't be read.
    let profile = |raw| Head::read(raw, Of::Profile).map(|head| head.body());
    assert_eq!(profile("---\n\n# Heading\n"), Ok("---\n\n# Heading\n"));
    assert!(profile("---\nname: a\n").is_err() && profile("---\njust text\n---\nBody").is_err());

    for (raw, locked) in [
        (&*format!("{mark}---\nname: broken\nlocked: true\n"), true),
        ("--- \t\n\nlocked: \"true\" # note", true),
        ("---\nname: ok\nlocked: false\n---\nlocked: true\n", false),
        ("plain markdown\nlocked: true\n", false),
    ] {
        assert_eq!(is_locked(raw), locked, "{raw:?}");
        assert_eq!(SkillSays::read(raw, &home()).locked, locked);
    }
}
#[test]
fn what_a_profile_says_is_read_and_what_it_leaves_out_stays_out() {
    let read = |head: &str| ProfileSays::read(&format!("---\n{head}---\nDo it."), "reviewer", &home());
    let all = read(
        "name: The reviewer\ndescription: Reads\nmode: writer\nmodel: acme/one\nthinking: high\nfallback_models: [a, b]\ncrossProvider: yes\ntools: read, grep\nexcludeTools: [web]\nskills:\n- deploy\nmcpServers: [github]\nharnesses: [pi, agy]\nasync: true\ntimeoutMs: 600000\nmayStartAgents: false\nhooks: mine\n",
    );
    assert_eq!((&all.problems, all.title.as_ref()), (&vec![], Some(&line("The reviewer"))));
    let lines = |all: &[&str]| Some(all.iter().map(|it| line(it)).collect::<Vec<_>>());
    let fields = &all.fields;
    assert_eq!(
        (fields.description.clone(), fields.mode.clone(), fields.model.clone(), fields.thinking.clone()),
        (Some(line("Reads")), Some(line("writer")), Some(line("acme/one")), Some(line("high")))
    );
    assert_eq!(
        (fields.fallback_models.clone(), fields.other_provider, fields.without_tools.clone(), fields.mcp_servers.clone()),
        (lines(&["a", "b"]), Some(true), lines(&["web"]), lines(&["github"]))
    );
    assert!(matches!(&fields.tools, Some(OrAll::This(it)) if it.tools.as_slice() == [line("read"), line("grep")]));
    assert_eq!((fields.background, fields.timeout_ms, fields.may_start_agents), (Some(true), Count::new(600_000), Some(false)));
    assert_eq!(all.scope.unwrap().harnesses, [harness("pi"), harness("antigravity")]);

    // **Nothing said of the servers isn't none of them,** and stays apart from it on every way through a file.
    assert_eq!(read("mode: writer\n").fields.mcp_servers, None);
    assert_eq!(read("mcpServers: []\n").fields.mcp_servers, Some(vec![]));
    assert_eq!(read("mcp_servers:\n").fields.mcp_servers, Some(vec![]));
    let none = Head::read("---\nmode: writer\n---\n", Of::Profile).unwrap().with(Field::MCP_SERVERS, Some(&Value::List(vec![])));
    assert_eq!(ProfileSays::read(&none, "reviewer", &home()).fields.mcp_servers, Some(vec![]));
    let unsaid = Head::read(&none, Of::Profile).unwrap().with(Field::MCP_SERVERS, None);
    assert_eq!(unsaid, "---\nmode: writer\n---\n");
}
/// Every way of writing one that v1's lint takes (`subagent_export_test.odin`), but for those that say the same field twice: of two that differ
/// nobody can tell which one counts.
#[test]
fn a_profile_may_be_written_in_many_ways() {
    for head in [
        "name: a\ntools:\n- read\n- grep\n",
        "name: a\ntools:\n  - read\n  - grep\n",
        "tools: [read, grep]\nexcludeTools: bash, write\n",
        "fallbackModels:\n- openai/gpt-5\n\n# a comment\n- anthropic/claude-sonnet-4\nexclude_tools:\n- bash\nskills:\n- deploy-check\nmcpServers:\n- blender\nprojects:\n- /tmp/p\nharnesses:\n- pi\n- claude\n",
        "description: |\n  Line one.\n  Line two.\nmode: read-only\n",
        "description: >-\n  Folded\n  text\nthinking: high\n",
        "description: \"quoted: with colon\"\nmodel: 'anthropic/claude-sonnet-4'\n",
        "name: a # trailing comment\nmode: writer # writer\ncross_provider: no\nasync: yes\ntimeoutMs: 45000\n",
        "metadata:\n  owner: me\n  tags:\n    - x\ncustom_list:\n- one\n- two\nx-extra: 1\n",
        "# leading comment\nname: a\n\n\nmode: read-only\n",
        "harnesses: pi, claude, agy, copilot, codex\n",
        "model:\ndescription:\n",
    ] {
        for raw in [format!("---\n{head}---\nBody.\n"), format!("\u{feff}---\n{head}---\nBody.\n").replace('\n', "\r\n")] {
            let it = ProfileSays::read(&raw, "a", &home());
            assert!(it.problems.is_empty() && it.scope.is_ok(), "{raw}: {it:?}");
        }
    }
}
#[test]
fn a_name_is_one_that_a_folder_can_have() {
    let most = "a".repeat(64);
    for (name, is) in [
        ("a", true),
        ("deploy-check", true),
        ("skill_1-ok", true),
        (&*most, true),
        ("", false),
        ("../escape", false),
        ("Upper", false),
        ("-lead-dash", false),
        ("_lead_under", false),
        ("nested/slug", false),
        (&format!("{most}a"), false),
    ] {
        assert_eq!(super::super::head::is_name(name), is, "{name:?}");
    }
}
/// **What nobody can read never lets an agent do more.**
#[test]
fn a_head_that_cant_be_read_gives_less() {
    for (head, why) in [("mode: bogus\n", "bogus"), ("mode: Writer!\n", "writer!"), ("mode:\n- writer\n", "list"), ("mode: writer\nmode: writer\n", "twice")] {
        let it = ProfileSays::read(&format!("---\n{head}---\n"), "worker", &home());
        assert!(it.only_reads() && it.problems.iter().any(|it| it.contains(why)), "{head}: {it:?}");
    }
    for raw in ["---\nmode: writer\n", "---\njust text\n---\nBody"] {
        let it = ProfileSays::read(raw, "worker", &home());
        assert!(it.only_reads() && it.scope.is_err() && !it.problems.is_empty(), "{raw}");
    }
    assert!(["mode: read-only\n", "mode: ReadOnly # note\n"].iter().all(|head| ProfileSays::read(&format!("---\n{head}---\n"), "worker", &home()).only_reads()));
    assert!(!ProfileSays::read("---\nmode: Writer\n---\n", "worker", &home()).only_reads());
    assert_eq!(ProfileSays::read("Just a text", "worker", &home()).fields.mode, None, "nothing was said");
    // What narrows it, and can't be read, narrows it to nobody.
    for head in ["tools: []\n", "tools: a\ntools: b\n", "mcpServers: a\nmcp_servers: b\n", "harnesses: []\n", "harnesses: [Not One!]\n", "projects: relative/path\n", "projects:\n"] {
        let it = ProfileSays::read(&format!("---\n{head}---\n"), "worker", &home());
        assert!(it.scope.is_err() && it.problems.iter().any(|it| it.contains("nobody is offered it")), "{head}: {it:?}");
    }
    for head in [
        "scope_projects:\n- /w/a\n",
        "scope_projects: [/w/a]\n",
        "scope_projects: a/b\n",
        "scope_harnesses: pi,,codex\n",
        "scope_harnesses: No!\n",
        "scope_models: '*'x\nscope_models: b\n",
        "scope_tabs: 3\n",
        "scope_projects:\n",
    ] {
        let it = SkillSays::read(&format!("---\nname: a\n{head}---\n"), &home());
        assert!(it.scope.is_err(), "{head}: {it:?}");
    }
    // A line that says nothing can be the one that narrows it, wherever it is.
    let half = ["\"mode: read-only\n", "mode\": read-only\n", "'mode\": read-only\n", "mode read-only\n", "my key: x\n"];
    for head in half.into_iter().flat_map(|line| [line.into(), format!("name: a\n{line}"), format!("{line}name: a\n")]) {
        let it = ProfileSays::read(&format!("---\n{head}---\n"), "painter", &home());
        assert!(it.scope.is_err() && it.problems.len() == 1, "{head}: {it:?}");
    }
    for line in ["\"scope_projects: /w/a\n", "scope_projects\": /w/a\n", "scope_projects /w/a\n"] {
        let it = SkillSays::read(&format!("---\nname: a\n{line}---\n"), &home());
        assert!(it.scope.is_err(), "{line}: {it:?}");
    }
    for line in ["\"locked: true\n", "locked\": true\n", "'locked\" : \"true\n"] {
        assert!(SkillSays::read(&format!("---\nname: a\n{line}---\n"), &home()).locked, "{line}");
    }
    assert_eq!(SkillSays::read("---\nname: a\nstatus: ready\n---\n", &home()).status, SkillStatus::Draft, "a status that nobody knows");
    assert_eq!(harness_named(" AGY "), Some(harness("antigravity")));
}
/// **A list is all of it, or nobody gets the profile:** what is left out of one can be the tool that was to be taken away.
#[test]
fn a_list_of_which_something_cant_be_read_is_none() {
    let bad = [
        ":\n  -bash\n",
        ":\n  - write\n  bash\n",
        ":\n-bash\n",
        ": [write]\n  - bash\n",
        ": [write]\n- bash\n",
        ":\n  bash\n",
        ":\n- write\n-\n- bash\n",
        ":\n- write\nbash\n",
        ":\n- write, bash\n",
        ":\n- bash: true\n",
        ":\n- [write, bash]\n",
        ":\n- \"bash\n",
        ":\n- \"bash # x\n",
        ": \"write\"#, bash\n",
        ": - bash\n",
        ": -bash\n",
        ": [write, bash\n",
        ": write, bash]\n",
        ": [\n  write,\n  bash\n  ]\n",
        ": [write,, bash]\n",
        ": \"write, bash\n",
        ": [\"write\" bash]\n",
        ": |\n  bash\n",
    ];
    for field in ["excludeTools", "tools", "mcpServers", "harnesses", "projects", "skills"] {
        for list in bad {
            let raw = format!("---\nmode: writer\n{field}{list}---\nBody").replace("write", if field == "projects" { "/w/a" } else { "write" });
            let it = ProfileSays::read(&raw, "painter", &home());
            assert!(it.scope.is_err() && it.problems.iter().any(|it| it.contains(field)), "{raw}: {it:?}");
        }
    }
    for (list, want) in [
        (":\n", &[][..]),
        (": []\n", &[]),
        (": bash\n", &["bash"]),
        (": write, bash # why, too\n", &["write", "bash"]),
        (": \"write\", 'bash' # why\n", &["write", "bash"]),
        (": [ \"write\" , bash, ] # why\n", &["write", "bash"]),
        (":\n  - write # why\n\n  # and\n  - \"bash\" # why\n", &["write", "bash"]),
        (":\n- mcp__a__b\n- 'x, y: z'\n- llama3:8b[1m]\n", &["mcp__a__b", "x, y: z", "llama3:8b[1m]"]),
    ] {
        let it = ProfileSays::read(&format!("---\nmode: writer\nexcludeTools{list}---\nBody"), "painter", &home());
        let without = it.fields.without_tools.unwrap_or_default();
        assert_eq!((without.iter().map(Line::as_str).collect::<Vec<_>>(), it.scope.is_ok(), &*it.problems), (want.to_vec(), true, &[][..]), "{list}");
    }
}
/// Whether the user locked it is what its own field says. Only if that says nothing, any line can.
#[test]
fn a_lock_is_read_from_its_own_field() {
    for (head, locked) in [("locked: yes\n", true), ("locked: no\n", false), ("description: |\n  locked: true\nlocked: false\n", false), ("locked: true\nlocked: false\n", true)] {
        assert_eq!(SkillSays::read(&format!("---\nname: a\n{head}---\n"), &home()).locked, locked, "{head}");
    }
}

fn a_stray() -> impl Strategy<Value = String> {
    prop::sample::select(vec!["HUSH", "\"mode: HUSH", "mode\": HUSH", "my HUSH: a"]).prop_map(Into::into)
}
/// Lines as people write them. Each comment says `HUSH`, but for one that can come behind a text and be a part of it.
fn a_line() -> impl Strategy<Value = String> {
    let key = prop::sample::select(vec!["name", "Description", "mode", "tools", "\"skills\"", "mcp_servers", "status", "scope_projects", "hooks", "x-mine", "version"]);
    let value = prop::sample::select(vec![
        "",
        " a",
        " a # HUSH",
        " \"a # b\" # HUSH",
        " \"a\", 'b # c' # HUSH",
        " \"a\", for all # HUSH",
        " 'it''s'",
        " [a, 'b, c'] # HUSH",
        " []",
        " a, b",
        " |-\n  text\n\n  # still text",
        " >\n  folded\n  text",
        "\n  - one # HUSH\n  # HUSH\n  - two",
        "\n- one\n- two",
        "\n  goes: on # HUSH\n  deep: er",
        " # HUSH",
    ]);
    prop_oneof![
        6 => (key, value).prop_map(|(key, value)| format!("{key}:{value}")),
        1 => Just("# HUSH: with a colon".into()),
        1 => Just("  # further in".into()),
        1 => Just(String::new()),
    ]
}
proptest! {
    #![proptest_config(ProptestConfig { cases: 32, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn any_head_keeps_all_but_what_is_changed(lines in prop::collection::vec(a_line(), 0..7), crlf: bool, mark: bool, body in prop::sample::select(vec!["", "Body", "\n\nname: not in the head\n---\n"])) {
        let raw = format!("{}---\n{}---\n{body}", if mark { "\u{feff}" } else { "" }, lines.iter().map(|it| format!("{it}\n")).collect::<String>());
        let raw = if crlf { raw.replace('\n', "\r\n") } else { raw };
        prop_assert!(holds(&raw, Of::Skill));
        // (the same as a profile's, if it isn't a line across the page there)
        if Head::read(&raw, Of::Profile).is_ok_and(|head| head.body().len() < raw.len()) {
            prop_assert!(holds(&raw, Of::Profile));
        }
    }
    /// **What is told is the file without anything that nobody reads:** no comment is in it, nor in what any field says, and no line that says nothing.
    #[test]
    fn a_head_that_is_told_says_the_same_and_no_comment(lines in prop::collection::vec(prop_oneof![7 => a_line(), 1 => a_stray()], 0..7), crlf: bool) {
        let raw = format!("---\n{}---\nBody", lines.iter().map(|it| format!("{it}\n")).collect::<String>());
        let raw = if crlf { raw.replace('\n', "\r\n") } else { raw };
        for of in [Of::Skill, Of::Profile] {
            // (a profile that begins with an empty line has no head)
            let Some(head) = Head::read(&raw, of).ok().filter(|head| head.body().len() < raw.len()) else { continue };
            for (field, value) in fields(of).iter().flat_map(|field| values().into_iter().map(move |value| (*field, value))) {
                let told = head.retold(field, &value);
                prop_assert!(!told.contains("HUSH"), "{raw}\n=>\n{told}");
                let next = Head::read(&told, of).unwrap();
                prop_assert_eq!(next.body(), head.body());
                if head.text(field).is_ok_and(|text| text.is_some()) {
                    prop_assert!(says(&next, field, &value), "{} isn't {value:?} in\n{told}", field.0[0]);
                }
                for other in fields(of).iter().filter(|other| **other != field) {
                    prop_assert!(!read(&head, *other).contains("HUSH"), "{} has a comment in it\n{raw}", other.0[0]);
                    // (a list with such a line behind it is none, since that can be a part of it)
                    prop_assert_eq!(next.text(*other), head.text(*other), "{}\n{}\n=>\n{}", other.0[0], &raw, &told);
                    if !head.has_stray_after(*other) {
                        prop_assert_eq!(next.list(*other), head.list(*other), "{}\n{}\n=>\n{}", other.0[0], &raw, &told);
                    }
                }
            }
        }
    }
}

#[test]
fn block_scalar_header_comments_require_space_and_are_redacted() {
    let raw = "---\ndescription: | # HUSH\n  one\nprojects:\n  - /w/other\n---\nBody\n";
    let head = Head::read(raw, Of::Profile).unwrap();
    assert_eq!(head.text(Field::DESCRIPTION).unwrap().as_deref(), Some("one"));
    assert!(!head.retold(Field::FOLDERS, &Value::List(vec![])).contains("HUSH"));
    let glued = "---\ndescription: |# /w/other\n  one\n---\nBody\n";
    assert_ne!(Head::read(glued, Of::Profile).unwrap().text(Field::DESCRIPTION).unwrap().as_deref(), Some("one"));
}
