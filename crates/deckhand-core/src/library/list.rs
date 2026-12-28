//! What somebody is told of the library.
//!
//! **First comes what is theirs at all** ([`Theirs`]): an agent has its own project's, for its own harness, account and model. What isn't, is
//! taken out before anything is made of the rest. So nothing that is counted, compared or put together here can tell of it, but for one
//! number: how many more projects a skill is for.

mod catalog;
pub(super) use catalog::{BUNDLED_PROMPTS, Catalog, DEFAULT as DEFAULT_PLACE, ToolDef, catalog_paths, resolve_tool, selection_digest, supported as supported_harness};

use std::{collections::BTreeMap, sync::Arc};

use deckhand_files::secrets;
use deckhand_protocol::{
    activity::NonEmpty,
    authority::{Is, Target},
    caller::Caller,
    command::{
        CommandArgs,
        library::{
            AgentProfileList, AgentProfileListReply, NativeKind, NativeRow, ProfileEverywhere, ProfileInProject, ProfileRow, ProfileScope, Shadow, SkillList, SkillListReply, SkillOrigin, SkillRow,
            SkillStatus,
        },
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId, SkillId},
    number::Count,
    policy::{AgentRights, Reach},
    text::{HarnessId, Line, Sha256, Text, Wall},
    view::LibraryView,
    which::{OrAll, TheseHarnesses},
};

use super::{
    DECKHANDS_OWN, Library, Own, ROLES, STARTING_SKILLS,
    head::{self, Field, Head, Of, Value},
    profile, role,
    scan::{self, Contents, File, Known, Native, Root, Stands},
    scope::{For, Scope},
};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome, Step, UnitNo, on},
    ledger, memory,
    model::{Model, place::Place},
    policy,
    views::See,
    workspace,
};

/// What of it is somebody's, as `memory::Sees` has it of skills.
enum Theirs {
    All,
    /// All but what nobody can say whose it is.
    Known,
    /// What is for no project more than for another one.
    Everyones,
    /// What whoever works there is offered.
    Of(For),
}
/// Whose list it is.
struct Reader<'a> {
    see: See<'a>,
    theirs: Theirs,
    /// The folder of the account that they run on.
    account: Option<Place>,
    /// The project that is looked at.
    project: Option<ProjectId>,
}

