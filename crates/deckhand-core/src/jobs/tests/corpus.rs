//! The window's form and this one write the same bytes (`window/defaults/tests/jobs_steps.test.ts` makes the cases).

use deckhand_files::parsers::frontmatter::Value;
use deckhand_protocol::command::automation::StepKind;
use serde::Deserialize;

use super::super::{Form, Listed, Note};

#[derive(Deserialize)]
struct Case {
    note: String,
    /// What the rest is about: a note without it can't be listed.
    #[serde(flatten)]
    listed: Option<Edited>,
}
#[derive(Deserialize)]
struct Edited {
    filled: bool,
    read: Vec<Said>,
    steps: Vec<Said>,
    untouched: bool,
    access: String,
    out: String,
    ok: bool,
}
#[derive(Deserialize)]
struct Said {
    kind: String,
    name: String,
    text: String,
    from: usize,
}
fn listed(steps: &[Said]) -> Vec<Listed> {
    let kind = |kind: &str| match kind {
        "script" => StepKind::Script,
        "prompt" => StepKind::Prompt,
        "follow-up" => StepKind::FollowUp,
        "handoff" => StepKind::Handoff,
        other => panic!("no kind of step: {other}"),
    };
    steps.iter().map(|step| Listed { kind: kind(&step.kind), name: step.name.clone(), text: step.text.clone(), from: step.from.checked_sub(1) }).collect()
}
fn cases() -> Vec<Case> {
    serde_json::from_str(include_str!("../../../../../tests/job-notes/cases.json")).unwrap()
}

#[test]
fn it_writes_what_the_window_writes() {
    let (mut unlisted, mut saved, mut untouched, mut filled, mut empty_handoffs) = (0, 0, 0, 0, 0);
    for (nth, Case { note, listed: edited }) in cases().into_iter().enumerate() {
        let Some(case) = edited else {
            assert!(Form::read(&note).is_err(), "{nth}: it can't be listed\n{note}");
            unlisted += 1;
            continue;
        };
        let mut form = Form::read(&note).unwrap_or_else(|why| panic!("{nth}: {why}\n{note}"));
        assert_eq!(form.steps, listed(&case.read), "{nth}: the steps of\n{note}");
        form.steps = listed(&case.steps);
        form.values.insert("access", Value::Text(case.access));
        assert_eq!(form.written(&note).unwrap(), case.out, "{nth}: of\n{note}");
        (untouched, filled) = (untouched + usize::from(case.untouched), filled + usize::from(case.filled));

        // An empty Handoff that nobody touched: the window can't say so before, and the core refuses it.
        let why = form.write(&note).err();
        let is_empty_handoff = case.untouched && case.ok && why.as_ref().is_some_and(|why| why.contains("has nothing in it"));
        empty_handoffs += usize::from(is_empty_handoff);
        assert_eq!(why.is_none(), case.ok && !is_empty_handoff, "{nth}: {why:?}\n{}", case.out);
        if why.is_some() {
            continue;
        }
        saved += 1;
        let runs: Vec<_> = Note::read(&case.out, "").steps.into_iter().map(|step| (step.kind, step.name, step.text)).collect();
        let should: Vec<_> = form.steps.iter().filter(|step| !step.text.trim().is_empty()).map(|step| (step.kind, step.name.trim().to_owned(), step.text.trim().to_owned())).collect();
        assert_eq!(runs, should, "{nth}: what runs");
    }
    assert!(unlisted == 19 && saved > 50 && untouched > 0 && filled > 0, "{unlisted} {saved} {untouched} {filled}");
    assert_eq!(empty_handoffs, 0);
}
