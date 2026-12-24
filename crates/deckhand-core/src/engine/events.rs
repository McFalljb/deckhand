//! What happened, for whoever listens, and for those who missed some of it. What is so now is in the views.

use std::collections::VecDeque;

use deckhand_protocol::{
    authority::{Is, Target, Verdict, decide},
    caller::Caller,
    command::CommandName,
    error::ErrorCode,
    id::{RequestId, SessionId},
    json::Typed,
    message::{CommandEvent, CoreMessage, Event, EventsSubscribe, Final, Happened, Missed, WithRefusal, write},
    number::Count,
    policy::Reach,
    text::{HarnessId, Wall},
    version::OrNew,
};
use serde_json::Value;

use super::{Own, requests::Asked, tokens::Given};
use crate::{
    limits::{EVENTS_KEPT_BYTES_MAX, EVENTS_KEPT_MAX},
    model::Model,
    sessions,
    views::See,
};

#[derive(Default)]
pub(super) struct Events {
    kept: VecDeque<(Event, usize)>,
    bytes: usize,
    last: Count,
}

impl Events {
    pub fn add(&mut self, at: Wall, what: Happened) -> Event {
        self.last = Count::new(self.last.get() + 1).expect("nobody counts that far");
        let event = Event { seq: self.last, at, what };
        let bytes = write(&event).len();
        self.bytes += bytes;
        self.kept.push_back((event.clone(), bytes));
        while self.kept.len() > EVENTS_KEPT_MAX || self.bytes > EVENTS_KEPT_BYTES_MAX {
            self.bytes -= self.kept.pop_front().expect("they have bytes").1;
        }
        event
    }
    pub fn check(&self) {
        assert!(self.kept.len() <= EVENTS_KEPT_MAX && self.bytes <= EVENTS_KEPT_BYTES_MAX, "too many events are kept");
    }
    /// What somebody missed since that event, who may have heard it from another run of the core.
    pub fn since(&self, since: Count) -> (Option<Missed>, impl Iterator<Item = &Event>) {
        let since = if since > self.last { Count::default() } else { since };
        let first = self.kept.front().map_or(self.last.get() + 1, |(event, _)| event.seq.get());
        let missed = (since.get() + 1 < first).then(|| Missed { from: count(since.get() + 1), to: count(first - 1) });
        (missed, self.kept.iter().map(|(event, _)| event).filter(move |event| event.seq > since))
    }
}
fn count(n: u64) -> Count {
    Count::new(n).expect("smaller than one that is")
}

/// Which session, project and harness an event is about.
fn about(model: &Model, what: &Happened) -> (Option<SessionId>, Option<deckhand_protocol::id::ProjectId>, Option<HarnessId>) {
    let (session, project, harness) = match what {
        Happened::SessionOpened(it) => (Some(it.session), it.project, it.harness.clone()),
        Happened::SessionClosed(it) => (Some(it.session), it.project, None),
        Happened::SessionFocused(it) => (Some(it.session), None, None),
        Happened::TabExited(it) => (Some(it.session), None, None),
        Happened::AgentChanged(it) => (it.session, None, Some(it.harness.clone())),
        Happened::TurnFinished(it) => (it.session, None, Some(it.harness.clone())),
        Happened::PromptSubmitted(it) => (it.session, None, Some(it.harness.clone())),
        Happened::NoticePosted(it) => (it.session, None, None),
        Happened::PluginAction(it) => (it.session, it.project, None),
        Happened::Command(_) | Happened::ServiceChanged(_) | Happened::JobFinished(_) | Happened::PluginExecDone(_) | Happened::Tick(_) => (None, None, None),
    };
    (session, project.or_else(|| sessions::project_of(model, session?)), harness)
}

