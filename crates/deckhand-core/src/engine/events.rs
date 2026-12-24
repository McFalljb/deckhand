//! What happened, for whoever listens, and for those who missed some of it. What is so now is in the views.

use std::collections::VecDeque;

use deckhand_protocol::{
    caller::Caller,
    command::CommandName,
    error::ErrorCode,
    id::{ProjectId, SessionId, TabId},
    json::Typed,
    message::{CommandEvent, Event, Final, Happened, Missed, WithRefusal, write},
    number::{Count, Serial},
    text::{HarnessId, Wall},
    version::OrNew,
};
use serde_json::Value;

use super::{Own, command::only_looks, links::Link, requests::Asked};
use crate::{
    limits::{EVENTS_KEPT_BYTES_MAX, EVENTS_KEPT_MAX},
    model::Model,
    sessions,
    views::{See, may_look_everywhere},
};

/// The last events of this run of the core.
pub(super) struct Events {
    kept: VecDeque<Kept>,
    bytes: usize,
    last: Count,
}
/// An event, and what it is about as it was then: a session can be closed by the time that somebody asks for it.
pub(super) struct Kept {
    pub event: Event,
    bytes: usize,
    /// Which run of a client sent the command that it is of.
    client: Option<u64>,
    tabs: Vec<TabId>,
    sessions: Vec<SessionId>,
    project: Option<ProjectId>,
    harness: Option<HarnessId>,
}

impl Events {
    /// The numbers of a run are above all those of the runs before it, so each says of which one it is: a run's own number is
    /// its beginning in milliseconds, or more, and there are never a thousand events in each of them.
    pub fn of(run: Serial) -> Self {
        Self { kept: VecDeque::new(), bytes: 0, last: count(run.get() * 1000) }
    }
    /// As a line for the log, too.
    pub fn add(&mut self, model: &Model, asked: Option<&Asked>, at: Wall, what: Happened) -> (&Kept, Vec<u8>) {
        self.last = count(self.last.get() + 1);
        let event = Event { seq: self.last, at, what };
        let line = write(&event);
        self.bytes += line.len();
        self.kept.push_back(Kept::of(model, asked, event, line.len()));
        while self.kept.len() > EVENTS_KEPT_MAX || self.bytes > EVENTS_KEPT_BYTES_MAX {
            self.bytes -= self.kept.pop_front().expect("they have bytes").bytes;
        }
        (self.kept.back().expect("one always fits"), line)
    }
    pub fn check(&self) {
        assert!(self.kept.len() <= EVENTS_KEPT_MAX && self.bytes <= EVENTS_KEPT_BYTES_MAX, "too many events are kept");
    }
    /// What somebody missed since that event, who may have heard it from another run of the core.
    pub fn since(&self, since: Count) -> (Option<Missed>, impl Iterator<Item = &Kept>) {
        let first = self.kept.front().map_or(self.last.get() + 1, |kept| kept.event.seq.get());
        let missed = (since.get() + 1 < first).then(|| Missed { from: count(since.get() + 1), to: count(first - 1) });
        (missed, self.kept.iter().filter(move |kept| kept.event.seq > since))
    }
}
fn count(n: u64) -> Count {
    Count::new(n).expect("nobody counts that far")
}

