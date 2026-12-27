//! What a note says: what runs in which order, when, and with what, or why it can't.

use deckhand_protocol::{
    command::automation::{JobAccess, JobNotify, StepKind},
    text::unseen,
};
use proptest::prelude::*;

use super::{super::*, *};

/// Why a note with this doesn't run. Empty: it does.
fn why(front: &str, body: &str) -> String {
    let read = Note::read(&note(front, body), "file");
    let told = read.told(&Secrets::default());
    assert_eq!(read.is_broken(), told.broken.is_some());
    told.broken.map(|why| why.to_string()).unwrap_or_default()
}
fn kinds(body: &str) -> Vec<(StepKind, String)> {
    Note::read(&note("access: full", body), "file").steps.into_iter().map(|step| (step.kind, step.text)).collect()
}

#[test]
fn a_whole_note() {
    let front = "enabled: true\nhours: 22-6\nfolder: ~/work\nfor_project: atlas\naccess: full\nnotify: attention\ntouches: [a, \"b, c\"]\nmodel: a/b:high\nmax_cost: $0.50\ntimeout: 90s\n\
        max_turns: 40\nscript_timeout: 5m\nscript_env: GH_TOKEN\nrun_agent: always\nmax_sessions: 20\nhandoff_model: c/d\nstatus: active # of the vault";
    let body = "# Morning triage\n\n## Script\nWhy:\n```sh\n# not a title\ngh pr list\n```\n## Prompt\nSay so.\n## Output format\n- a list\n\n## Handoff\nFix {key}.\n## Recent runs\n- one\n";
    let read = Note::read(&note(front, body), "file");
    let told = read.told(&Secrets::default());
    assert_eq!((told.broken, told.warnings, told.name.as_str(), told.schedule.as_str()), (None, vec![], "Morning triage", "manual"));
    assert_eq!((read.id.as_ref().unwrap().to_string(), read.enabled, read.schedule.as_ref(), read.hours), ("a1".into(), true, Some(&Schedule::Manual), Some((22, 6))));
    assert_eq!((&*read.folder, &*read.for_project, read.access, read.notify), ("~/work", "atlas", JobAccess::Full, JobNotify::Attention));
    assert_eq!((&read.touches[..], &read.script_env[..]), (&["a".into(), "b, c".into()][..], &["GH_TOKEN".into()][..]));
    assert_eq!((&*read.model, &*read.handoff_model, read.runs_unchanged), ("a/b:high", "c/d", true));
    assert_eq!((read.run_usd, read.run_seconds, read.run_turns, read.script_seconds, read.sessions), (Some(0.5), Some(90), Some(40), Some(300), Some(20)));
    let steps = [(StepKind::Script, "# not a title\ngh pr list"), (StepKind::Prompt, "Say so.\n## Output format\n- a list"), (StepKind::Handoff, "Fix {key}.")];
    assert_eq!(read.steps.iter().map(|step| (step.kind, &*step.text)).collect::<Vec<_>>(), steps);
    assert_eq!((told.note.steps, told.note.prompt.unwrap().as_str()), (3, "Say so. ## Output format - a list"));
    assert_eq!(Note::read(&note(front, body).replace('\n', "\r\n"), "file"), read, "line ends mean nothing");
}

#[test]
fn what_isnt_there_has_a_default() {
    let read = Note::read(&note("notify:\nenabled:", "## Prompt\nhi\n"), "file");
    assert!(!read.enabled && !read.is_broken(), "it is off until somebody says otherwise");
    assert_eq!((&*read.folder, read.access, read.notify, read.run_usd, read.hours, read.sessions), ("~", JobAccess::Read, JobNotify::Always, None, None, None));
    let name = |front: &str, body: &str| Note::read(&note(front, body), "file").told(&Secrets::default()).name.to_string();
    assert_eq!([name("", "# T\n"), name("summary: 'it''s' # c", "## Prompt\n# T\n"), name("", "## Prompt\nhi\n")], ["T", "it's", "file"], "a title stands before the sections");
}

