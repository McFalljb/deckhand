//! One verified package at a time, only to the local window watching plugins. Never cache source bytes in the model.
use super::{Plugins, Run, current, package, stale};
use crate::{
    engine::{
        Cx, GivenUp, LinkId, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        links, on,
    },
    model::{Model, place::Place},
    settings::Settings,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::Done,
    error::Refusal,
    id::PluginId,
    message::{CoreMessage, PluginBundles},
    number::Count,
    plugin::{BundleFile, PluginBundle, PluginManifest},
    settings::PanelSource,
    text::Line,
    view::ViewName,
};
use std::{sync::Arc, time::Duration};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Delivery {
    link: LinkId,
    run: Run,
    selected: Vec<Line>,
}
fn window(model: &Model) -> Option<LinkId> {
    let link = model.engine.window()?;
    model.engine.links().any(|(id, client)| *id == link && client.views.contains(&ViewName::Plugins)).then_some(link)
}
fn wanted(model: &Model, link: LinkId, id: &PluginId) -> Option<Delivery> {
    let run = current(model, id)?;
    let spec = &model[Plugins].records.get(id)?.approved.as_ref()?.version.manifest.spec;
    if spec.panes.iter().flatten().next().is_none() && spec.themes.iter().flatten().next().is_none() && spec.layouts.iter().flatten().next().is_none() {
        return None;
    }
    let mut selected = vec![];
    if let Some(slots) = &spec.panel_overrides {
        let look = model[Settings].ui_look();
        for slot in slots {
            if matches!(look.panels.get(&slot.panel), Some(PanelSource::Plugin(p)) if &p.plugin == id && p.package == run.package && p.pane == slot.pane) {
                selected.push(slot.pane.clone());
            }
        }
    }
    Some(Delivery { link, run, selected })
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &crate::model::News) {
    if let Some(links::News::Shows(link) | links::News::Went(link)) = news.of()
        && window(cx.model) != Some(*link)
    {
        cx.model[Plugins].deliveries.remove_each(|_, (job, _)| job.link == *link);
    }
}

pub(super) fn next(model: &Model, now: Moment) -> Option<(Moment, Delivery)> {
    let state = &model[Plugins];
    if !state.sending.is_empty() {
        return None;
    }
    let link = window(model)?;
    state
        .records
        .iter()
        .filter_map(|(id, _)| {
            let job = wanted(model, link, id)?;
            let at = match state.deliveries.get(id) {
                Some((same, retry)) if *same == job => (*retry)?,
                _ => now,
            };
            Some((at, job))
        })
        .min_by_key(|(at, _)| *at)
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    if let Some((at, job)) = next(cx.model, now)
        && at <= now
    {
        let read = ReadBundle(cx.model.engine.data().clone(), job.run.clone());
        if cx.begin(on::work(read), job.clone()).is_ok() {
            cx.model[Plugins].sending.insert((), job);
        }
    }
}
/// The window immediately drops this entry. Even if a second selection
/// supersedes the read, the old delivery must no longer count as current.
/// Keep its link for `stopped` until the replacement is sent.
pub(super) fn deselected(cx: &mut Cx<'_>, pin: &deckhand_protocol::settings::PluginPanel) {
    let now = cx.now().mono;
    if let Some((sent, retry)) = cx.model[Plugins].deliveries.change(&pin.plugin)
        && sent.run.package == pin.package
        && sent.selected.contains(&pin.pane)
    {
        *retry = Some(now);
    }
}

pub(super) fn stopped(cx: &mut Cx<'_>, run: &Run) {
    if let Some((sent, _)) = cx.model[Plugins].deliveries.remove(&run.plugin)
        && Some(sent.link) == cx.model.engine.window()
    {
        cx.send(sent.link, CoreMessage::PluginBundles(PluginBundles { plugins: vec![], removed: vec![run.plugin.clone()] }));
    }
}

#[derive(Debug, PartialEq)]
struct ReadBundle(Place, Run);
pub(super) struct Resources {
    spec: PluginManifest,
    files: Vec<(String, Arc<[u8]>)>,
}
impl Work for ReadBundle {
    type Made = Resources;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Resources, Refusal> {
        let run = self.1;
        let at = package::copy(&self.0, &run.plugin, run.package)?;
        let package = package::read(outside.files(), &at, &run.plugin)?;
        if package.version.hash != run.package {
            return Err(stale());
        }
        let spec = package.version.manifest.spec;
        let mut files = vec![];
        for (path, file) in package.files {
            let Some(relative) = path.strip_prefix("ui/") else { continue };
            if relative.ends_with(".js") || spec.themes.iter().flatten().any(|t| t.file.as_str() == path) || spec.layouts.iter().flatten().any(|l| l.file.as_str() == path) {
                files.push((relative.to_owned(), file.text));
            }
        }
        Ok(Resources { spec, files })
    }
}
impl Unasked for Delivery {
    fn still(&self, cx: &Cx<'_>) -> bool {
        window(cx.model) == Some(self.link) && wanted(cx.model, self.link, &self.run.plugin).as_ref() == Some(self)
    }
}
impl Step for Delivery {
    type Came = Resources;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Resources, Refusal>) -> Outcome<Done> {
        cx.model[Plugins].sending.remove(&());
        if !self.still(cx) {
            return Ok(Done {}.into());
        }
        let Resources { mut spec, files } = match came {
            Ok(resources) => resources,
            Err(why) if package::damaged(&why) => {
                super::holds::hold(cx, &self.run.plugin, super::Hold::Damaged);
                cx.model[Plugins].records.change(&self.run.plugin).unwrap().problem = Some(Line::cleaned("The approved copy is missing or changed."));
                return Ok(Done {}.into());
            }
            Err(why) => return Err(why),
        };
        if let Some(panes) = &mut spec.panes {
            panes.retain(|p| self.selected.contains(&p.id) || !spec.panel_overrides.iter().flatten().any(|s| s.pane == p.id));
        }
        let files = files.into_iter().map(|(path, bytes)| BundleFile { path, code: cx.stream(Some(self.link), bytes) }).collect();
        let bundle = PluginBundle {
            plugin: self.run.plugin.clone(),
            package: self.run.package,
            generation: Count::new(self.run.generation).unwrap(),
            local: true,
            capabilities: spec.capabilities.clone(),
            manifest: spec,
            files,
        };
        cx.send(self.link, CoreMessage::PluginBundles(PluginBundles { plugins: vec![bundle], removed: vec![] }));
        cx.model[Plugins].deliveries.insert(self.run.plugin.clone(), (self, None));
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        cx.model[Plugins].sending.remove(&());
        if self.still(cx) {
            let retry = cx.now().mono.after(Duration::from_secs(5));
            cx.model[Plugins].deliveries.insert(self.run.plugin.clone(), (self, Some(retry)));
        }
    }
}