impl Kept {
    fn of(model: &Model, asked: Option<&Asked>, event: Event, bytes: usize) -> Self {
        let (tab, session, project, harness) = match &event.what {
            Happened::SessionOpened(it) => (None, Some(it.session), it.project, it.harness.clone()),
            Happened::SessionClosed(it) => (None, Some(it.session), it.project, it.harness.clone()),
            Happened::SessionFocused(it) => (None, Some(it.session), None, None),
            Happened::TabExited(it) => (Some(it.tab), Some(it.session), None, None),
            Happened::TabChanged(it) => (Some(it.tab), Some(it.session), None, it.harness.clone()),
            Happened::AgentChanged(it) => (it.tab, it.session, None, Some(it.harness.clone())),
            Happened::TurnFinished(it) => (it.tab, it.session, None, Some(it.harness.clone())),
            Happened::PromptSubmitted(it) => (it.tab, it.session, None, Some(it.harness.clone())),
            Happened::NoticePosted(it) => (it.tab, it.session, None, None),
            Happened::PluginAction(it) => (None, it.session, it.project, None),
            Happened::Command(_) | Happened::ServiceChanged(_) | Happened::JobFinished(_) | Happened::PluginExecDone(_) | Happened::Tick(_) => (None, None, None, None),
        };
        let (mut tabs, mut sessions) = (Vec::from_iter(tab), Vec::from_iter(session));
        let mut client = None;
        if let Happened::Command(it) = &event.what {
            client = asked.map(|asked| asked.id.client);
            let arguments = it.arguments.as_ref().map(|it| serde_json::to_value(it).expect("it is JSON"));
            each_text(arguments.as_ref().unwrap_or(&Value::Null), &mut |text| {
                tabs.extend(text.parse::<TabId>().ok());
                sessions.extend(text.parse::<SessionId>().ok());
            });
        }
        sessions.extend(tabs.iter().filter_map(|tab| Some(model.sessions.tab(*tab).ok()?.session)));
        let project = project.or_else(|| sessions.iter().find_map(|session| sessions::project_of(model, *session)));
        Self { event, bytes, client, tabs, sessions, project, harness }
    }

