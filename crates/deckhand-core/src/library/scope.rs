//! Where a skill or a profile is offered: in which folders, with which harnesses, for which models.
//!
//! - **Files name folders, and commands name projects.** A folder stays what the file says, also one that is no project here, and one that
//!   nobody can find: then nobody works in it.
//! - **What stands for a folder** is `workspace`'s to say: a worktree is its main checkout, with the folder inside it kept.
//! - **Whether somebody is offered something** is [`Scope::holds`] alone, a function of what the file says and of who asks. What can't be
//!   read is an `Err` beside a scope and never an empty one: an empty one is everywhere.

use std::iter::once;

use deckhand_protocol::{
    activity::NonEmpty,
    command::library::ToolScope,
    error::{ErrorCode, Refusal},
    id::ProjectId,
    text::{FileArg, HarnessId, Line},
    which::{Everything, OrAll, ThesePlaces, Yes},
};
use sha2::{Digest as _, Sha256};

use super::head::{self, Field, Head, Value};
use crate::{
    engine::{Cx, io::files::Files},
    memory::Owner,
    model::{Model, place::Place},
    views::See,
    workspace::{self, Mains},
};

/// What isn't named doesn't matter.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scope {
    pub folders: Vec<Named>,
    pub harnesses: Vec<HarnessId>,
    pub models: Vec<Line>,
}
/// A folder that a file names.
#[derive(Clone, PartialEq)]
pub struct Named {
    /// As it is written there.
    written: String,
    at: Place,
    /// What stands for it. `None`: nobody can tell, so nobody works there.
    stands: Option<Place>,
}
/// (`written` is a path)
impl std::fmt::Debug for Named {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Named({:?}, {:?})", self.at, self.stands)
    }
}

/// Who would get it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct For {
    /// A Pi that runs on a model of Antigravity is both.
    pub harnesses: Vec<HarnessId>,
    /// What stands for the folder that they work in. `None`: that is no project, or nobody can tell.
    pub place: Option<Place>,
    /// As its harness says it. `None`: nobody knows it yet.
    pub model: Option<Line>,
}
impl For {
    pub fn new(model: &Model, harness: Option<&HarnessId>, project: Option<ProjectId>, folder: Option<&Place>, runs_on: Option<&Line>) -> Self {
        let of_project = || project.and_then(|project| workspace::main_of(model, project)).cloned();
        let place = project.and_then(|_| folder.and_then(|folder| workspace::main_at(model, folder)).or_else(of_project));
        let provider = runs_on.and_then(|it| it.as_str().trim().split_once('/')).map(|(provider, _)| provider.to_lowercase());
        let is_antigravity = provider.is_some_and(|it| it == "antigravity" || it.starts_with("antigravity-"));
        let also = harness.filter(|it| it.as_str() == "pi" && is_antigravity).and_then(|_| head::harness("antigravity"));
        Self { harnesses: harness.cloned().into_iter().chain(also).collect(), place, model: runs_on.cloned() }
    }
}

impl Scope {
    /// **The one rule.** Each of the three that names something has to fit.
    pub fn holds(&self, who: &For) -> bool {
        self.is_for_place(who.place.as_ref())
            && (self.harnesses.is_empty() || who.harnesses.iter().any(|it| self.is_for_harness(it)))
            && (self.models.is_empty() || who.model.as_ref().is_some_and(|model| self.models.iter().any(|it| fits(it.as_str(), model.as_str()))))
    }
    pub fn is_for_place(&self, place: Option<&Place>) -> bool {
        self.folders.is_empty() || place.is_some_and(|place| self.folders.iter().any(|it| it.has(place)))
    }

    pub fn is_for_harness(&self, harness: &HarnessId) -> bool {
        self.harnesses.is_empty() || self.harnesses.contains(harness)
    }
    /// Whether anybody can say whose it is.
    pub fn is_somebodys(&self) -> bool {
        self.folders.is_empty() || self.folders.iter().any(|it| it.stands.is_some())
    }

    // ---- what a file says

