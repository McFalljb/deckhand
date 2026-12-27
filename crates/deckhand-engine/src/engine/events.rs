//! What happened, for whoever listens, and for those who missed some of it. What is so now is in the views.

use std::{collections::VecDeque, rc::Rc};

use deckhand_protocol::{
    caller::Caller,
    command::{Command, CommandName},
    error::ErrorCode,
    id::{AgentId, HasIds, MachineId, ProjectId, SessionId, TabId, is_on_another_machine},
    json::Typed,
    message::{CommandEvent, Event, EventPlace, Final, Happened, Missed, NoticePosted, WithRefusal, write},
    number::{Count, Serial},
    policy::Reach,
    text::{HarnessId, Sha256, Wall},
    version::OrNew,
    view::NoticeRow,
};
use serde_json::Value;

use super::{Own, command::only_looks, links::Link, requests::Asked};
use crate::{
    limits::{EVENTS_KEPT_BYTES_MAX, EVENTS_KEPT_MAX},
    model::Model,
    views::{See, may_look, may_look_everywhere},
};

/// The last events of this run of the core.
pub(super) struct Events {
    kept: VecDeque<Rc<Kept>>,
    bytes: usize,
    /// Of the last one.
    last: EventPlace,
}
/// An event, for whoever asks for it now or later.
pub(super) struct Kept {
    pub event: Event,
    bytes: usize,
    /// Which run of a client sent the command that it is of.
    client: Option<u64>,
    about: About,
}
/// What an event is about, as it was when it happened, or when the command came that it is of. Later a tab can be gone, and
/// nobody could tell whose it was.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct About {
    /// A private event belongs to the credential issued to this run, even on replay.
    pub(super) recipient: Option<Sha256>,
    tabs: Vec<TabId>,
    sessions: Vec<SessionId>,
    projects: Vec<ProjectId>,
    agents: Vec<AgentId>,
    harness: Option<HarnessId>,
    /// It is on another machine.
    is_away: bool,
    /// What the bell has of it.
    notice: Option<Box<NoticeRow>>,
}
/// What a command names.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Named {
    about: About,
    /// What everybody at this machine may know of its arguments.
    arguments: Option<Typed>,
}

impl Events {
    pub fn of(run: Serial) -> Self {
        Self { kept: VecDeque::new(), bytes: 0, last: EventPlace { epoch: run, seq: Count::default() } }
    }
    /// As a line for the log, too.
    pub fn add(&mut self, about: About, client: Option<u64>, at: Wall, what: Happened) -> (Rc<Kept>, Vec<u8>) {
        self.last.seq = count(self.last.seq.get() + 1);
        let event = Event { place: self.last, at, what };
        // Charge the full replay payload, but never send arguments or program output to the audit log.
        let mut line = write(&event);
        let bytes = line.len();
        if matches!(event.what, Happened::PluginExecDone(_) | Happened::PluginAction(_)) {
            let mut audit = event.clone();
            match &mut audit.what {
                Happened::PluginExecDone(done) => {
                    done.status.stdout = None;
                    done.status.stderr = None;
                    done.status.refusal = done.status.refusal.take().map(|why| why.only_code());
                }
                Happened::PluginAction(action) => action.args = None,
                _ => unreachable!(),
            }
            line = write(&audit);
        }
        self.bytes += bytes;
        let kept = Rc::new(Kept { event, bytes, client, about });
        self.kept.push_back(kept.clone());
        while self.kept.len() > EVENTS_KEPT_MAX || self.bytes > EVENTS_KEPT_BYTES_MAX {
            self.bytes -= self.kept.pop_front().expect("they have bytes").bytes;
        }
        (kept, line)
    }
    pub fn check(&self) {
        assert!(self.kept.len() <= EVENTS_KEPT_MAX && self.bytes <= EVENTS_KEPT_BYTES_MAX, "too many events are kept");
    }
    /// What there is since that event, and whether somebody who heard it last missed some. It can be one of another run, or
    /// none that this run ever had: then they missed whatever isn't kept.
    pub fn since(&self, since: EventPlace) -> (Option<Missed>, impl Iterator<Item = &Rc<Kept>>) {
        let ours = since.epoch == self.last.epoch && since.seq <= self.last.seq;
        let gone = self.last.seq.get() - self.kept.len() as u64;
        let after = if ours { since.seq.get() } else { 0 };
        let missed = (!ours || after < gone).then(|| Missed { since, to: EventPlace { epoch: self.last.epoch, seq: count(gone) } });
        (missed, self.kept.iter().filter(move |kept| kept.event.place.seq.get() > after))
    }
}
fn count(n: u64) -> Count {
    Count::new(n).expect("nobody counts that far")
}