    /// Whether somebody hears of it, now or later: it is what they asked for, they may look at it, and it isn't about
    /// themselves. An agent that heard of its own doings would react to them, and so on for ever.
    pub fn is_for(&self, model: &Model, link: &Link) -> bool {
        let Some(who) = &link.caller else { return false };
        match &self.event.what {
            // these two are for one plugin, whether it listens or not
            Happened::PluginAction(deckhand_protocol::message::PluginActionEvent { plugin, .. }) | Happened::PluginExecDone(deckhand_protocol::message::PluginExecDone { plugin, .. }) => {
                return matches!(who, Caller::Plugin { plugin: of } if of == plugin);
            }
            _ => {}
        }
        let Some(asked) = &link.events else { return false };
        let wanted = asked.only.as_ref().is_none_or(|only| only.contains(&self.event.what.name()))
            && asked.session.is_none_or(|session| self.sessions.contains(&session))
            && (asked.project.is_none() || asked.project == self.project)
            && (asked.harness.is_none() || asked.harness == self.harness);
        // (all scripts are one caller)
        let theirs = matches!(&self.event.what, Happened::Command(it) if it.by == *who && (*who != Caller::Script {} || self.client == link.client));
        let (tab, session) = model.engine.at(link.token);
        let about_them = tab.is_some_and(|tab| self.tabs.contains(&tab)) || session.is_some_and(|session| self.sessions.contains(&session));
        wanted && !theirs && !about_them && may_look_everywhere(&See { model, who })
    }
}
fn each_text(value: &Value, see: &mut impl FnMut(&str)) {
    match value {
        Value::String(text) => see(text),
        Value::Array(list) => list.iter().for_each(|it| each_text(it, see)),
        Value::Object(fields) => fields.values().for_each(|it| each_text(it, see)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Whether others hear of a command, done or refused: of each that is meant to change something, by what it is and not by
/// what came of it. But for two that come in a stream, one for each key and for each thing that an agent does. What comes of
/// those has views and events of its own.
pub(super) const fn is_told(command: CommandName) -> bool {
    !only_looks(command) && !matches!(command, CommandName::DocEdit | CommandName::AgentReport)
}
/// What everybody may know of one. Of its arguments: which things, which numbers, and yes or no. Never a text, for nobody can
/// tell which of them is private.
pub(super) fn of_command(asked: &Asked, answer: &Final) -> Happened {
    let code: Option<ErrorCode> = match answer {
        Final::Ok(_) => None,
        Final::Refused(WithRefusal { refusal }) => Some(refusal.code()),
    };
    let arguments = without_texts(serde_json::to_value(&*asked.command).expect("a command is JSON")).filter(|it| it.as_object().is_some_and(|fields| !fields.is_empty()));
    Happened::Command(CommandEvent { command: OrNew::Known(asked.command.name()), by: asked.caller.clone(), ok: code.is_none(), arguments: arguments.map(|it| Typed::of(&it)), code })
}
fn without_texts(value: Value) -> Option<Value> {
    match value {
        Value::String(text) => is_counted_id(&text).then_some(Value::String(text)),
        Value::Array(list) => Some(Value::Array(list.into_iter().filter_map(without_texts).collect())),
        Value::Object(fields) => Some(Value::Object(fields.into_iter().filter_map(|(name, it)| Some((name, without_texts(it)?))).collect())),
        other => Some(other),
    }
}
/// `tab_12`, or `tab_12@3f9a0c11d2e4b5a6`. A name that somebody chose, or a key, never looks like one.
fn is_counted_id(text: &str) -> bool {
    let (local, machine) = text.split_once('@').map_or((text, None), |(local, machine)| (local, Some(machine)));
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let counted = local.split_once('_').is_some_and(|(kind, number)| kind.len() <= 6 && kind.bytes().all(|b| b.is_ascii_lowercase()) && digits(number));
    counted && machine.is_none_or(|machine| machine.len() == 16 && machine.bytes().all(|b| b.is_ascii_hexdigit()))
}

impl Own {
    /// Whether anybody listens at all.
    pub(super) fn has_listeners(&self) -> bool {
        self.links.iter().any(|(_, link)| link.events.is_some())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_command_is_told_of_without_its_texts() {
        let command = json!({ "type": "tab.close", "tab": "tab_3@3f9a0c11d2e4b5a6", "unsaved": [{ "doc": "doc_1", "rev": 3, "then": "save" }], "key": "sk_live4eC39", "n": "tab_3 and more" });
        assert_eq!(without_texts(command), Some(json!({ "tab": "tab_3@3f9a0c11d2e4b5a6", "unsaved": [{ "doc": "doc_1", "rev": 3 }] })));
    }

    #[test]
    pub fn whoever_missed_some_is_told_which() {
        let mut events = Events::of(7.into());
        let ask = |events: &Events, since: u64| {
            let (missed, rest) = events.since(count(since));
            (missed.map(|it| (it.from.get(), it.to.get())), rest.count())
        };
        assert_eq!((ask(&events, 7_000), ask(&events, 6_004)), ((None, 0), (Some((6_005, 7_000)), 0)), "of the run before, and nothing has happened yet");
        for _ in 0..EVENTS_KEPT_MAX + 2 {
            events.add(&Model::default(), None, Wall::at(0), Happened::Tick(deckhand_protocol::message::Tick {}));
        }
        let last = 7_000 + EVENTS_KEPT_MAX as u64 + 2;
        assert_eq!([last, last - 1, 7_002].map(|since| ask(&events, since)), [(None, 0), (None, 1), (None, EVENTS_KEPT_MAX)]);
        assert_eq!(ask(&events, 7_001), (Some((7_002, 7_002)), EVENTS_KEPT_MAX));
    }

    #[test]
    pub fn many_large_ones_push_each_other_out() {
        let mut events = Events::of(0.into());
        let title = deckhand_protocol::text::Line::cleaned(&"🛟".repeat(900));
        let mut added = 0;
        while added == events.kept.len() {
            events.add(
                &Model::default(),
                None,
                Wall::at(0),
                Happened::NoticePosted(deckhand_protocol::message::NoticePosted {
                    kind: deckhand_protocol::command::desk::NoticeKind::Finished,
                    title: title.clone(),
                    summary: Some(title.clone()),
                    tab: None,
                    session: None,
                }),
            );
            added += 1;
        }
        let bytes = events.kept.iter().map(|kept| kept.bytes).sum::<usize>();
        assert!(bytes == events.bytes && bytes <= EVENTS_KEPT_BYTES_MAX, "{bytes} in {added}");
    }
}
