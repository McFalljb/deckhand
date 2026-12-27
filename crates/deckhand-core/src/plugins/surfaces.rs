//! Contributions belong to a caller; the merge order belongs to the desk.
use super::{Plugins, Run, actions, bad, current, worker};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome, UnitNo},
    limits::{PLUGIN_BAR_BYTES_MAX, PLUGIN_BARS_MAX, PLUGIN_ORDER_MAX, PLUGIN_STYLES_MAX},
    model::Model,
    sessions,
    views::See,
};
use deckhand_protocol::{
    activity::ActivityState,
    authority::{Is, Target},
    caller::Caller,
    command::{
        automation::{PluginBarRemove, PluginBarSet, PluginStyleClear, PluginStyleSet, TheseStyles},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, SessionId},
    plugin::{PluginBar, PluginShown, PluginStyle, StyledKind, StyledRow, StyledSession},
    policy::Reach,
    table::Table,
    text::Line,
    view::{DeskSurface, DeskView, Mark, SessionRow},
    which::OrAll,
};
use std::collections::BTreeMap;

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Owner {
    Worker(Run),
    Agent(AgentId),
    Scripts,
}
#[derive(Clone, PartialEq)]
pub(super) struct Surface {
    by: Caller,
    bars: Vec<PluginBar>,
    styles: Vec<(UnitNo, PluginStyle)>,
}
fn own<'a>(cx: &'a mut Cx<'_>) -> Result<&'a mut Surface, Refusal> {
    let key = match cx.caller {
        Caller::Plugin { .. } => Owner::Worker(worker::caller(cx)?),
        Caller::Agent { agent, .. } => Owner::Agent(*agent),
        Caller::Script {} => Owner::Scripts,
        _ => return Err(bad("Not a surface owner.")),
    };
    let state = &mut cx.model[Plugins];
    if state.surfaces.get(&key).is_none() {
        state.surfaces.insert(key.clone(), Surface { by: cx.caller.clone(), bars: vec![], styles: vec![] });
    }
    Ok(state.surfaces.change(&key).unwrap())
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &crate::model::News) {
    if let Some(activity::News::Gone(agent) | activity::News::Changed { agent, to: ActivityState::Exited(_), .. }) = news.of() {
        cx.model[Plugins].surfaces.remove(&Owner::Agent(*agent));
    }
}
pub(super) fn check(model: &Model) {
    for (key, s) in model[Plugins].surfaces.iter() {
        if let Owner::Worker(run) = key {
            assert_eq!(current(model, &run.plugin).as_ref(), Some(run));
        }
        assert!(s.bars.len() <= PLUGIN_BARS_MAX && s.bars.iter().all(|b| b.text.as_str().len() <= PLUGIN_BAR_BYTES_MAX));
        assert!(s.styles.len() <= PLUGIN_STYLES_MAX && s.styles.iter().all(|(_, s)| valid_decoration(s) && s.order.unwrap_or_default().abs() <= PLUGIN_ORDER_MAX));
    }
}
fn target(cx: &Cx<'_>, session: Option<SessionId>) -> Result<Target, Refusal> {
    let at = match (session, cx.at().1) {
        (Some(s), _) if !sessions::may_see_session(&cx.see(), s) => return Err(Refusal::new(ErrorCode::NotFound, "No such session.")),
        (Some(s), Some(own)) if s == own => Reach::OwnSession,
        (Some(s), Some(own)) if sessions::project_of(cx.model, s).is_some_and(|p| Some(p) == sessions::project_of(cx.model, own)) => Reach::SameProject,
        _ => Reach::AllLocal,
    };
    Ok(Target::new(at, Is::Thing { started: false, taken_over: false }))
}
impl Handle<Plugins> for PluginBarSet {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target(
            cx,
            match &self.bar.on {
                OrAll::All(_) => None,
                OrAll::This(one) => Some(one.session),
            },
        )
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let mut bar = self.bar;
        bar.text = Line::cleaned(bar.text.as_str());
        if bar.id.as_str().is_empty() || bar.text.as_str().is_empty() || bar.text.as_str().len() > PLUGIN_BAR_BYTES_MAX {
            return Err(bad("A bar needs an id and 1–160 bytes of text."));
        }
        if let Some(action) = &bar.action {
            let run = worker::caller(cx)?;
            if !actions::has(cx.model, &run, action) {
                return Err(bad("Unknown bar action."));
            }
        }
        let bars = &mut own(cx)?.bars;
        bars.retain(|old| old.id != bar.id || old.on != bar.on);
        if bars.len() == PLUGIN_BARS_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, "No room for another bar."));
        }
        bars.push(bar);
        Ok(Done {}.into())
    }
}
impl Handle<Plugins> for PluginBarRemove {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        own(cx)?.bars.retain(|b| b.id != self.bar || b.on != self.on);
        Ok(Done {}.into())
    }
}
fn valid_decoration(style: &PluginStyle) -> bool {
    style.icon.as_ref().is_none_or(|icon| icon.as_str().len() <= 8)
        && style.color.as_ref().is_none_or(|color| {
            let color = color.as_str();
            matches!(color, "accent" | "waiting" | "error" | "muted" | "success") || color.strip_prefix('#').is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        })
}
impl Handle<Plugins> for PluginStyleSet {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target(
            cx,
            match &self.style.on {
                StyledRow::Session(one) => Some(one.session),
                _ => None,
            },
        )
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let mut style = self.style;
        if let StyledRow::File(file) = &mut style.on {
            file.path.retain(|c| !deckhand_protocol::text::unseen(c));
            if file.path.is_empty() || file.path.len() > deckhand_protocol::limits::PATH_BYTES_MAX {
                return Err(bad("Invalid file name."));
            }
        }
        style.order = style.order.map(|n| n.clamp(-PLUGIN_ORDER_MAX, PLUGIN_ORDER_MAX));
        if !valid_decoration(&style) {
            return Err(bad("Use a named color or #RRGGBB and an icon of at most 8 bytes."));
        }
        style.icon = style.icon.map(|icon| Line::cleaned(icon.as_str()));
        let unit = cx.unit();
        let styles = &mut own(cx)?.styles;
        styles.retain(|(_, old)| old.on != style.on);
        if styles.len() == PLUGIN_STYLES_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, "No room for another style."));
        }
        styles.push((unit, style));
        Ok(Done {}.into())
    }
}
fn named(on: &StyledRow) -> (StyledKind, String) {
    match on {
        StyledRow::File(f) => (StyledKind::File, f.path.clone()),
        StyledRow::Session(s) => (StyledKind::Session, s.session.to_string()),
        StyledRow::Conversation(c) => (StyledKind::Conversation, c.conversation.to_string()),
    }
}
impl Handle<Plugins> for PluginStyleClear {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let styles = &mut own(cx)?.styles;
        match self.which {
            OrAll::All(_) => styles.clear(),
            OrAll::This(TheseStyles::Match(which)) => styles.retain(|(_, s)| {
                let (kind, id) = named(&s.on);
                which.kind.is_some_and(|k| k != kind) || which.id.as_ref().is_some_and(|i| *i != id)
            }),
        }
        Ok(Done {}.into())
    }
}
fn may_hide(row: &SessionRow) -> bool {
    !matches!(row.mark, Mark::Waiting | Mark::Question | Mark::Error)
}
fn visible(style: &PluginStyle, rows: &Table<SessionId, SessionRow>, allowed: bool) -> PluginStyle {
    let mut style = style.clone();
    if style.hidden == Some(true) {
        style.hidden = Some(
            allowed
                && match &style.on {
                    StyledRow::Session(s) => rows.0.get(&s.session).is_some_and(may_hide),
                    StyledRow::Conversation(c) => rows.0.values().filter(|r| r.conversation.as_ref() == Some(&c.conversation)).all(may_hide),
                    StyledRow::File(_) => true,
                },
        );
    }
    style
}
impl Surface {
    pub(super) fn shown(&self, rows: &Table<SessionId, SessionRow>, allowed: bool) -> PluginShown {
        PluginShown { bars: self.bars.clone(), styles: self.styles.iter().map(|(_, s)| visible(s, rows, allowed)).collect(), actions: vec![] }
    }
}
fn merged(see: &See<'_>, rows: &Table<SessionId, SessionRow>) -> Vec<PluginStyle> {
    let state = &see.model[Plugins];
    let allowed = state.settings().hide;
    let mut ordered: Vec<_> = state.surfaces.iter().flat_map(|(_, surface)| surface.styles.iter().map(move |(when, s)| (*when, &surface.by, s))).collect();
    ordered.sort_by_key(|(when, _, _)| *when);
    let mut result = BTreeMap::new();
    for (_, by, s) in ordered {
        let style = visible(s, rows, allowed);
        let mut add = |style: PluginStyle| {
            let key = named(&style.on);
            let entry = result.entry(key).or_insert_with(|| style.clone());
            if style.color.is_some() {
                entry.color = style.color;
            }
            if style.icon.is_some() {
                entry.icon = style.icon;
            }
            if style.order.is_some() {
                entry.order = style.order;
            }
            if style.hidden == Some(true) {
                entry.hidden = Some(true);
            }
        };
        if let StyledRow::Conversation(c) = &style.on {
            // A conversation may have opened since the style was set. Check its owner, not the viewer.
            let owner = See { model: see.model, who: by, client: None };
            let matches = rows.0.values().filter(|r| r.conversation.as_ref() == Some(&c.conversation));
            if matches.clone().any(|r| !sessions::may_see_session(&owner, r.session)) {
                continue;
            }
            for row in matches {
                add(PluginStyle { on: StyledRow::Session(StyledSession { session: row.session }), ..style.clone() });
            }
        }
        add(style);
    }
    result.into_values().collect()
}
pub fn in_desk(see: &See<'_>, view: &mut DeskView) {
    if !see.who.is_user() {
        return;
    }
    let state = &see.model[Plugins];
    if state.surfaces.is_empty() {
        return;
    }
    let rows = sessions::sessions(see).unwrap_or_default();
    let others: Vec<_> = state
        .surfaces
        .iter()
        .filter(|(owner, s)| !matches!(owner, Owner::Worker(_)) && (!s.bars.is_empty() || !s.styles.is_empty()))
        .map(|(_, s)| DeskSurface { by: s.by.clone(), shown: s.shown(&rows, state.settings().hide) })
        .collect();
    if !others.is_empty() {
        view.surfaces = Some(see.all(others));
    }
    view.styles = Some(see.all(merged(see, &rows)));
}
pub fn in_sessions(see: &See<'_>, rows: &mut Table<SessionId, SessionRow>) {
    if !see.who.is_user() || !see.model[Plugins].settings().hide {
        return;
    }
    for style in merged(see, rows) {
        if style.hidden == Some(true)
            && let StyledRow::Session(s) = style.on
            && let Some(row) = rows.0.get_mut(&s.session)
        {
            row.hidden = true;
        }
    }
}