impl About {
    pub fn of(model: &Model, what: &Happened) -> Self {
        let mut about = Self::default();
        let (tab, session, project, agent, harness) = match what {
            Happened::SessionOpened(it) => (None, Some(it.session), it.project, None, it.harness.as_ref()),
            Happened::SessionClosed(it) => (None, Some(it.session), it.project, None, it.harness.as_ref()),
            Happened::SessionFocused(it) => (None, Some(it.session), None, None, None),
            Happened::TabExited(it) => (Some(it.tab), Some(it.session), None, None, None),
            Happened::TabChanged(it) => (Some(it.tab), Some(it.session), None, it.agent, it.harness.as_ref()),
            Happened::AgentChanged(it) => (it.tab, it.session, None, Some(it.agent), Some(&it.harness)),
            Happened::TurnFinished(it) => (it.tab, it.session, None, Some(it.agent), Some(&it.harness)),
            Happened::PromptSubmitted(it) => (it.tab, it.session, None, Some(it.agent), Some(&it.harness)),
            Happened::NoticePosted(it) => (it.tab, it.session, None, None, None),
            Happened::PluginAction(it) => (None, it.session, it.project, None, None),
            Happened::ServiceChanged(it) => return Self { is_away: is_on_another_machine(it.service.clone()), ..about },
            Happened::JobFinished(it) => return Self { is_away: is_on_another_machine(it.job.clone()), ..about },
            Happened::PluginExecDone(it) => return Self { is_away: is_on_another_machine(it.status.exec), ..about },
            Happened::Command(_) | Happened::Tick(_) => return about,
        };
        about.tabs.extend(tab);
        about.sessions.extend(session);
        about.projects.extend(project);
        about.agents.extend(agent);
        about.harness = harness.cloned();
        about.is_away = is_on_another_machine(tab) || is_on_another_machine(session) || is_on_another_machine(project) || is_on_another_machine(agent);
        about.with_whose(model)
    }
    pub fn of_notice(model: &Model, it: NoticeRow) -> (Self, Happened) {
        let what = Happened::NoticePosted(NoticePosted { kind: it.kind, title: it.title.clone(), summary: it.summary.clone(), session: it.session, tab: it.tab });
        (Self { notice: Some(Box::new(it)), ..Self::of(model, &what) }, what)
    }
    /// An agent is in its tab, a tab is of its session, and a session of its project.
    fn with_whose(mut self, model: &Model) -> Self {
        self.agents.extend(self.tabs.iter().filter_map(|tab| (model.above().agents.in_tab)(model, *tab)));
        self.sessions.extend(self.tabs.iter().filter_map(|tab| (model.above().tabs.session_of)(model, *tab)));
        self.projects.extend(self.sessions.iter().filter_map(|session| (model.above().tabs.project_of)(model, *session)));
        self
    }
}
impl Named {
    pub fn by(model: &Model, command: &Command) -> Self {
        if !is_told(command.name()) {
            return Self::default();
        }
        let arguments = without_texts(command);
        let mut about = About { is_away: is_on_another_machine(command.clone()), ..About::default() };
        // (what is a name can look like something else: whoever is in the tab 7 doesn't hear of a job called `tab_7`)
        each_text(&arguments, &mut |id| {
            about.tabs.extend(id.parse::<TabId>().ok());
            about.sessions.extend(id.parse::<SessionId>().ok());
            about.projects.extend(id.parse::<ProjectId>().ok());
            about.agents.extend(id.parse::<AgentId>().ok());
        });
        let is_empty = arguments.as_object().is_none_or(|fields| fields.is_empty());
        Self { about: about.with_whose(model), arguments: (!is_empty).then(|| Typed::of(&arguments)) }
    }
}

