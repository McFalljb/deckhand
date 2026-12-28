//! Which questions can still be answered, and which notification still names the question its user read.

use std::collections::BTreeMap;

use crate::CoreIs;
use deckhand_protocol::{
    activity::ActivityState,
    agent::AgentRef,
    caller::Caller,
    command::{
        Command,
        agents::{ActionItemAnswer, ActionItemState},
        automation::{PluginRow, PluginState},
        desk::{AskAnswer, NoticeKind},
    },
    id::{AskId, ConversationId, PluginId},
    message::Notify,
    plugin::{ManifestLayout, ManifestPanelOverride, ManifestTheme, PluginCapability},
    text::{Sha256, Text},
    view::{Asked, AskedByPlugin, AskedToConfirm, TabShows, Views},
};

/// One appearance of one question, never reused, even across core changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket(pub u64);

/// Only facts that matter to the decision: a plugin's usage counters never re-arm its review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    pub id: PluginId,
    pub version: String,
    pub hash: Sha256,
    pub made_by_agent: bool,
    pub capabilities: Vec<PluginCapability>,
    pub themes: Vec<ManifestTheme>,
    pub layouts: Vec<ManifestLayout>,
    pub panel_overrides: Vec<ManifestPanelOverride>,
    pub approved: Option<Vec<PluginCapability>>,
    pub has_previous: bool,
    pub held: Option<String>,
}
impl Review {
    /// A disabled plugin can resume only the package the user approved, not its replacement.
    pub fn of(row: &PluginRow) -> Option<Self> {
        let held = match row.state {
            PluginState::Disabled => Some("You turned it off.".into()),
            PluginState::Quarantined => Some(format!("It kept failing: {}", row.last_error.as_ref().map_or("", |why| why.as_str()))),
            PluginState::WaitingForReview | PluginState::Changed => None,
            _ => return None,
        };
        let approved = row.approved.map(|_| row.capabilities.clone());
        let resume = held.is_some() && approved.is_some();
        let hash = if resume { row.approved? } else { row.package };
        let known = hash == row.package;
        let adds = if Some(hash) == row.approved { &row.adds } else { &row.would_add };
        Some(Self {
            id: row.plugin.clone(),
            version: if known { row.version.to_string() } else { String::new() },
            hash,
            made_by_agent: known && row.by_agent == Some(true),
            capabilities: if resume { row.capabilities.clone() } else { row.asks_for.clone()? },
            themes: adds.as_ref().and_then(|a| a.themes.clone()).unwrap_or_default(),
            layouts: adds.as_ref().and_then(|a| a.layouts.clone()).unwrap_or_default(),
            panel_overrides: adds.as_ref().and_then(|a| a.panel_overrides.clone()).unwrap_or_default(),
            approved,
            has_previous: held.is_none() && row.can_revert == Some(true),
            held,
        })
    }
}

/// The protected part of the views. This never goes to a script.
#[derive(Debug, Clone, PartialEq)]
pub enum Question {
    Confirm(AskId, Caller, AskedToConfirm),
    Plugin(AskId, AskedByPlugin),
    Review(Review),
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Ask(AskId),
    Review(PluginId),
}

#[derive(Debug)]
struct Entry {
    ticket: Ticket,
    what: Question,
    state: State,
}

#[derive(Debug, PartialEq)]
enum State {
    Open,
    Sent,
    Dismissed,
}