/// What an agent of this machine may. One of another machine is a guest here.
fn rights_here<'a>(model: &'a Model, agent: &AgentId) -> Option<&'a AgentRights> {
    policy::rights_of(model, agent).filter(|_| agent.machine.is_none())
}
/// The project that somebody looks at if they say none. An agent has its own, if it gets there.
pub fn project_shown(model: &Model, who: &Caller) -> Option<ProjectId> {
    match who {
        Caller::Agent { agent, .. } => rights_here(model, agent).filter(|its| memory::gets_to_its_project(its)).and_then(|_| policy::origin(model, agent)?.project),
        _ if who.is_user() => workspace::selected(model, who),
        _ => None,
    }
}
impl<'a> Reader<'a> {
    /// `project`: the one that they name, if they do. An agent can only name its own.
    fn new(see: See<'a>, project: Option<ProjectId>) -> Result<Self, Refusal> {
        let (model, who) = (see.model, see.who);
        let own = project_shown(model, who);
        let theirs = match who {
            Caller::UserHere {} | Caller::Core {} => Some(Theirs::All),
            Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. } => Some(Theirs::Known),
            Caller::Agent { agent, .. } => rights_here(model, agent).is_some_and(memory::looks_after_all).then_some(Theirs::All),
            _ => None,
        };
        if let Some(theirs) = theirs {
            return Ok(Self { see, theirs, account: None, project: project.or(own) });
        }
        let main = |project| workspace::main_of(model, project);
        if project.is_some_and(|it| Some(it) != own && (main(it).is_none() || main(it) != own.and_then(main))) {
            return Err(Refusal::new(ErrorCode::UserOnly, "You can only list what there is for your own project."));
        }
        if let Caller::Script {} = who {
            return Ok(Self { see, theirs: Theirs::Everyones, account: None, project: None });
        }
        let agent = if let Caller::Agent { agent, .. } = who { Some(*agent) } else { None };
        let runs = agent.and_then(|agent| activity::harness_of(model, agent));
        let (harness, account) = runs.map_or((None, None), |(harness, account)| (Some(harness), account));
        let runs_on = agent.and_then(|agent| activity::runs_on(model, agent));
        let only = For::new(model, harness.as_ref(), own, None, runs_on.as_ref());
        Ok(Self { see, theirs: Theirs::Of(only), account: account.map(|account| account.folder), project: own })
    }
    /// Whoever hears of nothing that isn't for them.
    fn only(&self) -> Option<&For> {
        if let Theirs::Of(who) = &self.theirs { Some(who) } else { None }
    }
    /// What nobody can read where it is offered is for nobody but the user who sits here, and whoever looks after all.
    fn has(&self, scope: Result<&Scope, &String>) -> bool {
        match &self.theirs {
            Theirs::All => true,
            Theirs::Known => scope.is_ok_and(Scope::is_somebodys),
            Theirs::Everyones => scope.is_ok_and(|scope| scope.folders.is_empty()),
            Theirs::Of(who) => scope.is_ok_and(|scope| scope.holds(who)),
        }
    }
    /// Whether they hear of drafts that they didn't name. No agent does, nor a plugin.
    fn finds_drafts(&self) -> bool {
        self.see.who.is_user() || matches!(self.see.who, Caller::Script {} | Caller::Core {})
    }
    /// The text of a file, for them: **its head names no folder that they aren't told of,** and to whoever is elsewhere each as a command names
    /// it ([`Scope::told`]). `field`: the one that says where it is offered.
    ///
    /// **Such a text is not the file.** It has other names for folders in it, and no comments in its head. So whoever writes a whole file that came
    /// back from somebody who was told one (`AgentProfileSet`) takes only what they changed over into the file that is there, or refuses.
    fn text<T>(&self, file: &File<T>, scope: Result<&Scope, &String>, of: Of, field: Field) -> Arc<str> {
        let Some(names) = scope.ok().and_then(|scope| scope.names_told(&self.see, self.only())) else { return file.text.clone() };
        let names = if of == Of::Skill { Value::Names(names) } else { Value::List(names) };
        // (whoever could read its scope could read its head)
        Head::read(&file.text, of).map_or_else(|_| "".into(), |head| head.retold(field, &names).into())
    }
    fn has_own(&self, own: &Own) -> bool {
        self.only().is_none_or(|who| who.harnesses.contains(&own.harness) && own.folder() == self.account)
    }
    fn place(&self) -> Option<&Place> {
        self.project.and_then(|project| workspace::main_of(self.see.model, project))
    }
    fn root(&self, root: &Root) -> Option<&'a Stands> {
        self.see.model[Library].roots.get(root)
    }
    fn holds(&self, root: &Root) -> Option<&'a Contents> {
        self.root(root).map(|it| &*it.holds)
    }
    /// Those that they look at, and none that has to do with others alone.
    fn roots(&self) -> Vec<Root> {
        let own = |root: &Root| match root {
            Root::Own(harness, account) => owns(self.see.model).any(|own| own.is_of(harness, account.as_ref()) && self.has_own(own)),
            _ => true,
        };
        scan::roots(self.see.model, self.project).into_iter().filter(own).collect()
    }
}
fn owns(model: &Model) -> impl Iterator<Item = &Own> {
    model[Library].folders.iter().flat_map(|(_, all)| &all.own)
}

// ---- Deckhand's skills