/// Which events somebody hears of, now or later.
pub(super) fn hears<'a>(model: &'a Model, link: &'a Link) -> impl Fn(&Kept) -> bool + 'a {
    let shows = See::over(model, link).map(|see| (model.above().bell.shows)(see, model.engine.at(link.token).1, Reach::OwnSession));
    move |kept| shows.as_ref().is_some_and(|shows| kept.is_for(model, link, shows))
}
impl Kept {
    /// It is what they asked for, they may look at it, no agent has to do with it that they may not see, and it isn't about themselves.
    /// An agent that heard of its own doings would react to them, and so on for ever.
    ///
    /// Of the bell they hear what `shows` them there. All else is for those who may look everywhere: that is this machine, and for what is
    /// on another one they have to reach there, too.
    fn is_for(&self, model: &Model, link: &Link, shows: impl Fn(&NoticeRow) -> bool) -> bool {
        let Some(see) = See::over(model, link) else { return false };
        let (who, about) = (see.who, &self.about);
        let reaches = !about.is_away || may_look(&see, Reach::PairedMachines);
        match &self.event.what {
            // these two are for one plugin, whether it listens or not
            Happened::PluginAction(deckhand_protocol::message::PluginActionEvent { plugin, .. }) | Happened::PluginExecDone(deckhand_protocol::message::PluginExecDone { plugin, .. }) => {
                return reaches && link.token.is_some() && link.token == about.recipient && matches!(who, Caller::Plugin { plugin: of } if of == plugin);
            }
            _ => {}
        }
        let Some(asked) = &link.events else { return false };
        let wanted = asked.only.as_ref().is_none_or(|only| only.contains(&self.event.what.name()))
            && asked.session.is_none_or(|session| about.sessions.contains(&session))
            && asked.project.is_none_or(|project| about.projects.contains(&project))
            && (asked.harness.is_none() || asked.harness == about.harness);
        // (all scripts are one caller)
        let theirs = matches!(&self.event.what, Happened::Command(it) if it.by == *who && (*who != Caller::Script {} || self.client == link.client));
        let (tab, session) = model.engine.at(link.token);
        let about_them = tab.is_some_and(|tab| about.tabs.contains(&tab))
            || session.is_some_and(|session| about.sessions.contains(&session))
            || matches!(who, Caller::Agent { agent, .. } if about.agents.contains(agent));
        let is_shown = || reaches && may_look_everywhere(&see) && about.agents.iter().all(|agent| (model.above().agents.is_shown)(&see, *agent));
        let may_hear = about.notice.as_ref().map_or_else(is_shown, |it| shows(it));
        wanted && !theirs && !about_them && may_hear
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
pub(super) fn of_command(asked: &Asked, answer: &Final) -> (About, Happened) {
    let code: Option<ErrorCode> = match answer {
        Final::Ok(_) => None,
        Final::Refused(WithRefusal { refusal }) => Some(refusal.code()),
    };
    let Named { mut about, arguments } = (*asked.named).clone();
    about.agents.extend(if let Caller::Agent { agent, .. } = asked.caller { Some(agent) } else { None });
    (about, Happened::Command(CommandEvent { command: OrNew::Known(asked.command.name()), by: asked.caller.clone(), ok: code.is_none(), arguments, code }))
}
/// What everybody may know of a command: every id in it, and the numbers and the yes and no of its own fields. Never a text,
/// for nobody can tell which of them is private, nor anything of what goes through to an app or a plugin.
fn without_texts(command: &Command) -> Value {
    if matches!(command, Command::PluginStore(_) | Command::PluginPromptReply(_) | Command::PluginAction(_)) {
        return Value::Object(Default::default());
    }
    // App payloads are opaque, and a number in them (such as 1e400) needn't fit in a `Value`.
    match command {
        Command::AppCall(it) => {
            let mut fields = serde_json::json!({ "tab": it.tab });
            if let Some(timeout) = it.timeout_ms {
                fields["timeout_ms"] = timeout.get().into();
            }
            return fields;
        }
        Command::AppInput(it) => return serde_json::json!({ "tab": it.tab }),
        _ => {}
    }
    let written = |command: &Command| serde_json::to_value(command).expect("a command is JSON");
    // An id is what is another text once each names another machine.
    let mut elsewhere = command.clone();
    elsewhere.each_id(&mut |machine| *machine = if machine.is_none() { Some(MachineId([0; 8])) } else { None });
    let (Value::Object(fields), elsewhere) = (written(command), written(&elsewhere)) else { unreachable!("a command has fields") };
    let told = fields.into_iter().filter_map(|(name, it)| {
        let it = if it.is_number() || it.is_boolean() { it } else { ids(it, elsewhere.get(&name)?)? };
        Some((name, it))
    });
    Value::Object(told.collect())
}
fn ids(value: Value, elsewhere: &Value) -> Option<Value> {
    match (value, elsewhere) {
        (Value::String(text), Value::String(other)) => (text != *other).then_some(Value::String(text)),
        (Value::Array(list), Value::Array(others)) => {
            let list: Vec<_> = list.into_iter().zip(others).filter_map(|(it, other)| ids(it, other)).collect();
            (!list.is_empty()).then_some(Value::Array(list))
        }
        (Value::Object(fields), others) => {
            let fields: serde_json::Map<_, _> = fields
                .into_iter()
                .filter_map(|(name, it)| {
                    let it = ids(it, others.get(&name)?)?;
                    Some((name, it))
                })
                .collect();
            (!fields.is_empty()).then_some(Value::Object(fields))
        }
        _ => None,
    }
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

    #[test]
    pub fn whoever_missed_some_is_told_which() {
        let place = |epoch: u32, seq| EventPlace { epoch: epoch.into(), seq: count(seq) };
        let mut events = Events::of(7.into());
        let ask = |events: &Events, epoch, seq| {
            let (missed, rest) = events.since(place(epoch, seq));
            assert!(missed.as_ref().is_none_or(|it| it.since == place(epoch, seq)));
            (missed.map(|it| it.to), rest.count())
        };
        assert_eq!([ask(&events, 7, 0), ask(&events, 6, 0), ask(&events, 6, 4)], [(None, 0), (Some(place(7, 0)), 0), (Some(place(7, 0)), 0)]);
        for _ in 0..EVENTS_KEPT_MAX + 2 {
            events.add(About::default(), None, Wall::at(0), Happened::Tick(deckhand_protocol::message::Tick {}));
        }
        let last = EVENTS_KEPT_MAX as u64 + 2;
        assert_eq!([last, last - 1, 2].map(|seq| ask(&events, 7, seq)), [(None, 0), (None, 1), (None, EVENTS_KEPT_MAX)]);
        // One too old, one that this run never had, and those of a run before and after: its clock can be set back.
        for (epoch, seq) in [(7, 1), (7, last + 1), (6, last), (6, last + 9), (8, last)] {
            assert_eq!(ask(&events, epoch, seq), (Some(place(7, 2)), EVENTS_KEPT_MAX), "{epoch} {seq}");
        }
    }

    #[test]
    pub fn many_large_ones_push_each_other_out() {
        let mut events = Events::of(0.into());
        let title = deckhand_protocol::text::Line::cleaned(&"🛟".repeat(900));
        let mut added = 0;
        while added == events.kept.len() {
            events.add(
                About::default(),
                None,
                Wall::at(0),
                Happened::NoticePosted(NoticePosted { kind: deckhand_protocol::command::desk::NoticeKind::Finished, title: title.clone(), summary: Some(title.clone()), tab: None, session: None }),
            );
            added += 1;
        }
        let bytes = events.kept.iter().map(|kept| kept.bytes).sum::<usize>();
        assert!(bytes == events.bytes && bytes <= EVENTS_KEPT_BYTES_MAX, "{bytes} in {added}");
        // A plugin's program can have said more than all that may be kept: that is told once, and isn't there later.
        let last = events.last;
        let status = serde_json::json!({ "exec": "exec_1", "state": "done", "stdout": "x".repeat(EVENTS_KEPT_BYTES_MAX) });
        let large = serde_json::json!({ "event": "plugin.exec_done", "plugin": "notes", "status": status });
        events.add(About::default(), None, Wall::at(0), serde_json::from_value(large).unwrap());
        let (missed, rest) = events.since(last);
        assert_eq!((missed.map(|it| it.to), rest.count(), events.bytes), (Some(events.last), 0, 0));
    }
}