#[test]
fn whatever_isnt_understood_is_said() {
    let hi = "## Prompt\nhi\n";
    let steps_13: String = (0..13).map(|at| format!("## Prompt: s{at}\nhi\n")).collect();
    for (front, body, said) in [
        ("", hi, ""),
        // Approval is of what the note says, and nothing that a note says is one.
        ("approved: true", hi, "`approved` is no setting"),
        ("approved_hash: x", hi, "no setting"),
        ("approval: yes", hi, "no setting"),
        ("aproved: true", hi, "no setting"),
        ("model: [a/b, c/d]", hi, "one value"),
        ("touches:\n  - a", hi, "indented"),
        ("touches: [a, [b]]", hi, "nested"),
        ("notify: |\n", hi, "only plain values"),
        ("notify: never\nnotify: always", hi, "twice"),
        ("enabled: yes", hi, "`enabled`"),
        ("schedule: every 30s", hi, "at least 1m"),
        ("schedule: ''", hi, "`schedule`"),
        ("hours: 7-24", hi, "`hours`"),
        ("hours: 07-22", hi, ""),
        ("folder: work/api", hi, "`folder`"),
        ("folder: ~ada/api", hi, "`folder`"),
        ("access: write", hi, "`access`"),
        ("access: workspace", hi, "isn't possible yet"),
        ("worktree: true", hi, "isn't possible yet"),
        ("worktree: false", hi, ""),
        ("notify: maybe", hi, "`notify`"),
        ("max_cost: 0", hi, "`max_cost`"),
        ("max_cost: inf", hi, "`max_cost`"),
        ("timeout: 20", hi, "`timeout`"),
        ("max_turns: -1", hi, "`max_turns`"),
        ("max_sessions: 21", hi, "`max_sessions`"),
        ("run_agent: never", hi, "`run_agent`"),
        ("model: opus", hi, "`model`"),
        ("handoff_model: --yolo/x", hi, "`handoff_model`"),
        ("script_env: [A B]", hi, "only names"),
        ("script_env: [DECKHAND_CONTROL_TOKEN]", hi, "Deckhand's own"),
        ("", "", "nothing to do"),
        ("", "## Prompt\n\n", "nothing to do"),
        ("", "## Script\n```sh\nls\n```\n## Check\n```sh\nls\n```\n", "means the same"),
        ("", "## Prompt: prev\nhi\n", "in braces"),
        ("", "## Prompt: a\nhi\n## Prompt: A\nhi\n", "same name"),
        ("", &steps_13, "more than 12"),
        ("", &steps_13[..steps_13.len() - "## Prompt: s12\nhi\n".len()], ""),
        ("", "## Follow-up\nhi\n## Prompt\nhi\n", "step 1 goes on with a Prompt"),
        ("", "## Prompt\nhi\n## Prompt\n\n", "step 2 has nothing in it"),
        ("", "## Prompt: a\nhi\n## Script\nls\n", "step 2 has nothing in it"),
        ("", "## Prompt: a\nUse { {B}.\n## Prompt: b\nhi\n", "step 1 names itself or a later step"),
        ("", "## Prompt: a\nhi\n## Prompt: b\nUse {a} and {out}.\n", ""),
        ("", "## Script: a\n```\necho {b}\n```\n## Prompt: b\nhi\n", ""),
        ("access: full", "## Handoff\nhi\n", "there is none"),
        ("access: full", "## Handoff\n\n## Prompt\nhi\n", "has nothing in it"),
        ("access: full", "## Handoff: a\nhi\n## Prompt\nhi\n", "has to be the last"),
        ("access: full", "## Prompt\nhi\n## Handoff\nhi\n", ""),
        ("", "## Prompt\nhi\n## Handoff\nhi\n", "needs `access: full`"),
        ("", "## Script\n```\nls\n```\n## Handoff\nhi\n", ""),
    ] {
        let why = why(front, body);
        assert!(if said.is_empty() { why.is_empty() } else { why.contains(said) }, "{front:?} {body:?}: {why:?}");
    }
    for (text, said) in
        [("# no keys\n", "doesn't begin with frontmatter"), ("---\nid: a1\n", "frontmatter"), ("---\nschedule: manual\n---\n## Prompt\nhi\n", "no `id`"), ("---\nid: ../x\n---\n", "`id`")]
    {
        assert!(Note::read(text, "f").told(&Secrets::default()).broken.unwrap().as_str().contains(said), "{text:?}");
    }
    let id = |id: &str| Note::read(&format!("---\nid: {id}\nschedule: manual\n---\n{hi}"), "f").is_broken();
    assert_eq!([id(&"a".repeat(64)), id(&"a".repeat(65)), id("-a"), id("A")], [false, true, true, true]);
    let model = |bytes: usize| why(&format!("model: a/{}", "b".repeat(bytes - 2)), hi).is_empty();
    assert_eq!([model(256), model(257)], [true, false]);
}

