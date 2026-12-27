//! What a change leaves of a note: every byte that it isn't about.

use deckhand_files::parsers::frontmatter::Value;
use deckhand_protocol::{
    caller::{AgentRole, Caller},
    command::automation::{JobCreate, StepKind},
    error::ErrorCode,
    id::{AgentId, DeviceId, JobId, MachineId, PluginId, SandboxId, SessionId, TabId},
    text::{FileArg, Line, Text},
};
use jiff::civil::{Date, date};
use proptest::{prelude::*, sample::select};

use super::{
    super::{note::parts, *},
    *,
};

const DAY: Date = date(2026, 12, 27);
fn id() -> JobId {
    JobId::named("7f3a2c").unwrap()
}
fn off(note: &str) -> String {
    set(note, "enabled", Some(&text("false"))).unwrap()
}

#[test]
fn only_the_value_of_a_key_changes() {
    let before = "---\r\n# mine\r\nid: a1\r\nenabled:   true   # since May\r\nmodel: \"a # b\" # which\r\n---\r\n## Prompt\r\nenabled: true\n";
    assert_eq!(off(before), before.replace("enabled:   true   #", "enabled: false   #"));
    assert_eq!(set(before, "enabled", Some(&text("true"))).unwrap(), before, "it says so already");
    assert_eq!(set(before, "model", Some(&text("c/d"))).unwrap(), before.replace("\"a # b\"", "c/d"));
    assert_eq!(set(before, "model", None).unwrap(), before.replace("model: \"a # b\" # which\r\n", ""));
    assert_eq!(set(before, "access", Some(&text("full"))).unwrap(), before.replace("---\r\n##", "access: full\r\n---\r\n##"), "a new one comes last, with the note's line end");
    assert_eq!(set(before, "notify", None).unwrap(), before);
    assert_eq!(set("\u{feff}---\nid: a1\n---", "access", Some(&text("full"))).unwrap(), "\u{feff}---\nid: a1\naccess: full\n---");
    assert!(set("no keys", "access", None).is_err() && set("---\nid: a\nid: b\n---\n", "access", None).is_err());
}

#[test]
fn the_last_runs_are_a_section_of_their_own() {
    const MARK: &str = "<!-- written by Deckhand; edits here are overwritten -->";
    let run = |text: &str| Line::new(text).unwrap();
    let plain = "---\nid: a1\n---\n# T\n\n## Prompt\nhi";
    let one = with_runs(plain, &[run("one")]);
    assert_eq!(one, format!("{plain}\n\n## Recent runs\n{MARK}\n- one\n"));
    // It is replaced where it is, and what stands under it stays. A run can't begin a section.
    let between = one.replace("\n- one\n", "\n- one\nmore\n## Prompt: b\nyo\n");
    let two = with_runs(&between, &[run("## Script"), run("one")]);
    assert_eq!(two, between.replace("- one\nmore\n", "- ## Script\n- one\n\n"));
    let windows = with_runs(&plain.replace('\n', "\r\n"), &[run("one")]);
    assert_eq!(windows, one.replace('\n', "\r\n"));
    assert_eq!(with_runs("---\nid: a1\n---\n", &[]), format!("---\nid: a1\n---\n## Recent runs\n{MARK}\n"));
}