    pub fn of_a_skill(head: &Head<'_>, home: &Place) -> Result<Self, String> {
        let known = [Field::SCOPE_FOLDERS, Field::SCOPE_HARNESSES, Field::SCOPE_MODELS];
        if let Some(other) = head.others("scope_", &known) {
            return Err(format!("`{other}` is nothing that this Deckhand knows"));
        }
        let [folders, harnesses, models] = known.map(|field| {
            let Some(line) = head.one_line(field)? else { return Ok(vec![]) };
            let names = names(&line);
            let is_bad = |name: &String| name.is_empty() || name.contains(|c: char| c.is_control() || "[]{}".contains(c));
            if names.iter().any(is_bad) || line.starts_with('-') { Err(format!("`{}` has to be names with commas between them", field.0[0])) } else { Ok(names) }
        });
        Self::of(head, folders?, harnesses?, models?, home)
    }
    pub fn of_a_profile(head: &Head<'_>, home: &Place) -> Result<Self, String> {
        let [folders, harnesses] = [Field::FOLDERS, Field::HARNESSES].map(|field| match head.list(field)? {
            Some(none) if none.is_empty() => Err(format!("`{}` names nothing that can be read", field.0[0])),
            all => Ok(all.unwrap_or_default()),
        });
        Self::of(head, folders?, harnesses?, vec![], home)
    }
    fn of(head: &Head<'_>, folders: Vec<String>, harnesses: Vec<String>, models: Vec<String>, home: &Place) -> Result<Self, String> {
        let folder = |written: String| {
            let at = written.strip_prefix("~/").map_or_else(|| Place::new(&written).ok(), |inside| home.inside(inside));
            let at = at.ok_or_else(|| format!("{written} is no whole path of a folder"))?;
            Ok::<_, String>(Named { written, at, stands: None })
        };
        let model = |name: String| if plain(&name).is_empty() { Err(format!("{name} is no model")) } else { Line::new(name).map_err(|why| why.to_string()) };
        let scope = Self {
            folders: folders.into_iter().map(folder).collect::<Result<_, _>>()?,
            harnesses: harnesses.iter().map(|name| head::harness(name).ok_or_else(|| format!("{name} is no harness"))).collect::<Result<_, _>>()?,
            models: models.into_iter().map(model).collect::<Result<_, _>>()?,
        };
        // (nobody can tell what such a line was to say: it can be the one that narrows it)
        head.stray().map_or(Ok(scope), |_| Err("its head has a line that says nothing".into()))
    }
    /// Finds out what stands for each folder.
    pub fn look(&mut self, files: &mut dyn Files, mains: &Mains) {
        self.folders.iter_mut().for_each(|it| it.stands = mains.at(files, &it.at));
    }

    // ---- what a command says

    /// `was`: the one that the file has. A folder that stays is written as it was.
    pub fn from_command(cx: &Cx<'_>, said: &OrAll<ToolScope>, was: Option<&Self>) -> Result<Self, Refusal> {
        Self::from_fields(cx, said, was, true)
    }
    pub fn profile_folders(cx: &Cx<'_>, said: &OrAll<ThesePlaces>, was: Option<&Self>) -> Result<Option<Value>, Refusal> {
        let OrAll::This(places) = said else { return Ok(None) };
        places.check().map_err(|why| Refusal::new(ErrorCode::BadArguments, why))?;
        let scope = ToolScope { projects: places.projects.clone(), folders: places.folders.clone(), harnesses: None, models: None };
        let fields = Self::from_fields(cx, &OrAll::This(scope), was, false)?;
        Ok(Some(Value::List(fields.folders.into_iter().map(|it| it.written).collect())))
    }
    fn from_fields(cx: &Cx<'_>, said: &OrAll<ToolScope>, was: Option<&Self>, csv: bool) -> Result<Self, Refusal> {
        let OrAll::This(said) = said else { return Ok(Self::default()) };
        let same = |fits: &dyn Fn(&Named) -> bool| was.and_then(|was| was.folders.iter().find(|it| fits(it))).cloned();
        let written = |at: &Place| at.told().into_string();
        let no_csv = |at: &Place| Refusal::new(ErrorCode::BadArguments, format!("There is a comma or a bracket in the path of {}, and a skill's file can't name such a folder.", at.name()));
        let is_plain = |at: &Place| !written(at).contains([',', '[', ']', '{', '}']);
        let project = |project: &ProjectId| {
            workspace::is_listed(cx.model, *project)?;
            let (at, stands) = (workspace::folder_of(cx.model, *project)?.clone(), workspace::main_of(cx.model, *project).cloned());
            let is_it = |it: &Named| it.at == at || it.stands.is_some() && it.stands == stands;
            Ok(same(&is_it).unwrap_or_else(|| Named { written: written(&at), at, stands }))
        };
        let folder = |folder: &FileArg| {
            if let Some(it) = same(&|it| stands_for(&it.at) == *folder) {
                return Ok(it);
            }
            let at = cx.place(folder, None)?;
            if at.folder().is_none() {
                return Err(Refusal::new(ErrorCode::BadArguments, "Everything is in `/`. Name a folder, or offer it everywhere."));
            }
            Ok(same(&|it| it.at == at).unwrap_or_else(|| Named { written: written(&at), stands: workspace::main_at(cx.model, &at), at }))
        };
        let projects = said.projects.iter().flat_map(NonEmpty::as_slice).map(project);
        let folders: Vec<Named> = projects.chain(said.folders.iter().flat_map(NonEmpty::as_slice).map(folder)).collect::<Result<_, Refusal>>()?;
        if csv && let Some(bad) = folders.iter().find(|it| !is_plain(&it.at) && was.is_none_or(|was| !was.folders.contains(it))) {
            return Err(no_csv(&bad.at));
        }
        let models: Vec<Line> = said.models.clone().map(Into::into).unwrap_or_default();
        if let Some(bad) = models.iter().find(|it| plain(it.as_str()).is_empty() || it.as_str().contains([',', '[', ']', '{', '}'])) {
            return Err(Refusal::new(ErrorCode::BadArguments, format!("{bad} is no name of a model.")));
        }
        // (`agy` is Antigravity here, too)
        let harnesses = said.harnesses.iter().flat_map(NonEmpty::as_slice).map(|it| head::harness(it.as_str()).unwrap_or_else(|| it.clone())).collect();
        Ok(Self { folders, harnesses, models })
    }
    /// Each field of a skill's head that says it. `None`: without that field.
    pub fn in_a_skill(&self) -> [(Field, Option<Value>); 3] {
        let names = |all: Vec<String>| (!all.is_empty()).then_some(Value::Names(all));
        [
            (Field::SCOPE_FOLDERS, names(self.folders.iter().map(|it| it.written.clone()).collect())),
            (Field::SCOPE_HARNESSES, names(self.harnesses.iter().map(ToString::to_string).collect())),
            (Field::SCOPE_MODELS, names(self.models.iter().map(ToString::to_string).collect())),
        ]
    }