#[test]
fn a_plain_note_runs_in_one_order_and_any_other_as_it_is_written() {
    use StepKind::{Handoff, Prompt, Script};
    let order = |body: &str| kinds(body).into_iter().map(|(kind, _)| kind).collect::<Vec<_>>();
    let written = "## Handoff\nh\n## Prompt\np\n## Script\n```\ns\n```\n";
    assert_eq!(order(written), [Script, Prompt, Handoff]);
    assert_eq!(order(&written.replace("## Handoff\nh\n", "").replace("## Script", "## Script: a")), [Prompt, Script]);
    let warns = |body: &str| Note::read(&note("", body), "f").told(&Secrets::default()).warnings.len();
    assert_eq!([warns("## Prompt\np\n## Script\n```\ns\n```\n"), warns("## Script\n```\ns\n```\n## Prompt\np\n")], [1, 0]);
    // Only the first command between two lines of ``` runs, and a step without one is left out.
    assert_eq!(kinds("## Check\nWhy.\n```sh\na\n```\n```\nb\n```\n"), [(Script, "a".into())]);
    assert_eq!((kinds("## Script\nls\n## Prompt\np\n"), warns("## Script\nls\n## Prompt\np\n")), (vec![(Prompt, "p".into())], 1));
    // What isn't exactly a step's heading is what the step above it says.
    for prose in ["## Prompts", "## Followup", "## Script: what to run", "## Script:", "## Prompt: 12", "### Script", " ## Script", "##Script"] {
        assert_eq!(kinds(&format!("## Prompt\np\n{prose}\nq\n")), [(Prompt, format!("p\n{prose}\nq"))], "{prose}");
    }
}

#[test]
fn what_does_nothing_is_warned_of() {
    let warns = |front: &str, body: &str| Note::read(&note(front, body), "f").told(&Secrets::default()).warnings.len();
    let (prompt, script) = ("## Prompt\np\n", "## Script\n```\ns\n```\n");
    for (front, body, many) in [
        ("script_timeout: 5m", prompt, 1),
        ("script_env: [A]", prompt, 1),
        ("script_env: []", prompt, 0),
        ("script_env: [A]", script, 0),
        ("max_sessions: 2", prompt, 1),
        ("schedule: every 29m", prompt, 1),
        ("schedule: every 30m", prompt, 0),
        ("schedule: '*/20 * * * *'", prompt, 1),
        ("schedule: '0,30 * * * *'", prompt, 0),
        ("schedule: '0,45 * * * *'", prompt, 1),
        ("schedule: '0,45 9 * * *'", prompt, 0),
        ("schedule: '0,45 23,0 * * *'", prompt, 1),
    ] {
        assert_eq!(warns(front, body), many, "{front} {body}");
    }
}

