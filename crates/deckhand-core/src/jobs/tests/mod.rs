//! What a job's note means, and what a change leaves of it. `tests/job-notes/cases.json` is the window's word for the steps.

mod change;
mod clock;
mod commands;
mod corpus;
mod desk;
mod due;
mod exec;
mod handoff;
mod judged;
mod owners;
mod reading;

use deckhand_files::parsers::frontmatter::Value;
use proptest::{prelude::*, sample::select};

/// A note with these lines in its frontmatter besides what every job needs.
fn note(front: &str, body: &str) -> String {
    let front = if front.is_empty() { String::new() } else { format!("{front}\n") };
    let schedule = if front.contains("schedule:") { "" } else { "schedule: manual\n" };
    format!("---\nid: a1\n{schedule}{front}---\n{body}")
}
fn text(value: &str) -> Value {
    Value::Text(value.into())
}

const SECRET: &str = "hunter2-and-more";

/// So many cases by day. A long test says more with `PROPTEST_CASES`.
fn by_day(few: u32) -> u32 {
    match ProptestConfig::default().cases {
        256 => few,
        many => many,
    }
}
#[test]
#[ignore = "the same for long: many more notes"]
fn each_at_length() {
    let done = std::process::Command::new(std::env::current_exe().unwrap()).arg("jobs::tests::").env("PROPTEST_CASES", "2000").status().unwrap();
    assert!(done.success(), "{done}");
}

/// Notes as people write them, with either line end: comments, keys in any order, quotes, prose, steps and runs.
fn notes() -> impl Strategy<Value = String> {
    let front = [
        "enabled: true # since May",
        "schedule: \"0 7 * * 1-5\" # weekdays",
        "folder: ~/work/api",
        "for_project: 'it''s mine' # who",
        "access: full",
        "notify: attention",
        "# a comment: of its own",
        "",
        "model: a/b",
        "touches: [a, \"b, c\"] # both",
        "script_env: [GH_TOKEN]",
        "max_cost: $0.50",
        "timeout: 20m",
        "status: active",
        "run_agent: always",
        "summary: A job",
        "summary: ' Nightly '",
        "aliases: old\u{a0} # who",
    ];
    let steps = [
        "Prose.\n",
        "## Notes\nOf nobody.\n",
        "## Script\n```sh\ngh pr list\n```\nWhy.\n",
        "## Check: old\n```\nls\n```\n",
        "## Prompt\nSay so.\n\n",
        "## Prompt: tell\nUse {prev}.\n",
        "##  follow-up \nGo on.\n",
        "## Handoff\nFix {key}.\n",
        "## Recent runs\n<!-- ours -->\n- one\n\n",
    ];
    let key = |line: &str| line.split(':').next().unwrap_or_default().to_owned();
    let front = proptest::collection::vec(select(front.to_vec()), 0..8).prop_map(move |lines| {
        let mut seen = std::collections::BTreeSet::new();
        lines.into_iter().filter(|line| line.is_empty() || line.starts_with('#') || seen.insert(key(line))).map(|line| format!("{line}\n")).collect::<String>()
    });
    let body = proptest::collection::vec(select(steps.to_vec()), 0..5).prop_map(|steps| steps.concat());
    let title = select(vec!["# A job\n\n", ""]);
    (front, title, body, any::<bool>(), any::<bool>()).prop_map(|(front, title, body, is_windows, has_end)| {
        let note = format!("---\nid: a1\n{front}---\n{title}{body}");
        let note = if has_end { note } else { note.trim_end_matches('\n').into() };
        if is_windows { note.replace('\n', "\r\n") } else { note }
    })
}
/// Notes that can run, of few parts, so that two of them often differ in one.
fn running() -> impl Strategy<Value = String> {
    let keys = [
        select(vec!["", "enabled: true"]),
        select(vec!["", "access: full"]),
        select(vec!["", "max_cost: 1", "max_cost: 2"]),
        select(vec!["", "folder: ~/x"]),
        select(vec!["", "schedule: every 1h", "schedule: every 2h"]),
        select(vec!["", "script_env: [A]", "script_env: [A, B]"]),
        select(vec!["", "run_agent: always"]),
    ];
    let all = ["## Prompt: a\nhi\n", "## Prompt: b\nho\n## Recent runs\n- one\n", "## Script: c\n```\nls\n```\n", "## Script: d\n```\nrm\n```\n"];
    let steps = proptest::sample::subsequence(all.to_vec(), 1..4).prop_shuffle();
    (keys, steps).prop_map(|(keys, steps)| {
        let front: Vec<_> = keys.into_iter().filter(|key| !key.is_empty()).collect();
        note(&front.join("\n"), &steps.concat())
    })
}
