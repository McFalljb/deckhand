//! Saving changes only the template. Syncing changes its live links and their catalog choices in one undoable operation.
use super::*;
use std::collections::BTreeSet;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Templates {
    rows: Vec<TemplateRow>,
    links: Vec<Link>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    place: TemplatePlace,
    template: TemplateId,
    rev: u32,
    pinned: bool,
}
impl Templates {
    pub(super) fn check(&self) -> Result<(), Refusal> {
        let mut ids = BTreeSet::new();
        let mut places = BTreeSet::new();
        if self.rows.len() > 256 || self.links.len() > 512 {
            return Err(bad("Too many templates or links."));
        }
        for row in &self.rows {
            let mut tools = BTreeSet::new();
            if !ids.insert(&row.template)
                || row.rev == 0
                || row.name.as_str().trim().is_empty()
                || row.name.as_str().len() > 120
                || row.choices.len() > 512
                || row.choices.iter().any(|c| c.set == Inherited::Inherit || !valid_id(&c.tool) || !tools.insert(&c.tool))
            {
                return Err(bad("A template needs a name and unique on/off choices."));
            }
            supported(&row.harness)?;
        }
        for link in &self.links {
            if !places.insert(project(&tool_place(&link.place))) || link.rev == 0 || link.rev > self.get(&link.template)?.rev {
                return Err(bad("Invalid template link."));
            }
        }
        Ok(())
    }
    fn get(&self, id: &TemplateId) -> Result<&TemplateRow, Refusal> {
        self.rows.iter().find(|t| t.template == *id).ok_or_else(unknown)
    }
    fn new_id(&self, name: &str) -> Result<TemplateId, Refusal> {
        let base = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-").to_ascii_lowercase();
        let base = if base.is_empty() { "setup" } else { &base };
        for n in 1..=257 {
            let name = if n == 1 { base.to_owned() } else { format!("{base}-{n}") };
            let id = TemplateId::named(&name).map_err(|_| bad("Invalid template name."))?;
            if self.get(&id).is_err() {
                return Ok(id);
            }
        }
        Err(bad("Too many templates."))
    }
}
fn extent(preview: Option<bool>) -> Target {
    let harmless = preview == Some(true);
    Target { harmless, ..Target::new(Reach::OwnSession, Is::Extent { wide: !harmless }) }
}
impl Handle<Library> for LibraryTemplateSave {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(library_item())
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<TemplateReply> {
        if let Some(p) = self.created_from {
            listed(cx, &ToolPlace::Project(p))?;
        }
        let harness = supported(&self.harness)?;
        let scope = OrAll::This(ToolScope { projects: None, folders: None, harnesses: NonEmpty::new(vec![harness]), models: None });
        let name = self.name.clone();
        let template = self.template.clone().unwrap_or_else(|| TemplateId::named("proposed").unwrap());
        let proposal = ledger::propose(
            cx,
            Proposed {
                kind: Line::new("template").unwrap(),
                summary: Words::new(&format!("{} {name}", Self::NAME.about())),
                why: None,
                preview: None,
                target: Some(Words::new(name.as_str())),
                scope,
                command: self.into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )?;
        Ok(TemplateReply { template, rev: 0, change: None, proposal: Some(proposal), links: None }.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TemplateReply> {
        load(cx, self)
    }
}
impl Action for LibraryTemplateSave {
    fn finish(self, cx: &mut Cx<'_>, mut setup: Setup) -> Outcome<TemplateReply> {
        if let Some(p) = self.created_from {
            listed(cx, &ToolPlace::Project(p))?;
        }
        let templates = &mut setup.templates;
        let (template, rev) = if let Some(id) = self.template {
            let rev = templates.get(&id)?.rev.checked_add(1).ok_or_else(|| bad("No more template revisions."))?;
            templates.rows.retain(|row| row.template != id);
            (id, rev)
        } else {
            (templates.new_id(self.name.as_str())?, 1)
        };
        templates.rows.push(TemplateRow { template: template.clone(), rev, name: self.name, harness: supported(&self.harness)?, model: self.model, choices: self.choices.unwrap_or_default() });
        let reply = TemplateReply { template, rev, links: None, change: None, proposal: None };
        let on = ledger::change(cx, change(LedgerKind::Tools, "saved template", setup.parts(cx, false, true)?))?;
        cx.wait(on, Saved(reply))
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Saved(TemplateReply);
impl Step for Saved {
    type Came = ChangeId;
    type Reply = TemplateReply;
    fn go_on(mut self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<TemplateReply> {
        self.0.change = Some(came?);
        Ok(self.0.into())
    }
}
impl Handle<Library> for LibraryTemplateApply {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        listed(cx, &tool_place(&self.place))?;
        Ok(extent(self.preview))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TemplateReply> {
        load(cx, self)
    }
}
impl Action for LibraryTemplateApply {
    fn places(&self, _: &Cx<'_>, _: &Templates) -> Result<Vec<ToolPlace>, Refusal> {
        Ok(vec![tool_place(&self.place)])
    }
    fn finish(self, cx: &mut Cx<'_>, setup: Setup) -> Outcome<TemplateReply> {
        setup.apply(cx, self.template, vec![(self.place, self.pinned)], self.preview == Some(true))
    }
}
impl Handle<Library> for LibraryTemplateSync {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(extent(self.preview))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TemplateReply> {
        load(cx, self)
    }
}
// Keep dormant links at their old revision until the project returns or the user unlinks it.
fn following(cx: &Cx<'_>, t: &Templates, id: &TemplateId) -> Vec<(TemplatePlace, bool)> {
    t.links
        .iter()
        .filter(|l| !l.pinned && l.template == *id)
        .filter(|l| !matches!(l.place, TemplatePlace::Project(p) if workspace::is_listed(cx.model, p).is_err()))
        .map(|l| (l.place.clone(), false))
        .collect()
}
impl Action for LibraryTemplateSync {
    fn places(&self, cx: &Cx<'_>, templates: &Templates) -> Result<Vec<ToolPlace>, Refusal> {
        Ok(following(cx, templates, &self.template).iter().map(|(at, _)| tool_place(at)).collect())
    }
    fn finish(self, cx: &mut Cx<'_>, setup: Setup) -> Outcome<TemplateReply> {
        let places = following(cx, &setup.templates, &self.template);
        setup.apply(cx, self.template, places, self.preview == Some(true))
    }
}
impl Setup {
    fn apply(mut self, cx: &mut Cx<'_>, id: TemplateId, places: Vec<(TemplatePlace, bool)>, preview: bool) -> Outcome<TemplateReply> {
        let template = self.templates.get(&id)?.clone();
        let rev = template.rev;
        let mut links = vec![];
        for (place, pinned) in places {
            if self.templates.links.iter().any(|l| l.place == place && l.template != id) {
                return Err(bad("Unlink the current template first."));
            }
            let at = tool_place(&place);
            let rows = self.rows(cx, &at, Some(&template.harness), template.model.as_ref())?;
            let mut link =
                TemplateLink { place: place.clone(), template: id.clone(), applied_rev: rev, applied: vec![], blocked: vec![], overridden: vec![], changes: vec![], pinned_rev: pinned.then_some(rev) };
            let c = &mut self.catalog;
            for choice_in_template in &template.choices {
                let tool = &choice_in_template.tool;
                let set = choice_in_template.set;
                let why_not = match rows.iter().find(|r| r.tool == *tool) {
                    None => Some(line("Tool not found")),
                    Some(r) if r.locked || !r.managed || matches!(r.state, ToolState::Unavailable | ToolState::ManagedElsewhere) => r.reason.clone(),
                    _ => None,
                };
                if why_not.is_some() {
                    link.blocked.push(tool.clone());
                    link.changes.push(TemplateChange { tool: tool.clone(), set, why_not });
                    continue;
                }
                let overridden = choice(&c.choices, &at, tool) != Inherited::Inherit;
                if overridden {
                    link.overridden.push(tool.clone());
                } else {
                    link.applied.push(tool.clone());
                }
                if choice(&c.assigned, &at, tool) != set || overridden {
                    link.changes.push(TemplateChange { tool: tool.clone(), set, why_not: overridden.then(|| line("Local choice retained")) });
                    put(&mut c.assigned, PlacedChoice { place: at.clone(), tool: tool.clone(), set });
                }
            }
            c.assigned.retain(|old| {
                if old.place != at || template.choices.iter().any(|s| s.tool == old.tool) {
                    return true;
                }
                if choice(&c.choices, &at, &old.tool) == Inherited::Inherit {
                    link.changes.push(TemplateChange { tool: old.tool.clone(), set: Inherited::Inherit, why_not: None });
                }
                false
            });
            self.templates.links.retain(|l| l.place != place);
            self.templates.links.push(Link { place, template: id.clone(), rev, pinned });
            links.push(link);
        }
        let write = !preview && !links.is_empty();
        let reply = TemplateReply { template: id, rev, change: None, proposal: None, links: Some(links) };
        if !write {
            return Ok(reply.into());
        }
        let on = ledger::change(cx, change(LedgerKind::Tools, "applied template", self.parts(cx, true, true)?))?;
        cx.wait(on, Saved(reply))
    }
}
impl Handle<Library> for LibraryTemplateUnlink {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if let TemplatePlace::Project(p) = self.place {
            super::super::can_see_project(cx, p)?;
        }
        Ok(library_item())
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        let scope = match &self.place {
            TemplatePlace::Project(p) => {
                super::super::can_see_project(cx, *p)?;
                OrAll::This(ToolScope { projects: NonEmpty::new(vec![*p]), folders: None, harnesses: None, models: None })
            }
            TemplatePlace::Chats(_) => OrAll::ALL,
        };
        let proposal = ledger::propose(
            cx,
            Proposed {
                kind: Line::new("template").unwrap(),
                summary: Words::new(Self::NAME.about()),
                why: None,
                preview: None,
                target: None,
                scope,
                command: self.into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )?;
        Ok(ChangeReply { change: None, proposal: Some(proposal) }.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        load(cx, self)
    }
}
impl Action for LibraryTemplateUnlink {
    fn finish(self, cx: &mut Cx<'_>, mut setup: Setup) -> Outcome<ChangeReply> {
        let links = &mut setup.templates.links;
        let index = links.iter().position(|l| l.place == self.place).ok_or_else(unknown)?;
        links.remove(index);
        let at = tool_place(&self.place);
        let c = &mut setup.catalog;
        c.assigned.retain(|old| {
            if old.place != at {
                return true;
            }
            if choice(&c.choices, &at, &old.tool) == Inherited::Inherit {
                c.choices.push(old.clone());
            }
            false
        });
        setup.changed(cx, "unlinked template", true)
    }
}