/// A skill that somebody can have.
struct Skill<'a> {
    id: SkillId,
    name: &'a str,
    /// `None`: nobody has ever been able to read it.
    file: Option<&'a File<head::SkillSays>>,
    unread: bool,
}
/// The scope of what nobody can read.
static NOBODYS: String = String::new();
impl<'a> Skill<'a> {
    fn scope(&self) -> Result<&'a Scope, &'a String> {
        // (an update brings Deckhand's own, and nobody else is given one by that name)
        self.file.filter(|_| !DECKHANDS_OWN.contains(&self.name)).map_or(Err(&NOBODYS), |file| file.says.scope.as_ref())
    }
    fn status(&self) -> SkillStatus {
        self.file.map_or(SkillStatus::Draft, |file| file.says.status)
    }
    fn is_for(&self, harness: &HarnessId) -> bool {
        self.scope().is_ok_and(|scope| scope.is_for_harness(harness))
    }
    fn is_shadowed_by(&self, native: &NativeOne<'_>) -> bool {
        self.status() == SkillStatus::Active && native.kind == NativeKind::Skill && native.name == self.name && native.harnesses().any(|it| self.is_for(it))
    }
}
/// **An agent finds no draft,** whatever it may: whoever is to have one names it. `asks`: what they name.
fn skills<'a>(reader: &Reader<'a>, asks: &Asked<'_>) -> Vec<Skill<'a>> {
    let is_found = |it: &Skill<'_>| it.status() != SkillStatus::Draft || reader.finds_drafts() || asks.skill == Some(&it.id);
    let all = reader.holds(&Root::Skills).into_iter().flat_map(|holds| &holds.skills);
    let skill = |(name, known): (&'a String, &'a Known<head::SkillSays>)| Some(Skill { id: name.parse().ok()?, name, file: known.file.as_deref(), unread: known.unread.is_some() });
    all.filter_map(skill).filter(|it| reader.has(it.scope()) && is_found(it)).collect()
}
fn skill_row(reader: &Reader<'_>, it: &Skill<'_>, natives: &[NativeOne<'_>], whole: bool) -> SkillRow {
    let see = &reader.see;
    let says = it.file.map(|file| &file.says);
    let is = |what: fn(&head::SkillSays) -> bool| says.is_some_and(what);
    let told = it.scope().ok().map(|scope| scope.told(see, reader.only()));
    let shadowed_by: Vec<_> = natives.iter().filter(|native| it.is_shadowed_by(native)).flat_map(|native| native.shadows(see, |harness| it.is_for(harness))).collect();
    let beside = it.file.map(|file| &file.beside);
    let (uses, last_used) = super::skill::uses::uses_of(see.model, &it.id);
    let files = super::skill::trust::skill_files(see.model, &it.id, beside);
    SkillRow {
        skill: it.id.clone(),
        origin: if STARTING_SKILLS.contains(&it.name) { SkillOrigin::StartingPoint } else { SkillOrigin::User },
        description: shown(says.map_or("", |says| &says.description)),
        version: says.map_or(1, |says| says.version),
        status: it.status(),
        by_agent: is(|it| it.by_agent),
        locked: is(|it| it.locked),
        pinned: is(|it| it.pinned),
        uses,
        files,
        atlas_may_change: is(|it| it.atlas_may_change),
        other_projects: told.as_ref().map(|(_, others)| *others).filter(|others| *others > 0),
        scope: told.map(|(scope, _)| scope),
        last_used,
        path: it.file.and_then(|file| see.host(&file.at)),
        hash: it.file.map(|file| file.hash),
        text: it.file.filter(|_| whole).and_then(|file| Text::new(&*reader.text(file, it.scope(), Of::Skill, Field::SCOPE_FOLDERS)).ok()),
        evidence: says.filter(|it| !it.evidence.is_empty()).and_then(|it| Text::new(secrets::hidden(&it.evidence)).ok()),
        for_this_project: reader.project.map(|_| it.scope().is_ok_and(|scope| scope.is_for_place(reader.place()))),
        shadowed_by: Some(shadowed_by).filter(|all| !all.is_empty()),
    }
}

/// What somebody can find when they search: `W3-D`'s search asks this, and never the files.
pub struct Searchable {
    pub skill: SkillId,
    pub description: Line,
    pub status: SkillStatus,
    /// Whose it is: everyone's, or that of each of these folders with all projects in it.
    pub owners: Vec<memory::Owner>,
    /// The whole file, but for the names of folders that they aren't told of.
    pub text: Arc<str>,
    /// Of the file.
    pub hash: Sha256,
}
/// The skills that somebody can find, by the same rule as the list. An archived one is none of them, nor one that can't be read right now.
pub fn for_search(model: &Model, who: &Caller) -> Vec<Searchable> {
    let Ok(reader) = Reader::new(See { model, who, client: None }, None) else { return vec![] };
    let found = skills(&reader, &Asked::default()).into_iter().filter(|it| !it.unread && it.status() != SkillStatus::Archived);
    let found = found.filter_map(|it| {
        let (file, scope) = (it.file?, it.scope().ok()?);
        let mut owners = scope.owners(reader.only());
        owners.retain(|owner| !matches!(reader.theirs, Theirs::Known) || *owner != memory::Owner::Unknown);
        let text = reader.text(file, Ok(scope), Of::Skill, Field::SCOPE_FOLDERS);
        Some(Searchable { description: shown(&file.says.description), status: file.says.status, owners, text, hash: file.hash, skill: it.id })
    });
    found.collect()
}

// ---- profiles

pub(super) fn can_see_project(cx: &Cx<'_>, project: ProjectId) -> Result<(), Refusal> {
    Reader::new(cx.see(), Some(project)).map(drop)
}
pub(super) fn can_change(cx: &Cx<'_>, file: &head::ProfileSays) -> bool {
    Reader::new(cx.see(), None).is_ok_and(|reader| reader.has(file.scope.as_ref()) && !file.scope.as_ref().is_ok_and(|scope| scope.names_told(&reader.see, reader.only()).is_some()))
}

/// A profile of the user's, or one of Deckhand's roles.
struct Profile<'a> {
    role: &'a str,
    /// It is only there.
    project: Option<ProjectId>,
    known: Option<&'a Known<head::ProfileSays>>,
    archived: bool,
}
impl<'a> Profile<'a> {
    fn file(&self) -> Option<&'a File<head::ProfileSays>> {
        self.known?.file.as_deref()
    }
    fn is_builtin(&self) -> bool {
        self.project.is_none() && role(self.role).is_some()
    }
    fn scope(&self) -> Result<&'a Scope, &'a String> {
        static EVERYWHERE: Scope = Scope { folders: vec![], harnesses: vec![], models: vec![] };
        if self.known.is_none() { Ok(&EVERYWHERE) } else { self.file().map_or(Err(&NOBODYS), |file| file.says.scope.as_ref()) }
    }
    fn is_for(&self, harness: &HarnessId) -> bool {
        self.scope().is_ok_and(|scope| scope.is_for_harness(harness))
    }
    fn is_shadowed_by(&self, native: &NativeOne<'_>) -> bool {
        !self.archived && native.kind == NativeKind::AgentProfile && native.name.eq_ignore_ascii_case(self.role) && native.harnesses().any(|it| self.is_for(it))
    }
}
/// Deckhand's roles first, and then the others by their names. One of a project's that has the name of a role is none.
fn profiles<'a>(reader: &Reader<'a>, edit: Option<&Line>) -> Vec<Profile<'a>> {
    let global = reader.holds(&Root::Instructions);
    let project = reader.place().and_then(|place| reader.holds(&Root::Project(place.clone())));
    let mut all = vec![];
    for role in ROLES.iter() {
        let known = global.and_then(|all| all.profiles.get(role.name));
        let opens = reader.see.who.is_user() && edit.is_some_and(|it| it.as_str() == role.name);
        if known.is_some() || (role.is_on || opens) && global.is_none_or(|all| !all.archived.contains_key(role.name)) {
            all.push(Profile { role: role.name, project: None, known, archived: false });
        }
    }
    for (holds, project) in [(global, None), (project, reader.project)] {
        let Some(holds) = holds else { continue };
        for (name, known) in &holds.profiles {
            if role(name).is_none() {
                all.push(Profile { role: name, project, known: Some(known), archived: false });
            }
        }
        if reader.see.who.is_user() {
            for (name, known) in &holds.archived {
                if project.is_none() || role(name).is_none() {
                    all.push(Profile { role: name, project, known: Some(known), archived: true });
                }
            }
        }
    }
    all.retain(|it| reader.has(it.scope()) && reader.only().is_none_or(|who| for_owner(reader.see.model, who, reader.place(), &Line::cleaned(it.role)).is_ok()));
    if reader.only().is_some() {
        // (the project's own stands before the user's of the same name)
        let own: Vec<_> = all.iter().filter(|it| it.project.is_some()).map(|it| it.role).collect();
        all.retain(|it| it.project.is_some() || !own.contains(&it.role));
    }
    all
}
fn profile_row(reader: &Reader<'_>, it: &Profile<'_>, natives: &[NativeOne<'_>], whole: bool) -> ProfileRow {
    let (see, file) = (&reader.see, it.file());
    let builtin = role(it.role).filter(|_| it.is_builtin());
    let customized = file.is_some_and(|file| builtin.is_none_or(|it| it.edited(&file.text)));
    let shipped = builtin.filter(|_| !customized && it.known.is_none_or(|it| it.unread.is_none()));
    let mut fields = profile::fields(it.role, file.map(|file| &file.says));
    fields.projects = it.scope().ok().and_then(|scope| scope.places_told(see, reader.only()));
    fields.harnesses = it.scope().ok().and_then(|scope| NonEmpty::new(scope.harnesses.clone())).map(|harnesses| OrAll::This(TheseHarnesses { harnesses }));
    let shadowed_by: Vec<_> = natives.iter().filter(|native| it.is_shadowed_by(native)).flat_map(|native| native.shadows(see, |harness| it.is_for(harness))).collect();
    let unread = it.known.and_then(|known| known.unread.as_ref()).map(|why| see.line(why));
    let newer = builtin.filter(|_| customized).and_then(|role| role.update(&file?.text, whole && see.only_here(()).is_some()));
    let problems = file.into_iter().flat_map(|file| &file.says.problems).map(|why| Line::cleaned(why)).chain(unread).chain(newer).collect();
    let text = if whole {
        shipped.map(|it| Text::new(it.text).expect("a shipped profile")).or_else(|| file.and_then(|file| Text::new(&*reader.text(file, it.scope(), Of::Profile, Field::FOLDERS)).ok()))
    } else {
        None
    };
    ProfileRow {
        role: Line::cleaned(it.role),
        scope: it.project.map_or(ProfileScope::Everywhere(ProfileEverywhere {}), |project| ProfileScope::Project(ProfileInProject { project })),
        builtin: it.is_builtin(),
        customized,
        read_only: fields.mode.as_ref().is_some_and(|mode| mode.as_str() == head::READS),
        fields,
        tokens: tokens(shipped.map_or_else(|| file.map_or("", |file| &*file.text), |it| it.text)),
        problems,
        path: file.and_then(|file| see.host(&file.at)),
        title: file.and_then(|file| file.says.title.clone()),
        archived: file.filter(|_| it.archived).map(|it| it.written),
        hash: file.map(|file| file.hash).or_else(|| it.known.is_none().then(|| ledger::Image::Nothing.hash())),
        text,
        default_text: builtin.filter(|_| whole).and_then(|it| Text::new(it.text).ok()),
        shadowed_by: Some(shadowed_by).filter(|all| !all.is_empty()),
    }
}

fn held(model: &Model, holds: &Contents, role: &str) -> bool {
    profile::paths(holds, role).is_some_and(|(active, archive)| ledger::is_open(model, &active) || ledger::is_open(model, &archive))
}

/// The profile that an agent of this harness starts with in this project. **What nobody can read right now starts nobody,** also in the place
/// of one that it would go before: with the other one an agent could do more than the user lets it.
pub fn for_a_start(model: &Model, who: &For, role: &Line) -> Result<super::Profile, Refusal> {
    for_owner(model, who, who.place.as_ref(), role)
}
fn for_owner(model: &Model, who: &For, owner: Option<&Place>, role: &Line) -> Result<super::Profile, Refusal> {
    let not_now = |why: String| Refusal::new(ErrorCode::NotNow, why);
    let name = role.as_str();
    let ours = super::role(name);
    let is_ours = ours.is_some();
    let project = owner.cloned().map(Root::Project).filter(|_| !is_ours);

    for root in project.into_iter().chain([Root::Instructions]) {
        // (without a main folder, there is none of the user's)
        let is_there = matches!(root, Root::Project(_)) || model[Library].folders.iter().any(|(_, all)| all.instructions.is_some());
        let stands = model[Library].roots.get(&root);
        let holds = match stands {
            _ if !is_there => continue,
            Some(it) if it.is_fresh() => &it.holds,
            _ => return Err(not_now("The profiles are still being read. Try it again.".into())),
        };
        if held(model, holds, name) {
            return Err(not_now("This profile is being changed.".into()));
        }
        let Some(known) = holds.profiles.get(name) else {
            if is_ours && holds.archived.contains_key(name) {
                return Err(Refusal::new(ErrorCode::NotFound, "This profile is switched off."));
            }
            if let Some(why) = stands.filter(|it| it.missed).and_then(|it| it.problem.as_ref()) {
                return Err(not_now(format!("Nobody can tell whether the user has a profile {role}. {}", why.told())));
            }
            continue;
        };
        let file = match (&known.file, &known.unread) {
            (Some(file), None) => file,
            (_, why) => return Err(not_now(format!("The profile {role} can't be read. {}", why.as_ref().map_or("", |why| why.told())))),
        };
        let is_for = file.says.scope.as_ref().map_err(|_| not_now(format!("Where the profile {role} is offered can't be read, so nobody gets it.")))?;
        if is_for.holds(who) {
            return Ok(super::Profile { role: role.clone(), builtin: is_ours, fields: profile::fields(name, Some(&file.says)) });
        }
        if is_ours {
            return Err(Refusal::new(ErrorCode::NotFound, format!("The user offers the profile {role} to other harnesses or projects.")));
        }
    }
    if ours.is_some_and(|it| it.is_on) {
        return Ok(super::Profile { role: role.clone(), builtin: true, fields: profile::fields(name, None) });
    }
    Err(Refusal::new(ErrorCode::NotFound, format!("There is no profile {role} here.")))
}

// ---- what harnesses have themselves

/// One, however many ways lead there.
struct NativeOne<'a> {
    kind: NativeKind,
    name: &'a str,
    own: &'a Own,
    file: Option<&'a File<Native>>,
    at: &'a Place,
    /// Other harnesses that read the same one, and other paths to it.
    also: Vec<HarnessId>,
    links: Vec<&'a Place>,
}
impl NativeOne<'_> {
    fn harnesses(&self) -> impl Iterator<Item = &HarnessId> {
        [&self.own.harness].into_iter().chain(&self.also)
    }
    /// Each harness that gets this one and `is_for`, as well.
    fn shadows(&self, see: &See<'_>, is_for: impl Fn(&HarnessId) -> bool) -> Vec<Shadow> {
        let all = self.harnesses().filter(|it| is_for(it));
        // (Pi takes its own, and the others Deckhand's)
        let shadow = |harness: &HarnessId| Shadow { harness: harness.clone(), wins: harness.as_str() == "pi", path: see.host(self.at), account: self.own.name() };
        all.map(shadow).collect()
    }
}
fn natives<'a>(reader: &Reader<'a>, include: impl Fn(&Own) -> bool) -> Vec<NativeOne<'a>> {
    let mut all: Vec<NativeOne<'a>> = vec![];
    let mut seen: BTreeMap<(NativeKind, &Place), usize> = BTreeMap::new();
    for own in owns(reader.see.model).filter(|own| reader.has_own(own) && include(own)) {
        let Some(holds) = reader.holds(&Root::Own(own.harness.clone(), own.folder())) else { continue };
        for ((kind, name, at), known) in &holds.own {
            let file = known.file.as_deref();
            let real = file.map_or(at, |file| &file.says.real);
            if let Some(same) = seen.get(&(*kind, real)).map(|same| &mut all[*same]) {
                if same.own.harness != own.harness && !same.also.contains(&own.harness) {
                    same.also.push(own.harness.clone());
                }
                if same.at != at && !same.links.contains(&at) {
                    same.links.push(at);
                }
                continue;
            }
            seen.insert((*kind, real), all.len());
            all.push(NativeOne { kind: *kind, name, own, file, at, also: vec![], links: vec![] });
        }
    }
    all
}
/// `ours`: Deckhand's own of the same name that somebody is offered, and for which harnesses.
fn native_row(see: &See<'_>, it: &NativeOne<'_>, in_deckhand: bool, shadows: bool) -> NativeRow {
    let says = it.file.map(|file| &file.says);
    let under_link = says.is_some_and(|says| says.under_link);
    let shared = owns(see.model).filter_map(|own| own.shared_skills.as_ref()).any(|dir| dir.way_to(it.at).is_some() || says.is_some_and(|s| dir.way_to(&s.real).is_some()));
    let links: Vec<_> = it.links.iter().filter_map(|at| see.host(at)).collect();
    NativeRow {
        kind: it.kind,
        name: Line::cleaned(it.name),
        harness: it.own.harness.clone(),
        in_deckhand,
        can_archive: it.own.can_change && !shared && !under_link && it.file.is_some(),
        path: see.host(it.at),
        description: says.map(|says| shown(&says.description)).filter(|it| !it.as_str().is_empty()),
        account: it.own.name(),
        is_link: says.map(|says| says.is_link),
        under_link: says.map(|says| says.under_link),
        can_remove: None,
        also: Some(it.also.clone()).filter(|all| !all.is_empty()),
        files: it.file.map(|file| file.beside.names.clone()).filter(|all| !all.is_empty()),
        links: Some(links).filter(|all| !all.is_empty()),
        format: says.map(|says| Line::cleaned(says.format)),
        project: None,
        shadows: Some(shadows),
        tokens: it.file.map(|file| tokens(&file.text)),
        on: None,
        transport: None,
    }
}

