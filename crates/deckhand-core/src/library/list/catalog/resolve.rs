//! Restrict the sources before deduplication. Even an explanation must not reveal another project.
use super::*;
use deckhand_protocol::command::agents::Applies;
use sha2::Digest as _;
use std::collections::BTreeMap;

/// One tool definition before rule resolution, shared by `LibraryTools` and `give` (`Given`).
pub(in crate::library) struct ToolDef {
    pub id: Line,
    pub name: Line,
    pub kind: &'static str,
    pub owner: Line,
    pub project: Option<ProjectId>,
    pub harnesses: Vec<HarnessId>,
    pub version: Option<Line>,
    pub origin: Option<Line>,
    pub locked: bool,
    pub external: bool,
    pub restricted: Option<&'static str>,
    pub withheld: u32,
}
impl ToolDef {
    pub fn new(prefix: &str, name: &str, kind: &'static str, owner: &str) -> Self {
        Self {
            id: line(&format!("{prefix}:{name}")),
            name: line(name),
            kind,
            owner: line(owner),
            project: None,
            harnesses: vec![],
            version: None,
            origin: None,
            locked: false,
            external: false,
            restricted: None,
            withheld: 0,
        }
    }
}
/// The single pure rule resolver: Missing -> Unsupported -> External -> Restricted -> Lock -> Project -> Template -> Global.
pub(in crate::library) fn resolve_tool(c: &Catalog, def: ToolDef, who: &For, place: &ToolPlace) -> ToolRow {
    let everywhere = choice(&c.choices, &DEFAULT, &def.id);
    let local = if *place == DEFAULT { Inherited::Inherit } else { choice(&c.choices, place, &def.id) };
    let assigned = choice(&c.assigned, place, &def.id);
    let here = if local == Inherited::Inherit { assigned } else { local };
    let mut steps = vec![];
    let mut step = |name: &str, outcome: &str| steps.push(ToolStep { step: line(name), outcome: line(outcome) });
    step("definition", if def.project.is_some() { "project" } else { "global" });
    if def.withheld > 0 {
        step("scope", &format!("{} other projects or folders", def.withheld));
    }
    let supported = def.harnesses.is_empty() || who.harnesses.is_empty() || def.harnesses.iter().any(|h| who.harnesses.contains(h));
    let (why, on, reason) = if !supported {
        (ToolRule::Unsupported, false, "Not supported by this harness")
    } else if def.external {
        (ToolRule::External, false, "Managed by the harness")
    } else if let Some(why) = def.restricted {
        (ToolRule::Restricted, false, why)
    } else {
        step("restriction", "none");
        if def.locked {
            (ToolRule::Lock, everywhere != Inherited::Off, "Locked to the default")
        } else if local != Inherited::Inherit {
            (ToolRule::Project, local == Inherited::On, "Local choice")
        } else if assigned != Inherited::Inherit {
            (ToolRule::Template, assigned == Inherited::On, "Template choice")
        } else {
            (ToolRule::Global, everywhere != Inherited::Off, "Library default")
        }
    };
    step("decision", reason);
    let state = match why {
        ToolRule::External => ToolState::ManagedElsewhere,
        ToolRule::Restricted | ToolRule::Unsupported => ToolState::Unavailable,
        _ => ToolState::Configured,
    };
    ToolRow {
        tool: def.id,
        name: def.name,
        kind: line(def.kind),
        on,
        managed: !def.external,
        locked: def.locked,
        state,
        everywhere,
        here,
        applies: if state == ToolState::Configured { Applies::NextStart } else { Applies::Never },
        owner: Some(def.owner),
        origin: def.origin,
        version: def.version,
        harnesses: (!def.harnesses.is_empty()).then_some(def.harnesses),
        why: Some(why),
        reason: Some(line(reason)),
        next_step: None,
        project: def.project,
        steps: Some(steps),
    }
}
/// Per-tool `(content_hash, trusted_asset_hash)` map used by [`selection_digest`].
pub(in crate::library) type ToolHashes = BTreeMap<Line, (Option<Sha256>, Option<Sha256>)>;