/// An answer suppresses only its own question, until it goes away or the request fails.
#[derive(Default, Debug)]
pub struct Questions {
    core: Option<CoreIs>,
    last: u64,
    here: BTreeMap<Key, Entry>,
}
impl Questions {
    /// Replace the live set from one whole revision. A lost link is not an empty revision.
    pub fn step(&mut self, core: CoreIs, views: &Views) {
        if self.core.replace(core) != Some(core) {
            self.here.clear();
        }
        let mut before = std::mem::take(&mut self.here);
        let mut keep = |key: Key, what: Question| {
            let same = before.remove(&key).filter(|old| old.what == what);
            if same.is_none() && matches!(&what,Question::Review(r) if r.held.is_some()) {
                return;
            }
            self.here.insert(
                key,
                same.unwrap_or_else(|| {
                    self.last += 1;
                    Entry { ticket: Ticket(self.last), what, state: State::Open }
                }),
            );
        };
        for (id, row) in views.confirmations.iter().flat_map(|v| &v.0) {
            if *id != row.ask {
                continue;
            }
            let what = match &row.asked {
                Asked::Confirm(it) if it.token.is_some() || it.may_cancel => Question::Confirm(*id, row.by.clone(), it.clone()),
                Asked::Plugin(it) if matches!(&row.by,Caller::Plugin { plugin } if plugin == &it.plugin) => Question::Plugin(*id, it.clone()),
                _ => continue,
            };
            keep(Key::Ask(*id), what);
        }
        for (id, row) in views.plugins.iter().flat_map(|v| &v.0) {
            if id == &row.about.plugin
                && id.machine.is_none()
                && let Some(review) = Review::of(&row.about)
            {
                keep(Key::Review(id.clone()), Question::Review(review));
            }
        }
    }
    /// A press asks for a review, never for approval. The view supplies everything but the name.
    pub fn request(&mut self, plugin: PluginId, views: &Views) -> bool {
        let Some(review) = views.plugins.as_ref().and_then(|v| v.0.get(&plugin)).and_then(|p| Review::of(&p.about)) else { return false };
        if plugin.machine.is_some() || plugin != review.id {
            return false;
        }
        let key = Key::Review(plugin);
        if let Some(entry) = self.here.get(&key) {
            match entry.state {
                State::Sent => return false,
                State::Open => return true,
                State::Dismissed => {}
            }
        }
        self.last += 1;
        self.here.insert(key, Entry { ticket: Ticket(self.last), what: Question::Review(review), state: State::Open });
        true
    }
    /// What must be on screen, once each. The window keeps the current one first.
    pub fn offers(&self) -> impl Iterator<Item = (Ticket, &Question)> {
        self.here.values().filter(|e| e.state == State::Open).map(|e| (e.ticket, &e.what))
    }
    /// Only a decision on the current version counts.
    pub fn sent(&mut self, ticket: Ticket) -> bool {
        let Some(entry) = self.here.values_mut().find(|e| e.ticket == ticket) else { return false };
        if entry.state != State::Open {
            return false;
        }
        entry.state = State::Sent;
        true
    }
    /// Declining a review locally keeps it out of automatic prompts, but the user may request it again.
    pub fn dismiss(&mut self, ticket: Ticket) {
        if let Some(entry) = self.here.values_mut().find(|e| e.ticket == ticket) {
            debug_assert_eq!(entry.state, State::Sent);
            entry.state = State::Dismissed;
        }
    }
    /// A refusal or unknown outcome brings back a question only if still open.
    pub fn failed(&mut self, ticket: Ticket) {
        if let Some(entry) = self.here.values_mut().find(|e| e.ticket == ticket) {
            debug_assert_eq!(entry.state, State::Sent);
            entry.state = State::Open;
        }
    }
}

/// The conversation at the place the notice names. An id reused for another tab or another agent is not enough.
pub fn conversation(views: &Views, notice: &Notify) -> Option<ConversationId> {
    let tab = views.tabs.as_ref()?.0.get(&notice.tab?)?;
    let TabShows::Agent(shown) = &tab.shows else { return None };
    let agent = views.agents.as_ref()?.0.get(&shown.agent)?;
    if tab.tab != notice.tab?
        || Some(tab.session) != notice.session
        || !views.sessions.as_ref()?.0.contains_key(&tab.session)
        || agent.agent != shown.agent
        || agent.tab != notice.tab
        || agent.session != notice.session
        || notice.agent.is_some_and(|id| id != shown.agent)
    {
        return None;
    }
    agent.conversation.clone()
}