    // ---- what somebody is told

    /// As a command takes it. `only`: whoever works at this place hears of no other. Then how many others there are.
    pub fn told(&self, see: &See<'_>, only: Option<&For>) -> (OrAll<ToolScope>, u32) {
        let (projects, folders, others) = self.places(see, only);
        let harnesses = self.harnesses.clone().try_into().ok();
        let scope = ToolScope { projects: projects.try_into().ok(), folders: folders.try_into().ok(), harnesses, models: self.models.clone().try_into().ok() };
        (if *self == Self::default() { everything() } else { OrAll::This(scope) }, others)
    }
    /// The same of a profile, whose harnesses stand elsewhere. `None`: everywhere, or nowhere that they may hear of.
    pub fn places_told(&self, see: &See<'_>, only: Option<&For>) -> Option<OrAll<ThesePlaces>> {
        let (projects, folders, _) = self.places(see, only);
        let places = ThesePlaces { projects: projects.try_into().ok(), folders: folders.try_into().ok() };
        places.check().is_ok().then_some(OrAll::This(places))
    }
    /// The folders as a file would name them for this reader. `None`: as it names them itself.
    pub fn names_told(&self, see: &See<'_>, only: Option<&For>) -> Option<Vec<String>> {
        let told = self.folders_told(only);
        let is_as_written = told.len() == self.folders.len() && (told.is_empty() || !see.is_elsewhere());
        (!is_as_written).then(|| told.iter().map(|it| if see.is_elsewhere() { it.file(see).into_string() } else { it.written.clone() }).collect())
    }
    /// Whose it is, for a search. `only`: as in [`told`](Self::told).
    pub fn owners(&self, only: Option<&For>) -> Vec<Owner> {
        if self.folders.is_empty() {
            return vec![Owner::Everyone];
        }
        self.folders_told(only).into_iter().map(|it| it.stands.clone().map_or(Owner::Unknown, Owner::Folder)).collect()
    }
    fn folders_told(&self, only: Option<&For>) -> Vec<&Named> {
        let is_told = |it: &&Named| only.is_none_or(|who| who.place.as_ref().is_some_and(|place| it.has(place)));
        self.folders.iter().filter(is_told).collect()
    }
    fn places(&self, see: &See<'_>, only: Option<&For>) -> (Vec<ProjectId>, Vec<FileArg>, u32) {
        let told = self.folders_told(only);
        let (mut projects, mut folders) = (vec![], vec![]);
        for it in &told {
            match it.project(see.model) {
                Some(project) if projects.contains(&project) => {}
                Some(project) => projects.push(project),
                None => folders.push(it.file(see)),
            }
        }
        (projects, folders, (self.folders.len() - told.len()) as u32)
    }
}
impl Named {
    /// As this reader is told of it, wherever that is: in a command's answer or in the text of the file.
    fn file(&self, see: &See<'_>) -> FileArg {
        see.file_of(&self.at).unwrap_or_else(|| stands_for(&self.at))
    }
    /// Whether somebody who works at this place works in it.
    fn has(&self, place: &Place) -> bool {
        let Some(own) = &self.stands else { return false };
        // (everything is in the root, and whoever names that hasn't said so)
        own == place || own.folder().is_some() && own.way_to(place).is_some()
    }
    /// The project that it is. Of several that are the same one, the one in the main checkout.
    fn project(&self, model: &Model) -> Option<ProjectId> {
        let stands = self.stands.as_ref()?;
        let same = workspace::mains(model).filter(|(project, main)| *main == stands && workspace::is_listed(model, *project).is_ok());
        same.map(|(project, _)| project).min_by_key(|project| (workspace::folder_of(model, *project).ok() != Some(stands), *project))
    }
}
/// What somebody elsewhere is given for a folder that nobody shows there: its name, behind digits that say which one it is and not where. It
/// comes back in a command, and means the folder that the file names already ([`Scope::from_command`]). To all others it is none.
fn stands_for(at: &Place) -> FileArg {
    let which: String = Sha256::digest(at.path().as_os_str().as_encoded_bytes())[..16].iter().map(|byte| format!("{byte:02x}")).collect();
    let with_name = if at.name().is_empty() { None } else { FileArg::new(format!("@{which}/{}", at.name())).ok() };
    with_name.unwrap_or_else(|| FileArg::new(format!("@{which}")).expect("32 digits are a handle"))
}
pub fn everything<T>() -> OrAll<T> {
    OrAll::All(Everything { all: Yes })
}
/// What stands between commas.
pub fn names(line: &str) -> Vec<String> {
    line.split(',').map(|name| name.trim().into()).collect()
}