#[test]
fn a_schedule_is_one_of_four() {
    let read = |text: &str| Schedule::read(text);
    assert_eq!([read(" manual "), read("every 2h"), read("every 1m")].map(Result::unwrap), [Schedule::Manual, Schedule::Every(7_200), Schedule::Every(60)]);
    assert_eq!(read("at 2027-01-31 09:00").unwrap(), Schedule::At(jiff::civil::date(2027, 1, 31).at(9, 0, 0, 0)));
    let Ok(Schedule::Cron(cron)) = read("*/20 9-17/4 1,31 * 5-7") else { panic!("it is cron") };
    let bits = |of: &[u32]| of.iter().fold(0_u64, |all, bit| all | 1 << bit);
    assert_eq!((cron.minutes, cron.hours, cron.days, cron.months), (bits(&[0, 20, 40]), bits(&[9, 13, 17]), bits(&[1, 31]), 0b1_1111_1111_1110));
    assert_eq!((cron.weekdays, cron.any_day, cron.any_weekday), (bits(&[5, 6, 0]), false, false), "0 and 7 are Sunday");
    let Ok(Schedule::Cron(cron)) = read("5/20 * */2 * *") else { panic!("it is cron") };
    assert_eq!((cron.minutes, cron.any_day, cron.any_weekday), (bits(&[5, 25, 45]), false, true), "only a bare * leaves a day open");
    for bad in [
        "",
        "always",
        "every",
        "every 0m",
        "every 59s",
        "every -5m",
        "every 99999999999d",
        "at 2027-02-29 09:00",
        "at 2027-1-31 09:00",
        "at 2027-01-31 24:00",
        "at 2027-01-31T09:00",
        "* * * *",
        "* * * * * *",
        "60 * * * *",
        "* 24 * * *",
        "* * 0 * *",
        "* * * 13 *",
        "* * * * 8",
        "5-1 * * * *",
        "*/0 * * * *",
        "a * * * *",
        "1- * * * *",
        ", * * * *",
        "+1 * * * *",
        "99999999999 * * * *",
    ] {
        assert!(read(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_secret_is_hidden_before_anything_is_cut() {
    let key = "-----first line of it\r\nsecond-line\nab\n  third one  ";
    let secrets = Secrets::new([SECRET, key, "abab", "ab"]);
    let word = concat!("[REDA", "CTED]");
    for (text, shown) in [
        (format!("a {SECRET} b"), format!("a {word} b")),
        ("it said second-line, and third one".into(), format!("it said {word}, and {word}")),
        ("abababab x ab".into(), format!("{word} x ab")),
        // With a character in it that nobody sees, or a color.
        ("hunter2\u{200b}-and-more".into(), word.into()),
        ("hunter2\u{1b}[31m-and-more".into(), word.into()),
    ] {
        assert_eq!(secrets.hide(&text), shown, "{text:?}");
    }
    assert!(!format!("{secrets:?}").contains("hunter"));

    // In a title, a prompt, a schedule, a model, and in what is wrong with a key.
    let long = "x".repeat(230);
    let read = Note::read(&note(&format!("schedule: {SECRET}\nmodel: a/{SECRET}\n{SECRET}: 1"), &format!("# {SECRET}\n## Prompt\n{long} {SECRET}\n")), "f");
    let told = format!("{:?}", read.told(&secrets));
    assert!(!told.contains("hunter") && told.contains("is no setting") && told.contains(&long), "{told}");
}

#[test]
fn each_line_of_a_value_is_hidden_wherever_it_ends() {
    let word = concat!("[REDA", "CTED]");
    for value in ["first-value\rsecond-value", "first-value\r\nsecond-value", "first-value\nsecond-value", "\rfirst-value\r\r  second-value\r"] {
        let secrets = Secrets::new([value]);
        for line in ["first-value", "second-value"] {
            assert_eq!(secrets.hide(&format!("it said {line}.")), format!("it said {word}."), "of {value:?}");
        }
    }
    // White space is no secret, and what is said twice is looked for once.
    let secrets = Secrets::new(["a-key\n    \nits-end", "    ", "\n\n\n\n"]);
    assert_eq!(secrets.hide("if so:\n    this\n\n\n\n    \nits-end"), format!("if so:\n    this\n\n\n\n    \n{word}"));
    assert_eq!(format!("{:?}", Secrets::new(["same", "same", "same\nsame", " same"])), "Secrets(3)");
}

#[test]
fn a_value_in_a_token_doesnt_break_its_shape() {
    let word = concat!("[REDA", "CTED]");
    let secrets = Secrets::new(["prod", "1234", "é-é-é"]);
    let token = concat!("gh", "p_prod1234567890abcdef");
    assert_eq!(secrets.hide(&format!("in prod with {token}, then")), format!("in {word} with {word}, then"));
    assert_eq!(secrets.hide(&format!("{token}-prod.")), format!("{word}."));
    // One that begins before a token or ends after it is hidden with it.
    assert_eq!(Secrets::new([&*format!("x {}", &token[..9]), "cdef y"]).hide(&format!("a x {token} y b")), format!("a {word} b"));
    // A token immediately following a known literal is hidden too once the literal becomes a word boundary.
    assert_eq!(secrets.hide(concat!("prodgh", "p_abcdefghij")), format!("{word}{word}"));
    assert_eq!(secrets.hide("é-é-é-é é-é"), format!("{word} é-é"), "each place where it begins");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(by_day(32)))]
    #[test]
    fn no_part_of_a_secret_is_left(before in ".{0,12}", after in ".{0,12}", secret in "[!-~]{4,12}", other in "[!-~]{4,12}") {
        let secrets = Secrets::new([&*secret, &*other]);
        let overlapping = format!("{before}{secret}{}{after}", &other[1..]);
        let hidden = secrets.hide(&overlapping);
        prop_assume!(![&secret, &other].iter().any(|it| concat!("[REDA", "CTED]").contains(&***it)));
        let around = format!("{before}\0{after}").chars().filter(|c| !unseen(*c)).collect::<String>();
        prop_assume!(!around.contains(&secret));
        prop_assert!(!hidden.contains(&secret), "{hidden:?}");
    }
    /// Whatever somebody writes is read, and never as more than it is.
    #[test]
    fn any_text_is_read(text in "(---\n)?([a-z_]{0,8}: ?.{0,12}\n){0,4}(---\n)?(## (Script|Prompt|Handoff):?.{0,6}\n(```)?.{0,9}\n){0,4}") {
        let read = Note::read(&text, "f");
        prop_assert!(read.id.is_some() || read.is_broken());
        prop_assert!(read.schedule.is_some() || read.is_broken());
        _ = (read.told(&Secrets::default()), judge(None, &text), Form::read(&text));
    }
}