/// Hiding is a projection. It cannot take a file away from other clients, or leave a
/// selection and its diff visible after their row has gone.
pub fn in_file_tree(see: &See<'_>, view: &mut deckhand_protocol::view::FileTreeView) {
    let state = &see.model[Plugins];
    if !see.who.is_user() || !state.settings().hide {
        return;
    }
    let paths: std::collections::BTreeSet<_> = state
        .surfaces
        .iter()
        .flat_map(|(_, s)| &s.styles)
        .filter_map(|(_, s)| match &s.on {
            StyledRow::File(f) if s.hidden == Some(true) => Some(f.path.as_str()),
            _ => None,
        })
        .collect();
    if paths.is_empty() {
        return;
    }
    let root = see.place(&view.root, None).ok();
    let hidden = |path: &str| paths.contains(path) || root.as_ref().and_then(|r| r.inside(path)).is_some_and(|p| paths.contains(p.told().as_str()));
    view.tree.rows.retain(|row| row.path.as_ref().is_none_or(|path| !hidden(path.as_str()) && !see.place(path, root.as_ref()).is_ok_and(|p| paths.contains(p.told().as_str()))));
    view.changes.retain(|change| !hidden(&change.file.path));
    if view.selected.as_ref().is_some_and(|selection| hidden(&selection.file.path)) {
        view.selected = None;
        view.diff = None;
    }
}