// ---- all of it

/// What somebody names.
#[derive(Default)]
struct Asked<'a> {
    /// These two are told with their texts.
    skill: Option<&'a SkillId>,
    role: Option<&'a Line>,
}
struct Lists {
    skills: Vec<SkillRow>,
    profiles: Vec<ProfileRow>,
    native: Vec<NativeRow>,
    as_of: Option<Wall>,
    refreshing: bool,
    problem: Option<Line>,
}
fn lists(reader: &Reader<'_>, asks: &Asked<'_>) -> Lists {
    let see = &reader.see;
    let (skills, profiles, natives) = (skills(reader, asks), profiles(reader, asks.role), natives(reader, |_| true));
    let skill_rows: Vec<_> = skills.iter().map(|it| skill_row(reader, it, &natives, asks.skill == Some(&it.id))).collect();
    let profile_rows: Vec<_> = profiles.iter().map(|it| profile_row(reader, it, &natives, asks.role.is_some_and(|role| role.as_str() == it.role))).collect();
    // (by what they are, and never by the rows: whoever is elsewhere is told no path, and then two are alike there)
    let native = natives.iter().map(|it| {
        let (in_deckhand, shadows) = if it.kind == NativeKind::Skill {
            (skills.iter().any(|ours| ours.name == it.name && ours.status() != SkillStatus::Archived), skills.iter().any(|ours| ours.is_shadowed_by(it)))
        } else {
            (profiles.iter().any(|ours| ours.role.eq_ignore_ascii_case(it.name)), profiles.iter().any(|ours| ours.is_shadowed_by(it)))
        };
        native_row(see, it, in_deckhand, shadows)
    });
    let native = native.collect();

    let roots = reader.roots();
    let stands: Vec<_> = roots.iter().map(|root| reader.root(root)).collect();
    let as_of = stands.iter().map(|it| it.and_then(|it| it.as_of)).collect::<Option<Vec<_>>>().and_then(|all| all.into_iter().min());
    let refreshing = stands.iter().any(|it| it.is_none_or(Stands::is_being_read));
    // (which of the user's files can't be read is for the user alone: it can be another project's)
    let of_one = |holds: &Contents| {
        let is_theirs = |scope: Option<&Result<Scope, String>>| reader.has(scope.map_or(Err(&NOBODYS), Result::as_ref));
        let skills = holds.skills.iter().filter(|(_, it)| is_theirs(it.file.as_ref().map(|file| &file.says.scope))).map(|(name, it)| (name, &it.unread));
        let profiles = holds.profiles.iter().filter(|(_, it)| is_theirs(it.file.as_ref().map(|file| &file.says.scope))).map(|(name, it)| (name, &it.unread));
        let all = skills.chain(profiles).chain(holds.own.iter().map(|((_, name, _), it)| (name, &it.unread)));
        all.filter_map(|(name, why)| Some(format!("{name}: {}", see.words(why.as_ref()?)))).next()
    };
    let has_main = see.model[Library].folders.iter().any(|(_, all)| all.skills.is_some());
    let problem = stands.iter().flatten().find_map(|it| it.problem.as_ref()).map(|why| see.words(why));
    let problem = problem.or_else(|| (!has_main).then(|| "Deckhand has no main folder yet, so there are no skills and profiles of the user's.".into()));
    let problem = problem.or_else(|| stands.iter().flatten().filter(|_| see.who.is_user()).find_map(|it| of_one(&it.holds)));
    Lists { skills: skill_rows, profiles: profile_rows, native, as_of, refreshing, problem: problem.map(|why| Line::cleaned(&why)) }
}