/// Recheck both the notice and the free-text permission at delivery, without opening a tab or touching a draft.
pub fn reply(views: &Views, notice: &Notify, was: &ConversationId, text: &str) -> Option<(Command, bool)> {
    if text.trim().is_empty() || text.len() > 4096 || notice.kind == NoticeKind::Plugin || conversation(views, notice).as_ref() != Some(was) {
        return None;
    }
    let tab = views.tabs.as_ref()?.0.get(&notice.tab?)?;
    let TabShows::Agent(shown) = &tab.shows else { return None };
    let agent = views.agents.as_ref()?.0.get(&shown.agent)?;
    if matches!(agent.activity, ActivityState::Exited(_)) {
        return None;
    }
    let text = Some(Text::new(text).ok()?);
    let command = match (notice.ask, &notice.item, notice.rev) {
        (None, Some(item), Some(rev)) if notice.agent == Some(shown.agent) => {
            let row = shown.action_items.as_ref()?.iter().find(|r| &r.asked.item == item && r.rev == rev)?;
            if !row.free_text || !matches!(row.state, ActionItemState::Open(_)) {
                return None;
            }
            ActionItemAnswer { agent: AgentRef::Agent(shown.agent), item: item.clone(), rev, changes: None, chosen: None, text }.into()
        }
        (Some(ask), None, None) => {
            let row = views.confirmations.as_ref()?.0.get(&ask)?;
            if row.ask != ask
                || row.tab != notice.tab
                || row.session != notice.session
                || !matches!(row.by,Caller::Agent{agent,..} if agent==shown.agent)
                || !matches!(&row.asked,Asked::Question(q) if q.free_text)
            {
                return None;
            }
            AskAnswer { ask, chosen: None, text }.into()
        }
        _ => return None,
    };
    Some((command, matches!(agent.activity, ActivityState::Working(_))))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;
    use crate::tests::{core, views};

    #[test]
    fn review_names_only_the_placements_of_the_reviewed_hash() {
        let adds = |id: &str| {
            json!({ "actions":[], "events":[], "panes":[], "link_handlers":[], "services":[],
            "themes":[{"id":id,"title":"Theme","file":"ui/t.json"}], "layouts":[{"id":id,"title":"Layout","file":"ui/l.json"}],
            "panel_overrides":[{"panel":"status_bar","pane":id,"title":"Status"}] })
        };
        let mut row: PluginRow = serde_json::from_value(json!({"plugin":"tidy","name":"Tidy","version":"b","state":"waiting_for_review","errors":0,
            "approved":"aa".repeat(32), "package":"bb".repeat(32), "capabilities":["display","ui_override"], "asks_for":["display","ui_override"],
            "adds":adds("a"), "would_add":adds("b")}))
        .unwrap();
        for (state, hash, id) in [(PluginState::Disabled, Sha256([0xaa; 32]), "a"), (PluginState::WaitingForReview, Sha256([0xbb; 32]), "b")] {
            row.state = state;
            let r = Review::of(&row).unwrap();
            assert_eq!(r.hash, hash);
            assert_eq!([r.themes[0].id.as_str(), r.layouts[0].id.as_str(), r.panel_overrides[0].pane.as_str()], [id; 3]);
        }
    }

    fn asks(n: u8) -> Views {
        views(json!({ "confirmations": {
            "ask_1": {"ask":"ask_1", "by":{"kind":"user_here"}, "at":1, "asked":{"kind":"confirm", "command":"session.close", "summary":"Close?", "may_cancel":true, "token":"a".repeat(32)}},
            "ask_1@00000000000000aa": {"ask":"ask_1@00000000000000aa", "by":{"kind":"plugin", "plugin":"tidy"}, "at":1,
                "asked":{"kind":"plugin", "plugin":"tidy", "question":format!("Which {n}?"), "wants":"text"}}
        }}))
    }

    #[test]
    fn only_an_unanswered_revision_can_come_back() {
        let mut q = Questions::default();
        let old = core(1, 1);
        q.step(old, &asks(1));
        let offered = |q: &Questions| q.offers().map(|(t, _)| t).collect::<Vec<_>>();
        let first = offered(&q);
        assert_eq!(first.len(), 2);
        for &ticket in &first {
            assert!(q.sent(ticket));
            assert!(!q.sent(ticket));
        }
        q.step(old, &asks(1));
        assert!(offered(&q).is_empty());
        q.step(old, &asks(2));
        assert_eq!(offered(&q).len(), 1);
        for ticket in first {
            q.failed(ticket);
        }
        let again = offered(&q);
        assert_eq!(again.len(), 2);
        q.step(core(2, 1), &asks(2));
        assert!(again.into_iter().all(|t| !q.sent(t)));
        let now = offered(&q);
        q.step(core(2, 1), &views(json!({})));
        for ticket in now {
            q.failed(ticket);
        }
        assert!(offered(&q).is_empty());
    }

    // A cut means a whole revision again. It can also lose the answer between sending and the next change.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]
        #[test]
        fn cut_between_any_two_steps_never_repeats_an_answer(steps in prop::collection::vec((0..6u8,any::<bool>()), 12..60)) {
            let mut q = Questions::default();
            let (mut epoch, mut revision, mut sent) = (1, 0, None);
            let mut open = true;
            for (event,cut) in steps {
                match event {
                    0 => { open = !open; sent = None; }
                    1 => { revision += 1; sent = None; }
                    2 => { epoch += 1; sent = None; }
                    3 => if let Some(ticket) = sent.take() { q.failed(ticket); },
                    _ => ()
                }
                let now = if open { asks(revision) } else { views(json!({})) };
                q.step(core(epoch,1), &now);
                if cut {
                    let before=q.offers().map(|(t,_)|t).collect::<Vec<_>>();
                    q.step(core(epoch,1), &now);
                    prop_assert_eq!(before,q.offers().map(|(t,_)|t).collect::<Vec<_>>());
                }
                let offered = q.offers().filter_map(|(t, what)| matches!(what, Question::Plugin(..)).then_some(t)).collect::<Vec<_>>();
                prop_assert_eq!(offered.len(), usize::from(open && sent.is_none()));
                if let (4, [ticket]) = (event, &offered[..]) {
                    prop_assert!(q.sent(*ticket));
                    sent = Some(*ticket);
                }
            }
        }
    }

    #[test]
    fn a_reply_only_goes_to_the_same_open_question() {
        let raw = json!({
            "sessions":{"ses_1":{"session":"ses_1","title":"", "mark":"quiet","unseen":false,"placement":"host","missing":false,"hidden":false,"tabs":["tab_1"],"created":1,"unsent_comments":0}},
            "agents":{"agt_1":{"agent":"agt_1","run":1,"harness":"pi","role":"tab_agent","activity":{"state":"working"},"placement":"host","confinement":"none","session":"ses_1","tab":"tab_1","conversation":"conv_old"}},
            "tabs":{"tab_1":{"tab":"tab_1","session":"ses_1","title":"","mark":"quiet","unseen":false,"placement":"host","preview":false,"pinned":false,
                "shows":{"kind":"agent","agent":"agt_1","action_items":[{"asked":{"item":"q|1","question":"Which?"},"state":{"state":"open"},"rev":2,"free_text":true}]}}}
        });
        let notice =
            serde_json::from_value(json!({"kind":"waiting","title":"","body":"","shown":true,"in_front":true,"sound":"none","session":"ses_1","tab":"tab_1","agent":"agt_1","item":"q|1","rev":2}))
                .unwrap();
        let now = views(raw.clone());
        let was = conversation(&now, &notice).unwrap();
        let mut asked = raw.clone();
        asked["confirmations"] = json!({"ask_3":{"ask":"ask_3","at":1,"tab":"tab_1","session":"ses_1","by":{"kind":"agent","agent":"agt_1","role":"tab_agent"},
            "asked":{"kind":"question","question":"Which?","options":[],"several":false,"free_text":true}}});
        let ask = Notify { ask: Some(AskId::here(3)), item: None, rev: None, ..notice.clone() };
        assert!(matches!(reply(&views(asked.clone()), &ask, &was, "ok"), Some((Command::AskAnswer(_), true))));
        asked["confirmations"]["ask_3"]["asked"]["free_text"] = false.into();
        assert!(reply(&views(asked), &ask, &was, "ok").is_none());
        let full = "ä".repeat(2048);
        assert!(matches!(reply(&now, &notice, &was, &full), Some((Command::ActionItemAnswer(_), true))));
        for bad in ["  ", &(full + "!")] {
            assert!(reply(&now, &notice, &was, bad).is_none());
        }
        for (path, other) in [
            ("/agents/agt_1/conversation", json!("conv_new")),
            ("/tabs/tab_1/shows/agent", json!("agt_2")),
            ("/tabs/tab_1/shows/action_items/0/free_text", json!(false)),
            ("/tabs/tab_1/shows/action_items/0/rev", json!(3)),
            ("/tabs/tab_1/shows/action_items/0/asked/item", json!("q")),
            ("/tabs/tab_1/shows/action_items/0/state/state", json!("withdrawn")),
        ] {
            let mut changed = raw.clone();
            *changed.pointer_mut(path).unwrap() = other;
            assert!(reply(&views(changed), &notice, &was, "ok").is_none(), "{path}");
        }
    }
}