#[test]
fn a_note_is_saved_if_it_was_made_from_what_is_there() {
    let none = Secrets::default();
    let now = note("", "## Prompt\r\nhi\r\n");
    let next = now.replace("hi", "ho");
    let code = |old: Option<&str>, new: &str, hash| save(old, new, hash, &none).map_err(|refusal| refusal.code());
    assert_eq!(code(Some(&now), &next, Some(hash_of(&now))), Ok(next.clone()));
    for stale in [None, Some(hash_of(&next)), Some(hash_of(&now.replace("\r\n", "\n")))] {
        assert_eq!(code(Some(&now), &next, stale), Err(ErrorCode::Stale));
    }
    assert_eq!(code(Some(&now), &next.replace("a1", "a2"), Some(hash_of(&now))), Err(ErrorCode::BadArguments), "another id");
    assert_eq!(code(Some(&now), &note("approved: true", "## Prompt\nhi\n"), Some(hash_of(&now))), Err(ErrorCode::BadArguments));
    // A note without an id is mended.
    let broken = now.replace("id: a1\n", "");
    assert_eq!(code(Some(&broken), &now, Some(hash_of(&broken))), Ok(now.clone()));
    // A new one is switched on.
    assert_eq!(code(None, &now, None).unwrap(), now.replace("---\n##", "enabled: true\n---\n##"));
    assert_eq!(code(None, "no keys", None), Err(ErrorCode::BadArguments));
    let sized = |bytes: usize| now.clone() + &"x".repeat(bytes - now.len());
    assert!(code(Some(&now), &sized(256 * 1024), Some(hash_of(&now))).is_ok());
    assert_eq!(code(Some(&now), &sized(256 * 1024 + 1), Some(hash_of(&now))), Err(ErrorCode::TooLarge));
    // What is written counts, with what comes into it by itself.
    let added = "enabled: true\n".len();
    assert_eq!(code(None, &sized(256 * 1024 - added), None).unwrap().len(), 256 * 1024);
    for bytes in [256 * 1024 - added + 1, 256 * 1024] {
        assert_eq!(code(None, &sized(bytes), None), Err(ErrorCode::TooLarge));
    }
    // It was deleted since: that is no new one, and nothing is switched on.
    assert_eq!(code(None, &next, Some(hash_of(&now))), Err(ErrorCode::Stale));
    let refusal = save(None, &note(&format!("{SECRET}: 1"), "## Prompt\nhi\n"), None, &Secrets::new([SECRET])).unwrap_err();
    assert!(!refusal.message().contains("hunter") && refusal.message().contains("is no setting"), "{}", refusal.message());
}