/// Deterministic digest over active tool selections, active item content/trust digests, and managed-only policy,
/// shared by `LibraryTools` and `Given`.
pub(in crate::library) fn selection_digest(rows: &[ToolRow], managed_only: &ManagedOnly, harness: Option<&HarnessId>, hashes: &ToolHashes) -> Sha256 {
    const DOMAIN: &[u8] = b"deckhand-library-selection-v2\0";
    let mut active: Vec<&str> = rows.iter().filter(|r| r.on).map(|r| r.tool.as_str()).collect();
    active.sort_unstable();
    let mut h = sha2::Sha256::new();
    h.update(DOMAIN);
    for id in active {
        h.update((id.len() as u64).to_be_bytes());
        h.update(id.as_bytes());
        if let Some((content, assets)) = hashes.get(&Line::cleaned(id)) {
            match content {
                Some(d) => {
                    h.update([1u8]);
                    h.update(d.0);
                }
                None => h.update([0u8]),
            }
            match assets {
                Some(d) => {
                    h.update([1u8]);
                    h.update(d.0);
                }
                None => h.update([0u8]),
            }
        } else {
            h.update([0u8, 0u8]);
        }
    }
    let tracks_default = harness.is_some_and(|h| matches!(h.as_str(), "pi" | "antigravity"));
    h.update([u8::from(managed_only.on), u8::from(tracks_default && managed_only.everywhere)]);
    Sha256(h.finalize().into())
}
/// A tab's model, account and harness come from its identity, never the request. Only its execution folder inside its project counts.
fn reader_for<'a>(cx: &'a Cx<'_>, place: &ToolPlace, execution: Option<&Place>, harness: Option<&HarnessId>, model: Option<&Line>) -> Result<(Reader<'a>, For), Refusal> {
    let p = project(place);
    let mut reader = Reader::new(cx.see(), p)?;
    reader.project = p;
    let mut who = For::new(cx.model, harness, p, None, model);
    if let Theirs::Of(only) = &mut reader.theirs {
        if let Some(place) = execution {
            only.place = Some(place.clone());
        }
        who = only.clone();
    }
    Ok((reader, who))
}
impl Setup {
    pub(super) fn rows(&self, cx: &Cx<'_>, place: &ToolPlace, harness: Option<&HarnessId>, model: Option<&Line>) -> Result<Vec<ToolRow>, Refusal> {
        Ok(self.rows_with_hashes(cx, place, harness, model)?.0)
    }
    pub(super) fn rows_with_hashes(&self, cx: &Cx<'_>, place: &ToolPlace, harness: Option<&HarnessId>, model: Option<&Line>) -> Result<(Vec<ToolRow>, ToolHashes), Refusal> {
        let (reader, who) = reader_for(cx, place, self.execution.as_ref(), harness, model)?;
        let p = project(place);
        let mut rows = BTreeMap::new();
        let mut hashes: BTreeMap<Line, (Option<Sha256>, Option<Sha256>)> = BTreeMap::new();
        let mut add = |d: ToolDef, hash_pair: (Option<Sha256>, Option<Sha256>)| {
            if reader.only().is_some() && !d.harnesses.is_empty() && !d.harnesses.iter().any(|h| who.harnesses.contains(h)) {
                return;
            }
            let row = resolve_tool(&self.catalog, d, &who, place);
            hashes.insert(row.tool.clone(), hash_pair);
            rows.insert(row.tool.clone(), row);
        };
        let native = natives(&reader, |own| (reader.only().is_some() || own.is_default) && (who.harnesses.is_empty() || who.harnesses.contains(&own.harness)));
        let pi_native =
            who.harnesses.first().is_some_and(|h| crate::library::pi_native_skills_active(h, &self.catalog.policy(place, Some(h)), crate::library::skill::is_local_atlas(cx.model, cx.caller)));
        for skill in skills(&reader, &Asked::default()) {
            if skill.status() == SkillStatus::Archived {
                continue;
            }
            let mut d = ToolDef::new("skill", skill.name, "skills", "user");
            if let Some(file) = skill.file {
                d.locked = file.says.locked;
                d.origin = Some(line(&reader.see.named(&file.at)));
                d.version = Some(line(&file.says.version.to_string()));
                if file.says.by_agent {
                    d.owner = line("agent");
                }
            }
            if let Ok(scope) = skill.scope() {
                d.harnesses = scope.harnesses.clone();
                d.withheld = scope.told(&reader.see, reader.only()).1;
                // With no requested harness, inspect all of them. A missing project or model never widens a scope.
                let mut target = who.clone();
                if target.harnesses.is_empty() {
                    target.harnesses.clone_from(&scope.harnesses);
                }
                if !scope.holds(&target) {
                    d.restricted = Some("Outside the project or model scope");
                }
            } else {
                d.restricted = Some("Invalid scope");
            }
            if skill.unread || skill.status() != SkillStatus::Active || skill.file.is_none_or(|f| ledger::is_open(cx.model, &f.at)) {
                d.restricted = Some("Not an available active skill");
            }
            if pi_native && native.iter().any(|n| n.harnesses().any(|h| h.as_str() == "pi") && skill.is_shadowed_by(n)) {
                d.restricted = Some("The harness has its own skill");
            }
            let content_hash = skill.file.map(|f| f.hash);
            let asset_hash = skill.name.parse::<deckhand_protocol::id::SkillId>().ok().and_then(|id| {
                let trusted = cx.model[Library].skill_trust.get(&id)?;
                let f = skill.file?;
                (f.beside.hash == Some(trusted.hash) && f.beside.count == trusted.count).then_some(trusted.hash)
            });
            add(d, (content_hash, asset_hash));
        }
        let profiles = profiles(&reader, None);
        let glob_missed = reader.root(&Root::Instructions).is_some_and(|s| s.missed);
        let proj_root = reader.place().cloned().map(Root::Project);
        let proj_missed = proj_root.as_ref().and_then(|r| reader.root(r)).is_some_and(|s| s.missed);
        let proj_holds = proj_root.as_ref().and_then(|r| reader.holds(r));
        for profile in &profiles {
            if profile.archived {
                continue;
            }
            let mut d = ToolDef::new(if profile.project.is_some() { "profile:project" } else { "subagent" }, profile.role, "subagents", if profile.is_builtin() { "deckhand" } else { "user" });
            d.project = profile.project;
            d.origin = profile.file().map(|f| line(&reader.see.named(&f.at)));
            let root = if d.project.is_some() { proj_root.clone() } else { Some(Root::Instructions) };
            if let Ok(scope) = profile.scope() {
                d.harnesses = scope.harnesses.clone();
                if !scope.is_for_place(who.place.as_ref()) {
                    d.restricted = Some("Outside project scope");
                }
            } else {
                d.restricted = Some("Invalid scope");
            }
            if profile.known.is_some_and(|k| k.unread.is_some())
                || (profile.project.is_none() && glob_missed)
                || (profile.project.is_some() && proj_missed)
                || root.and_then(|r| reader.holds(&r)).is_some_and(|holds| held(cx.model, holds, profile.role))
            {
                d.restricted = Some("Profile unavailable");
            }
            // Match `list::for_owner`: consult unfiltered `proj_holds` so caller visibility filtering
            // (e.g. Browser `Theirs::Known`) never hides an invalid or unreadable project override
            // before precedence checks. A held (active or archive), unreadable, or invalid-scope
            // project override (or truncated project root) blocks fallback, while a valid matching
            // project override takes precedence and a valid nonmatching one falls through.
            if profile.project.is_none() && !profile.is_builtin() {
                let proj_known = proj_holds.and_then(|holds| holds.profiles.get(profile.role));
                let proj_blocks_unavailable = proj_missed
                    || proj_holds.is_some_and(|holds| held(cx.model, holds, profile.role))
                    || proj_known.is_some_and(|known| known.unread.is_some() || known.file.as_deref().is_none_or(|file| file.says.scope.is_err()));
                let proj_matches = !proj_blocks_unavailable && proj_known.and_then(|known| known.file.as_deref()).is_some_and(|file| file.says.scope.as_ref().is_ok_and(|s| s.holds(&who)));
                if proj_blocks_unavailable {
                    d.restricted = Some("Profile unavailable");
                } else if proj_matches {
                    d.restricted = Some("Project profile takes precedence");
                }
            }
            let prof_hash = if profile.project.is_none()
                && let Some(r) = super::super::role(profile.role)
            {
                match profile.file() {
                    Some(f) if r.edited(&f.text) => Some(f.hash),
                    _ => Some(Sha256(sha2::Sha256::digest(r.text.as_bytes()).into())),
                }
            } else {
                profile.file().map(|f| f.hash)
            };
            add(d, (prof_hash, None));
        }
        for prompt in self.prompts.iter().filter(|it| it.project.is_none() || it.project == p) {
            let mut d = if let Some(h) = &prompt.native {
                let mut d = ToolDef::new(&format!("prompt:{h}"), &prompt.name, "prompts", h.as_str());
                d.harnesses.push(h.clone());
                d.external = true;
                d
            } else {
                let mut d = ToolDef::new("prompt", &prompt.name, "prompts", "user");
                d.harnesses = ["pi", "claude"].into_iter().filter_map(head::harness).collect();
                d
            };
            d.project = prompt.project;
            d.origin = Some(line(&reader.see.named(&prompt.at)));
            if ledger::is_open(cx.model, &prompt.at) {
                d.restricted = Some("The prompt is being changed");
            }
            add(d, (Some(prompt.hash), None));
        }
        for (name, body) in prompts::BUNDLED {
            if reader.only().is_some() && !who.harnesses.iter().any(|h| h.as_str() == "pi") {
                continue;
            }
            if self.prompts.iter().any(|it| it.name == name && it.project.is_none() && it.native.is_none()) {
                continue;
            }
            let mut d = ToolDef::new("prompt:pi", name, "prompts", "deckhand");
            d.harnesses.push(head::harness("pi").expect("known"));
            if rows.get(&line(&format!("prompt:{name}"))).is_some_and(|r| r.on) {
                d.restricted = Some("An active project prompt replaces this one");
            }
            let body_hash = Sha256(sha2::Sha256::digest(body.as_bytes()).into());
            let id = d.id.clone();
            hashes.entry(id.clone()).or_insert((Some(body_hash), None));
            rows.entry(id).or_insert_with(|| resolve_tool(&self.catalog, d, &who, place));
        }
        Ok((rows.into_values().collect(), hashes))
    }
}
fn place_for(cx: &Cx<'_>, cmd: &LibraryTools) -> Result<ToolPlace, Refusal> {
    let named = cmd.place.clone().unwrap_or(DEFAULT);
    let reader = Reader::new(cx.see(), project(&named))?;
    if reader.only().is_some() {
        return Ok(reader.project.map_or(DEFAULT, ToolPlace::Project));
    }
    listed(cx, &named)?;
    Ok(named)
}
impl Handle<Library> for LibraryTools {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        place_for(cx, self)?;
        Ok(Target::new(Reach::OwnSession, Is::Shared))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ToolsReply> {
        load(cx, self)
    }
}
impl Action for LibraryTools {
    fn places(&self, cx: &Cx<'_>, _: &Templates) -> Result<Vec<ToolPlace>, Refusal> {
        let selected = place_for(cx, self)?;
        let reader = Reader::new(cx.see(), project(&selected))?;
        let mut places = vec![selected];
        if (self.compare == Some(true) || self.trace.is_some()) && matches!(reader.theirs, Theirs::All | Theirs::Known) {
            let projects = workspace::mains(cx.model).filter(|(p, _)| workspace::is_listed(cx.model, *p).is_ok()).map(|(p, _)| ToolPlace::Project(p));
            for place in [DEFAULT, ToolPlace::Chats(Yes)].into_iter().chain(projects) {
                if places[0] != place {
                    places.push(place);
                }
            }
        }
        Ok(places)
    }
    fn finish(self, cx: &mut Cx<'_>, setup: Setup) -> Outcome<ToolsReply> {
        let places = self.places(cx, &setup.templates)?;
        let harness = self.harness.as_ref().map(supported).transpose()?;
        let mut trace = self.trace.as_ref().map(|_| vec![]);
        let mut compare = (self.compare == Some(true)).then(Vec::new);
        let mut tools = vec![];
        for place in &places {
            for row in setup.rows(cx, place, harness.as_ref(), self.model.as_ref())? {
                if self.kind.as_ref().is_some_and(|k| k != &row.kind) {
                    continue;
                }
                let here = || ToolElsewhere { tool: row.tool.clone(), place: place.clone(), on: row.on, why: row.why.expect("a resolution"), reason: row.reason.clone() };
                if let Some(trace) = &mut trace
                    && self.trace.as_ref() == Some(&row.tool)
                {
                    trace.push(here());
                }
                if let Some(compare) = &mut compare {
                    if compare.len() >= 8192 {
                        return Err(Refusal::new(ErrorCode::TooLarge, "Too many tools to compare at once."));
                    }
                    compare.push(here());
                }
                if *place == places[0] {
                    tools.push(row);
                }
            }
        }
        let (reader, who) = reader_for(cx, &places[0], setup.execution.as_ref(), harness.as_ref(), self.model.as_ref())?;
        let managed_only = setup.catalog.policy(&places[0], who.harnesses.first());
        let (all_primary, primary_hashes) = setup.rows_with_hashes(cx, &places[0], harness.as_ref(), self.model.as_ref())?;
        let digest = selection_digest(&all_primary, &managed_only, who.harnesses.first(), &primary_hashes);
        super::super::super::give::apply_runtime_state(cx.model, cx.caller, &places[0], who.harnesses.first(), reader.account.as_ref(), digest, &mut tools);
        Ok(ToolsReply { tools, managed_only, trace, compare }.into())
    }
}