// ---- models

/// A model without its provider and how hard it thinks: `us.openai.gpt-5.4:high` is `gpt-5.4`. (v1: `scope_normalize_model`)
fn plain(model: &str) -> String {
    const HOW_HARD: [&str; 9] = ["off", "none", "minimal", "low", "medium", "high", "xhigh", "max", "0"];
    let small = model.trim().to_lowercase();
    if small == "<synthetic>" {
        return String::new();
    }
    let mut name = small.rsplit('/').next().unwrap_or_default();
    // (the dot of a version isn't one behind a provider)
    while let Some((provider, rest)) = name.split_once('.').filter(|(provider, rest)| !provider.is_empty() && !rest.is_empty())
        && provider.bytes().all(|c| c.is_ascii_lowercase() || matches!(c, b'-' | b'_'))
    {
        name = rest;
    }
    let bare = name.rsplit_once(':').filter(|(name, how)| !name.is_empty() && HOW_HARD.contains(how)).map(|(name, _)| name);
    bare.unwrap_or(name).trim().into()
}
/// Whether what a file names is this model: itself, one with `*` in it, or a family. `qwen` is `qwen3.5-35b`, and `gpt-5` isn't `gpt-55`.
/// (v1: `scope_model_matches`)
pub fn fits(named: &str, model: &str) -> bool {
    let (named, model) = (plain(named), plain(model));
    if named.is_empty() || model.is_empty() {
        return false;
    }
    if let Some((first, rest)) = named.split_once('*') {
        return with_stars(first, rest, &model);
    }
    let ends_a_word = |c: Option<char>| c.is_none_or(|c| matches!(c, '-' | '_' | '.' | ':'));
    let is_letter = named.ends_with(|c: char| c.is_ascii_lowercase());
    model.char_indices().map(|(at, _)| at).filter(|at| model[*at..].starts_with(&*named)).any(|at| {
        let after = model[at + named.len()..].chars().next();
        ends_a_word(model[..at].chars().next_back()) && (ends_a_word(after) || is_letter && after.is_some_and(|c| c.is_ascii_digit()))
    })
}
/// `first*rest`, where `rest` can have stars, too.
fn with_stars(first: &str, rest: &str, model: &str) -> bool {
    let Some(mut left) = model.strip_prefix(first) else { return false };
    let (between, last) = rest.rsplit_once('*').map_or((None, rest), |(between, last)| (Some(between), last));
    for part in between.into_iter().flat_map(|between| between.split('*')).chain(once("")) {
        let Some(at) = left.find(part) else { return false };
        left = &left[at + part.len()..];
    }
    left.ends_with(last)
}
