//! A hook can switch modes but cannot lower a bypass warning for this program. A new conversation is not a new program.

use super::Claude;
use crate::{activity, harness, model::Model};
use deckhand_protocol::{
    command::agents::{PanelRow, Tone},
    number::Count,
    text::Line,
    view::{AgentPanel, AgentTab},
};

fn word(it: &str) -> bool {
    (1..=32).contains(&it.len()) && it.bytes().all(|b| b.is_ascii_alphabetic())
}

pub(super) fn launch(flags: &[String]) -> Option<Line> {
    let mut mode = None;
    for (i, flag) in flags.iter().enumerate() {
        if matches!(flag.as_str(), "--dangerously-skip-permissions" | "--dangerously-skip-permissions=true") {
            return Some(Line::cleaned("bypassPermissions"));
        }
        let arg = if flag == "--permission-mode" { flags.get(i + 1).map(String::as_str) } else { flag.strip_prefix("--permission-mode=") };
        if let Some(value) = arg.filter(|it| word(it)) {
            mode = Some(Line::cleaned(value));
        }
    }
    mode
}

pub(super) fn valid(it: &Line) -> bool {
    word(it.as_str())
}

pub(super) fn show(model: &Model, tab: &mut AgentTab) {
    let Some(it) = harness::started(model, tab.agent).filter(|it| activity::is_at(model, tab.agent, it.child)) else { return };
    let launched = it.applied.permission_mode.as_ref().map(Line::as_str);
    let report = model[Claude].runs.get(&tab.agent).and_then(|run| run.mode(it.child));
    let mode = if launched == Some("bypassPermissions") { launched } else { report.or(launched) };
    let (label, tone) = match mode {
        None | Some("default") => return,
        Some("plan") => ("Plan", Tone::Neutral),
        Some("acceptEdits") => ("Accept edits", Tone::Neutral),
        Some("dontAsk") => ("Don't ask", Tone::Neutral),
        Some("bypassPermissions") => ("Bypass permissions", Tone::Danger),
        Some(other) => (other, Tone::Warning),
    };
    let row = PanelRow {
        id: Line::cleaned("mode"),
        text: Line::cleaned(label),
        tone: Some(tone),
        subtitle: None,
        started: None,
        ended: None,
        title: None,
        badge: None,
        indent: None,
        heading: None,
        collapsed: None,
        group: None,
        copy: None,
        opens: None,
        chips: None,
        actions: None,
        progress: None,
        progress_tone: None,
        cost: None,
        details: None,
    };
    tab.panels.get_or_insert_default().push(AgentPanel { panel: Line::cleaned("permissions"), title: Line::cleaned("Permission mode"), rev: Count::default(), rows: vec![row] });
}