/// Whether somebody hears of it, and what they are told. `asked`: what they want to hear of.
pub(super) fn heard(see: &See<'_>, asked: Option<&EventsSubscribe>, event: &Event) -> Option<Event> {
    let theirs = |plugin| matches!(see.who, Caller::Plugin { plugin: of } if of == plugin);
    match &event.what {
        // these two are for one plugin, whether it listens or not
        Happened::PluginAction(it) => return theirs(&it.plugin).then(|| event.clone()),
        Happened::PluginExecDone(it) => return theirs(&it.plugin).then(|| event.clone()),
        _ => {}
    }
    let asked = asked?;
    let (session, project, harness) = about(see.model, &event.what);
    let wanted = asked.only.as_ref().is_none_or(|only| only.contains(&event.what.name()))
        && (asked.session.is_none() || asked.session == session)
        && (asked.project.is_none() || asked.project == project)
        && (asked.harness.is_none() || asked.harness == harness);
    // Whoever may look at a session may hear of it.
    let own = session.is_some() && see.model.engine.of(see.who).and_then(|token| token.session) == session;
    let at = Target::new(if own { Reach::OwnSession } else { Reach::AllLocal }, Is::Thing { started: false, taken_over: false });
    let may = matches!(decide(see.who.asker(&Given(see.model)), CommandName::StateGet, &at), Verdict::Allow);
    (wanted && may).then(|| Event { what: told(see, &event.what), ..event.clone() })
}

/// No folders for somebody elsewhere, and no arguments: they couldn't tell whose ids they are.
fn told(see: &See<'_>, what: &Happened) -> Happened {
    if !see.is_elsewhere() {
        return what.clone();
    }
    let mut value = serde_json::to_value(what).expect("an event is JSON");
    if matches!(what, Happened::Command(_)) {
        value.as_object_mut().expect("a record").remove("arguments");
    }
    each_text(&mut value, &|text| see.words(text));
    serde_json::from_value(value).expect("only its texts are shorter")
}
fn each_text(value: &mut Value, change: &impl Fn(&str) -> String) {
    match value {
        Value::String(text) => *text = change(text),
        Value::Array(list) => list.iter_mut().for_each(|it| each_text(it, change)),
        Value::Object(fields) => fields.values_mut().for_each(|it| each_text(it, change)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// What everybody may know of a command that did something. Of its arguments: which things, which numbers, and yes or no.
/// Never a text, for nobody can tell which of them is private.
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
/// The events of `events`, for one listener.
pub(super) fn messages<'a>(see: See<'a>, asked: Option<&'a EventsSubscribe>, events: impl Iterator<Item = &'a Event> + 'a) -> impl Iterator<Item = CoreMessage> + 'a {
    events.filter_map(move |event| heard(&see, asked, event)).map(CoreMessage::Event)
}
/// Whose event a client doesn't need to hear: it sent the command, and has its answer.
pub(super) fn is_of(asked: Option<&Asked>, client: Option<u64>, event: &Event) -> bool {
    let of: Option<RequestId> = asked.map(|asked| asked.id);
    matches!(event.what, Happened::Command(_)) && of.is_some_and(|id| Some(id.client) == client)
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
        let mut events = Events::default();
        for _ in 0..EVENTS_KEPT_MAX + 2 {
            events.add(Wall::at(0), Happened::Tick(deckhand_protocol::message::Tick {}));
        }
        let ask = |since: u32| {
            let (missed, rest) = events.since(since.into());
            (missed.map(|it| (it.from.get(), it.to.get())), rest.count())
        };
        let last = EVENTS_KEPT_MAX as u32 + 2;
        assert_eq!((ask(last), ask(last - 1), ask(2)), ((None, 0), (None, 1), (None, EVENTS_KEPT_MAX)));
        assert_eq!(ask(0), (Some((1, 2)), EVENTS_KEPT_MAX));
        assert_eq!(ask(last + 1), (Some((1, 2)), EVENTS_KEPT_MAX), "of an earlier run of the core");
    }

    #[test]
    pub fn many_large_ones_push_each_other_out() {
        let mut events = Events::default();
        let title = deckhand_protocol::text::Line::cleaned(&"🛟".repeat(900));
        let mut added = 0;
        while added == events.kept.len() {
            events.add(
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
        let bytes = events.kept.iter().map(|(_, bytes)| bytes).sum::<usize>();
        assert!(bytes == events.bytes && bytes <= EVENTS_KEPT_BYTES_MAX, "{bytes} in {added}");
    }
}