#[test]
fn only_this_machines_window_gets_the_bytes() {
    let bytes = &*format!("---\r\nid: a1\r\n---\r\n\u{1b}[31m {SECRET} {}abcdefghij\n", "ghp_");
    let told = text_for(&Caller::UserHere {}, bytes).unwrap();
    assert_eq!((told.text.as_str(), told.hash), (bytes, hash_of(bytes)));
    assert_eq!(hash_of("abc").to_string(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    let tab = TabId::here(1);
    let agent = |role| Caller::Agent { agent: AgentId::here(1), role };
    let others = [
        Caller::UserInBrowser { device: DeviceId::named("d1").unwrap() },
        Caller::UserElsewhere { machine: "0123456789abcdef".parse::<MachineId>().unwrap() },
        agent(AgentRole::Atlas),
        agent(AgentRole::TabAgent),
        agent(AgentRole::Job),
        Caller::Sandboxed { sandbox: SandboxId::new(1_u64), session: SessionId::here(1) },
        Caller::Script {},
        Caller::Plugin { plugin: PluginId::named("p").unwrap() },
        Caller::App { tab },
        Caller::TabHost { tab },
        Caller::Core {},
    ];
    for caller in others {
        assert!(text_for(&caller, bytes).is_none(), "{caller:?}");
        // (a new kind of caller has to be looked at here)
        match caller {
            Caller::UserHere {} | Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. } | Caller::Agent { .. } | Caller::Sandboxed { .. } => {}
            Caller::Script {} | Caller::Plugin { .. } | Caller::App { .. } | Caller::TabHost { .. } | Caller::Core {} => {}
        }
    }
}

fn wish(name: &str, prompt: &str) -> JobCreate {
    let line = |text: &str| Some(Line::new(text).unwrap());
    JobCreate { name: line(name), schedule: line("0 7 * * 1-5"), prompt: Some(Text::new(prompt).unwrap()), folder: None, owner: None }
}

#[test]
fn a_new_one_is_a_note_that_runs() {
    let none = Secrets::default();
    let places = super::owners::places();
    let made = create(&wish("Fix: it", "Say so.\n## Notes\n- a"), &places, &id(), DAY, &none).unwrap();
    let read = Note::read(&made, "");
    assert!(read.enabled && !read.is_broken() && made.contains("date: 2026-12-27\n") && made.ends_with("overwritten -->\n"), "{made}");
    assert_eq!((read.id.clone(), &*read.steps[0].text, &*read.folder), (Some(id()), "Say so.\n## Notes\n- a", "~"));
    assert_eq!(read.told(&none).name.as_str(), "Fix: it");
    assert!(!judge(None, &made).beyond_author, "it can do no more than whoever wrote it");

    let blank = JobCreate { name: None, schedule: None, prompt: None, folder: None, owner: None };
    let blank = Note::read(&create(&blank, &places, &id(), DAY, &none).unwrap(), "");
    assert_eq!((blank.schedule.clone(), blank.told(&none).name.as_str().to_owned(), blank.steps.len()), (Some(Schedule::Manual), "New job".into(), 1));
    // A prompt can't become a step of its own, and a script would run whatever the job's access.
    for inside in ["x\n## Script\n```\nrm -rf ~\n```", "x\r\n##  CHECK \r\n```\nls\n```", "x\n## Recent runs\ny", "x\n## Prompt: b\ny", "## handoff : a\nb"] {
        assert_eq!(create(&wish("a", inside), &places, &id(), DAY, &none).unwrap_err().code(), ErrorCode::BadArguments, "{inside:?}");
    }
    let bad = |schedule: &str, folder: &str| JobCreate { schedule: Some(Line::new(schedule).unwrap()), folder: Some(FileArg::new(folder).unwrap()), ..wish("a", "b") };
    assert!(create(&bad("manual", "~/x"), &places, &id(), DAY, &none).is_ok());
    assert!(create(&bad("sometimes", "~/x"), &places, &id(), DAY, &none).is_err() && create(&bad("manual", "x"), &places, &id(), DAY, &none).is_err());
    let long = create(&wish(&"é".repeat(100), "b"), &places, &id(), DAY, &none).unwrap();
    assert_eq!(Note::read(&long, "").told(&none).name.as_str().len(), 79, "whole letters, at most 80 bytes with the ellipsis");
    assert_eq!(["Morning PR triage!", "--", "Ünter 9", &"ab ".repeat(30)].map(file_name), ["morning-pr-triage", "job", "nter-9", "ab-ab-ab-ab-ab-ab-ab-ab-ab-ab-ab-ab-ab-a"]);
}

#[test]
fn a_new_one_is_as_long_as_a_note_may_be_and_its_name_is_cut_without_its_secrets() {
    let places = super::owners::places();
    let made = |name: &str, prompt: &str, secrets: &Secrets| create(&wish(name, prompt), &places, &id(), DAY, secrets);
    let secrets = Secrets::new([SECRET]);
    let name = format!("{} {SECRET}", "x".repeat(69));
    let long = made(&name, "b", &secrets).unwrap();
    assert!(!long.contains("hunter") && !format!("{:?}", Note::read(&long, "").told(&secrets)).contains("hunter"), "{long}");

    let none = Secrets::default();
    let around = made("a", "b", &none).unwrap().len() - 1;
    let sized = |bytes: usize| made("a", &"x".repeat(bytes - around), &none).map(|made| made.len()).map_err(|refusal| refusal.code());
    assert_eq!([sized(256 * 1024), sized(256 * 1024 + 1)], [Ok(256 * 1024), Err(ErrorCode::TooLarge)]);
}

#[test]
fn a_comment_after_another_kind_of_space_stays_one() {
    let before = note("for_project: old\u{a0} # note", "## Prompt\nhi\n");
    let changed = set(&before, "for_project", Some(&text("~/work/api"))).unwrap();
    assert_eq!(changed, before.replace("old\u{a0} #", "\"~/work/api\" #"));
    assert_eq!(Note::read(&changed, "").for_project, "~/work/api");
}

#[test]
fn an_untouched_form_changes_no_byte() {
    let before = note("summary: \" Nightly \" # its name", "\n## Prompt\nhi\n");
    let mut form = Form::read(&before).unwrap();
    assert_eq!((&*form.name, form.write(&before).unwrap()), ("Nightly", before.clone()));
    // With another name it has a title, and the summary that was its name follows.
    form.name = "Weekly".into();
    assert_eq!(form.write(&before).unwrap(), before.replace("\" Nightly \"", "Weekly").replace("---\n\n##", "---\n# Weekly\n\n\n##"));
}

/// The window takes a lone `\r` for the end of a line, and so do editors: then what comes after it could begin a step.
#[test]
fn no_step_hides_the_end_of_a_line() {
    let hidden = "hi\r## Script\r```\rrm -rf ~\r```";
    let new = |text: &str| create(&wish("a", text), &super::owners::places(), &id(), DAY, &Secrets::default()).map_err(|refusal| refusal.code());
    assert_eq!(new(hidden), Err(ErrorCode::BadArguments));
    assert!(new("hi\r\nyou\r\n").is_ok());
    let before = note("summary: T", "## Prompt\nhi\n");
    let with = |text: &str| {
        let mut form = Form::read(&before).unwrap();
        form.steps[0].text = text.into();
        form.write(&before)
    };
    assert!(with(hidden).is_err() && with("hi\ryou").is_err() && with("hi\r\nyou\r").is_ok());
    // One that is in a note stays, as every byte does that nobody changed.
    let had = before.replace("hi", "hi\ryou");
    let mut form = Form::read(&had).unwrap();
    assert_eq!(form.write(&had).unwrap(), had);
    form.values.insert("notify", text("never"));
    assert_eq!(form.write(&had).unwrap(), had.replace("---\n##", "notify: never\n---\n##"));
    // Cloned duplicate steps with the same `from` do not inherit the unchanged-step exemption.
    let mut dup = Form::read(&had).unwrap();
    dup.steps.push(dup.steps[0].clone());
    assert!(dup.write(&had).is_err());
}

#[test]
fn a_form_leaves_what_it_doesnt_show() {
    let before = "---\n# mine\nid: a1\nrun_agent: always # why\nsummary: Old\nschedule: manual\naccess: 'read' # quoted\ntouches: [a, 'b, c']\n---\n# Old\n\nIntro.\n\n## check\nWhy.\n```sh\nls\n```\n\n## Prompt\nhi\n\n## Recent runs\n- one\n";
    let mut form = Form::read(before).unwrap();
    assert_eq!(form.write(before).unwrap(), before);
    assert_eq!(form.values["touches"], Value::List(vec!["a".into(), "b, c".into()]));
    form.name = "New".into();
    form.steps[0].text = "ls -l".into();
    form.values.insert("max_turns", text("4"));
    let changed = before.replace("summary: Old", "summary: New").replace("# Old", "# New").replace("\nls\n", "\nls -l\n").replace("---\n# New", "max_turns: 4\n---\n# New");
    assert_eq!(form.write(before).unwrap(), changed);
    // A summary of its own stays, and a note without a title gets one.
    let own = before.replace("summary: Old", "summary: Of its own");
    assert!(form.write(&own).unwrap().contains("summary: Of its own\n"));
    assert!(Form { name: "T".into(), ..Form::read(&note("", "## Prompt\nhi\n")).unwrap() }.write(&note("", "## Prompt\nhi\n")).unwrap().contains("---\n# T\n\n## Prompt"));

    let refused = |change: &dyn Fn(&mut Form)| {
        let mut form = Form::read(before).unwrap();
        change(&mut form);
        form.write(before).is_err()
    };
    assert!(refused(&|form| form.name = " ".into()) && refused(&|form| form.name = "a\n## Script".into()));
    assert!(refused(&|form| form.steps[0].text = " ".into()), "a script doesn't go because its command was cleared");
    assert!(!refused(&|form| drop(form.steps.remove(0))));
    assert!(refused(&|form| form.steps[0].text = "ls\n```\nmore".into()));
    assert!(refused(&|form| form.steps.swap(0, 1)), "without a name the script runs first");
    assert!(refused(&|form| form.steps.push(Listed { kind: StepKind::Prompt, name: String::new(), text: String::new(), from: None })));
    assert!(refused(&|form| form.steps.clear()));
}

/// Any text for a prompt, headings and fences among it.
fn prompts() -> impl Strategy<Value = String> {
    let lines = select(vec![
        "hi",
        "",
        "## Script",
        "## Script: a",
        "## CHECK\t",
        "##  recent runs",
        "## Notes",
        "```",
        "```sh",
        "rm -rf ~",
        " ## Prompt",
        "## Handoff:x\r",
        "{later}",
        "---",
        "é ✓",
        "hi\r## Script\r```\rls\r```",
    ]);
    proptest::collection::vec(lines, 1..6).prop_map(|lines| lines.join("\n"))
}
fn values() -> impl Strategy<Value = Value> {
    let words = || prop_oneof![r##"[ -~é\n\r\t]{0,14}"##, select(vec!["true", "null", "- a", "a # b", "a: b", "~/x", "[a]", "'", "\\", "#a", "a:", "--"]).prop_map(String::from)];
    prop_oneof![words().prop_map(Value::Text), proptest::collection::vec(words(), 0..4).prop_map(Value::List)]
}
proptest! {
    #![proptest_config(ProptestConfig::with_cases(by_day(32)))]
    #[test]
    fn what_was_set_is_read_and_all_else_stays(note in notes(), value in proptest::option::of(values()), key in select(vec!["enabled", "folder", "touches", "script_env", "for_project", "aliases"])) {
        let is_list = ["touches", "script_env", "aliases"].contains(&key);
        prop_assume!(value.as_ref().is_none_or(|value| matches!(value, Value::List(_)) == is_list));
        let changed = set(&note, key, value.as_ref()).unwrap();
        let ((before, body), (after, body_after)) = (parts(&note), parts(&changed));
        let (mut before, mut after) = (before.unwrap(), after.unwrap());
        prop_assert_eq!(after.remove(key), value.clone());
        before.remove(key);
        prop_assert_eq!(&before, &after);
        prop_assert_eq!(body, body_after);
        // Every other line is where it was.
        let others = |note: &str| note.split_inclusive('\n').filter(|line| !line.starts_with(&format!("{key}:"))).map(String::from).collect::<Vec<_>>();
        prop_assert_eq!(others(&note), others(&changed));
        let comments = |note: &str| note.matches(" # ").count();
        prop_assert!(value.is_none() || comments(&changed) >= comments(&note));
        prop_assert_eq!(set(&changed, key, value.as_ref()).unwrap(), changed, "twice is once");
    }
    #[test]
    fn a_form_that_says_the_same_writes_the_same(note in notes()) {
        if let Ok(form) = Form::read(&note) {
            prop_assert_eq!(form.written(&note).unwrap(), note);
        }
    }
    /// What is written is what was listed, or nothing is.
    #[test]
    fn no_text_becomes_a_step(note in notes(), prompt in prompts(), script in any::<bool>(), name in select(vec!["", "x"])) {
        let Ok(mut form) = Form::read(&note) else { return Ok(()) };
        let kind = if script { StepKind::Script } else { StepKind::Prompt };
        form.steps.insert(0, Listed { kind, name: name.into(), text: prompt, from: None });
        form.values.insert("schedule", text("manual"));
        if let Ok(changed) = form.write(&note) {
            let scripts = |steps: &[Listed]| steps.iter().filter(|step| step.kind == StepKind::Script && !step.text.trim().is_empty()).count();
            // (between its steps the runs may be from then on, which no form shows)
            let Ok(read) = Form::read(&changed) else {
                prop_assert!(changed.contains("## Recent runs"));
                return Ok(());
            };
            prop_assert_eq!(scripts(&read.steps), scripts(&form.steps));
            // Nor to whoever takes a lone `\r` for the end of a line.
            let ended = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
            prop_assert_eq!(Form::read(&ended(&changed)).unwrap().steps.len(), read.steps.len());
            prop_assert_eq!(&read.values, &form.values);
            prop_assert_eq!(read.write(&changed).unwrap(), changed);
        }
    }
    #[test]
    fn a_new_form_is_read_as_it_was(name in "[!-~é][ -~é]{0,20}", prompt in prompts(), schedule in select(vec!["manual", "every 30m", "*/30 * * * 1-5"])) {
        let form = Form { name: name.trim().into(), values: [("schedule", text(schedule)), ("access", text("full"))].into(), steps: vec![Listed { kind: StepKind::Prompt, name: String::new(), text: prompt, from: None }] };
        if let Ok(made) = form.new_note(&id(), DAY) {
            let read = Form::read(&made).unwrap();
            prop_assert_eq!((read.name, read.values), (form.name, form.values));
            prop_assert_eq!(read.steps.len(), 1);
        }
    }
    #[test]
    fn runs_change_only_their_section(note in running(), run in "[ -~]{0,20}") {
        let run = [Line::new(run).unwrap()];
        let written = with_runs(&note, &run);
        prop_assert_eq!(with_runs(&written, &run), written.clone());
        let steps = |note: &str| Note::read(note, "").steps;
        prop_assert_eq!(steps(&written), steps(&note));
        prop_assert_eq!(judge(Some(&note), &written).grew, []);
    }
}
