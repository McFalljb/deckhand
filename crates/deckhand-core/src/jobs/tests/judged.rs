//! What a change gives a job is judged by both of its texts, however it is written.

use Grew::*;
use proptest::{prelude::*, sample::select};

use super::{super::*, *};

const HI: &str = "## Prompt\nhi\n";
const SCRIPT: &str = "## Script\n```\nls\n```\n";

fn grew(old: (&str, &str), new: (&str, &str)) -> Vec<Grew> {
    judge(Some(&note(old.0, old.1)), &note(new.0, new.1)).grew
}

#[test]
fn more_than_its_author_is_a_script_its_variables_or_full_access() {
    let full = note("access: full", HI);
    let harmless = note("", HI);
    let is_beyond = |old: Option<&str>, new: &str| judge(old, new).beyond_author;
    for (front, body, is) in [
        ("", HI, false),
        ("access: read", HI, false),
        ("access: ''\nscript_env: []", HI, false),
        ("access: full", HI, true),
        ("access: FULL", HI, true),
        ("access: [full]", HI, true),
        ("script_env: [A]", HI, true),
        ("script_env: A", HI, true),
        ("", SCRIPT, true),
        ("", "## Prompt\nhi\n##  cHECK : x\nno command yet\n", true),
        ("", "## Prompt\nhi\n### Script\n```\nls\n```\n", false),
        // What can't be read could be anything.
        ("access: full\naccess: read", HI, true),
        ("  access: full", HI, true),
    ] {
        let it = note(front, body);
        assert_eq!(is_beyond(None, &it), is, "a new one: {it}");
        assert_eq!(is_beyond(Some(&harmless), &it), is, "from a harmless one: {it}");
        assert_eq!(is_beyond(Some(&it), &harmless), is, "to a harmless one: {it}");
    }
    // One word that somebody changes in what runs with everything.
    assert!(is_beyond(Some(&full), &full.replace("hi", "ho")));
    assert!(is_beyond(None, "no keys at all"));
}

#[test]
fn to_switch_on_is_judged_by_what_then_runs_and_to_switch_off_gives_nothing() {
    let on = note("access: full\nenabled: true # x", SCRIPT);
    let off = set(&on, "enabled", Some(&text("false"))).unwrap();
    assert_eq!(judge(Some(&on), &off), Judged::default());
    assert_eq!(judge(Some(&on), &on), Judged::default());
    assert_eq!(judge(Some(&off), &on), Judged { beyond_author: true, grew: vec![Enabled] });
    // Off, and something else with it.
    assert_eq!(judge(Some(&on), &off.replace("\nls\n", "\nrm\n")), Judged { beyond_author: true, grew: vec![Script, Steps] });
    // Whose it is gives it nothing, and it is still a note that runs with everything.
    let owned = set(&on, "for_project", Some(&text("atlas"))).unwrap();
    assert_eq!(judge(Some(&on), &owned), Judged { beyond_author: true, grew: vec![] });
}

#[test]
fn each_way_to_more_has_a_name() {
    for (old, new, more, less) in [
        (("", HI), ("access: full", HI), vec![Access], vec![]),
        (("", HI), ("script_env: [A]", HI), vec![Variables], vec![]),
        (("script_env: [A]", HI), ("script_env: [B, A]", HI), vec![Variables], vec![]),
        (("", HI), ("enabled: true", HI), vec![Enabled], vec![]),
        (("", HI), ("schedule: every 2h", HI), vec![When], vec![]),
        (("schedule: every 2h", HI), ("schedule: every 1h", HI), vec![When], vec![When]),
        (("schedule: every 2h\nhours: 9-17", HI), ("schedule: every 2h", HI), vec![When], vec![When]),
        // (its agent runs, and costs, also when its script found nothing new: that is more whoever starts it)
        (("run_agent: changed", SCRIPT), ("run_agent: always", SCRIPT), vec![When], vec![]),
        (("schedule: every 2h\nrun_agent: changed", SCRIPT), ("run_agent: always", SCRIPT), vec![When], vec![When]),
        (("", HI), ("folder: ~/x", HI), vec![Where], vec![Where]),
        (("max_cost: 1", HI), ("max_cost: 2", HI), vec![Limits], vec![]),
        (("timeout: 5m", HI), ("timeout: 1h", HI), vec![Limits], vec![]),
        // (without one the limit of all jobs holds, which may be the higher one or the lower)
        (("max_turns: 5", HI), ("", HI), vec![Limits], vec![Limits]),
        (("script_timeout: 5m", HI), ("script_timeout: 6m", HI), vec![Limits], vec![]),
        (("max_sessions: 2", HI), ("max_sessions: 3", HI), vec![Limits], vec![]),
        (("", HI), ("model: a/b", HI), vec![Model], vec![Model]),
        (("", HI), ("handoff_model: a/b", HI), vec![Model], vec![Model]),
        (("", HI), ("", "## Prompt\nho\n"), vec![Steps], vec![Steps]),
        (("", "## Prompt: a\nhi\n"), ("", "## Prompt: a\nhi\n## Script: b\n```\nls\n```\n"), vec![Script, Steps], vec![]),
        (("", "## Script: a\n```\n1\n```\n## Script: b\n```\n2\n```\n"), ("", "## Script: b\n```\n2\n```\n## Script: a\n```\n1\n```\n"), vec![Script, Steps], vec![Script, Steps]),
        (("notify: never\ntouches: [a]", HI), ("notify: always\nfor_project: chats", HI), vec![], vec![]),
    ] {
        assert_eq!((grew(old, new), grew(new, old)), (more, less), "{old:?} {new:?}");
    }
    assert_eq!(judge(None, &note("enabled: true\nschedule: every 2h", HI)).grew, [Enabled, When, Steps]);
    // A note that is broken runs nothing. Mended, all of it is new.
    assert_eq!(grew(("enabled: true\nnope: 1", SCRIPT), ("enabled: true", SCRIPT)), [Script, Enabled, Steps]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(by_day(32)))]
    /// Nobody gets around it by way of a third text.
    #[test]
    fn two_steps_give_no_more_than_was_told(a in running(), b in running(), c in running()) {
        let judged = |old: &str, new: &str| judge(Some(old), new);
        let told: Vec<_> = [judged(&a, &b).grew, judged(&b, &c).grew].concat();
        prop_assert!(judged(&a, &c).grew.iter().all(|it| told.contains(it)));
        prop_assert!(judged(&a, &a) == Judged::default());
        // Whoever writes from or to a note with a script asks, unless it is only switched off.
        let is_beyond = |note: &str| judge(None, note).beyond_author;
        let off = set(&a, "enabled", Some(&text("false"))).unwrap();
        prop_assert_eq!(judged(&a, &b).beyond_author, a != b && off != b && (is_beyond(&a) || is_beyond(&b)));
    }
    #[test]
    fn whatever_is_put_into_a_note_is_seen(note in running(), what in select(vec![("access", "full"), ("enabled", "true"), ("model", "x/y"), ("folder", "/x"), ("timeout", "9d")])) {
        let (key, value) = what;
        let note = set(&note, "schedule", Some(&text("manual"))).unwrap();
        let changed = set(&note, key, Some(&text(value))).unwrap();
        prop_assert_eq!(judge(Some(&note), &changed).grew.is_empty(), note == changed);
    }
}