/// For the view. `None`: nobody has said yet where the library is.
pub fn library(see: &See<'_>) -> Option<LibraryView> {
    see.model[Library].folders.get(&())?;
    let all = lists(&Reader::new(*see, None).ok()?, &Asked::default());
    let Lists { skills, profiles, native, as_of, refreshing, problem } = all;
    Some(LibraryView { skills, profiles, native, refreshing, as_of, problem })
}

// ---- the commands

/// A list that somebody asks for. They get what is there now, or, if a disk takes too long for that, what was known before.
trait List: CommandArgs + std::fmt::Debug + Clone + PartialEq + 'static {
    fn project(&self) -> Option<ProjectId> {
        None
    }
    fn told(&self, reader: &Reader<'_>) -> Result<Self::Reply, Refusal>;
}
#[derive(Debug, Clone, PartialEq)]
struct Asks<C> {
    list: C,
    roots: Vec<Root>,
    since: UnitNo,
}
fn asks<C: List>(cx: &mut Cx<'_>, list: C) -> Outcome<C::Reply> {
    let roots = Reader::new(cx.see(), list.project())?.roots();
    scan::want(cx, &roots);
    let since = cx.unit();
    if scan::are_read_since(cx.model, &roots, since) {
        return list.told(&Reader::new(cx.see(), list.project())?).map(Into::into);
    }
    cx.wait(on::word(scan::ANSWERS_IN), Asks { list, roots, since })
}
impl<C: List> Step for Asks<C> {
    type Came = ();
    type Reply = C::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<C::Reply> {
        came.or_else(|why| if why.code() == ErrorCode::Timeout { Ok(()) } else { Err(why) })?;
        self.list.told(&Reader::new(cx.see(), self.list.project())?).map(Into::into)
    }
}
/// Something was read: whoever waited for just that goes on.
pub fn answers(cx: &mut Cx<'_>) {
    fn those<C: List>(cx: &mut Cx<'_>) {
        let is_read = |it: &&Asks<C>| scan::are_read_since(cx.model, &it.roots, it.since);
        let read: Vec<_> = cx.waiting::<Asks<C>>().filter(is_read).cloned().collect();
        cx.end::<Asks<C>>(&(), |it| read.contains(it));
    }
    catalog::answers(cx);
    those::<SkillList>(cx);
    those::<AgentProfileList>(cx);
}
/// For a list that came before anybody was through with reading.
fn late(all: &Lists) -> Option<Line> {
    all.problem.clone().or_else(|| all.refreshing.then(|| Line::cleaned("It takes long to read the files. This is as it was before.")))
}

impl Handle<Library> for SkillList {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Reader::new(cx.see(), self.project).map(|_| Target::new(Reach::OwnSession, Is::Shared))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SkillListReply> {
        asks(cx, self)
    }
}
impl List for SkillList {
    fn project(&self) -> Option<ProjectId> {
        self.project
    }
    fn told(&self, reader: &Reader<'_>) -> Result<SkillListReply, Refusal> {
        let mut all = lists(reader, &Asked { skill: self.edit.as_ref(), ..Asked::default() });
        let problem = late(&all);
        if let Some(skill) = &self.edit {
            all.skills.retain(|it| it.skill == *skill);
            let known = reader.holds(&Root::Skills).and_then(|holds| holds.skills.get(&skill.to_string()));
            let found = all.skills.first().ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no skill {skill}.")))?;
            if let Some(why) = known.and_then(|known| known.unread.as_ref()) {
                return Err(Refusal::new(ErrorCode::NotNow, format!("The skill {skill} can't be read. {}", reader.see.words(why))));
            }
            debug_assert!(found.text.is_some(), "whoever reads one that is there gets its text");
        } else {
            all.skills.retain(|it| self.status.map_or(it.status != SkillStatus::Archived, |status| it.status == status));
        }
        all.native.retain(|it| self.native == Some(true) && it.kind == NativeKind::Skill);
        Ok(SkillListReply { skills: all.skills, native: all.native, as_of: all.as_of, problem })
    }
}
impl Handle<Library> for AgentProfileList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentProfileListReply> {
        asks(cx, self)
    }
}
impl List for AgentProfileList {
    fn told(&self, reader: &Reader<'_>) -> Result<AgentProfileListReply, Refusal> {
        let mut all = lists(reader, &Asked { role: self.edit.as_ref(), ..Asked::default() });
        let problem = late(&all);
        if let Some(role) = &self.edit {
            all.profiles.retain(|it| it.role == *role);
            if all.profiles.is_empty() {
                return Err(Refusal::new(ErrorCode::NotFound, format!("There is no profile {role}.")));
            }
        }
        all.native.retain(|it| it.kind == NativeKind::AgentProfile);
        Ok(AgentProfileListReply { profiles: all.profiles, native: all.native, templates: profile::templates(), as_of: all.as_of, problem })
    }
}

/// What a file says, without what is secret in it.
fn shown(text: &str) -> Line {
    Line::cleaned(&secrets::hidden(text))
}
fn count(n: u64) -> Count {
    Count::new(n).unwrap_or(Count::MAX)
}
/// About as many as a model counts.
fn tokens(text: &str) -> Count {
    count(text.len().div_ceil(4) as u64)
}
