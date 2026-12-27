//! A project's apps are a list, not a grant to start them. The caller's own rights are checked again when the read ends.

use super::{TabHost, apps};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Kind, Last},
        },
        on,
    },
    model::place::Place,
    sessions::Sessions,
    workspace,
};
use deckhand_protocol::{
    authority::Target,
    command::{
        desk::TabReply,
        pages::{AppChoice, AppList, AppListReply, AppOpen, AppRow},
    },
    error::{ErrorCode, Refusal},
    id::SessionId,
    json::{self, Json},
    limits::CLIENT_JSON,
    text::Line,
};
use serde::Deserialize;
use std::{collections::BTreeSet, time::Duration};

const MAX: usize = 256 << 10;
#[derive(Deserialize)]
struct List {
    apps: Vec<Json>,
}
#[derive(Deserialize)]
struct Entry {
    name: String,
    argv: Vec<String>,
    #[serde(default)]
    cwd: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Lists {
    session: SessionId,
    folders: Vec<Place>,
}
impl Lists {
    fn of(cx: &Cx<'_>, session: SessionId) -> Result<Self, Refusal> {
        let base = cx.model[Sessions].session(session)?.works_in().map(|it| it.folder.clone());
        let mut folders: Vec<_> = std::iter::successors(base, Place::folder).collect();
        let outer = folders.iter().rposition(|folder| workspace::project_at(cx.model, folder).is_some()).unwrap_or(0);
        folders.truncate(outer + 1);
        Ok(Self { session, folders })
    }
    fn current(&self, cx: &Cx<'_>) -> Result<(), Refusal> {
        if *self == Self::of(cx, self.session)? { Ok(()) } else { Err(Refusal::new(ErrorCode::Gone, "The session's folder or its project changed.")) }
    }
}
fn valid(argv: &[String]) -> bool {
    argv.first().is_some_and(|p| !p.trim().is_empty()) && !argv.iter().any(|arg| arg.contains('\0'))
}
fn read(files: &mut dyn Files, folder: &Place) -> Result<Vec<Entry>, Refusal> {
    let bad = || Refusal::new(ErrorCode::BadArguments, "The project's .deckhand/apps.json must be a regular file of at most 256 KiB containing an apps list.");
    let dir = folder.inside(".deckhand").ok_or_else(bad)?;
    let at = files.at(&dir, Last::Itself)?;
    let Some(found) = at.is else { return Ok(vec![]) };
    if found.kind != Kind::Folder || at.real != dir {
        return Err(bad());
    }
    let path = dir.inside("apps.json").ok_or_else(bad)?;
    let Some(file) = files.at(&path, Last::Itself)?.is else { return Ok(vec![]) };
    if file.kind != Kind::File || file.size > MAX as u64 {
        return Err(bad());
    }
    let bytes = files.read_to_remember(&path, Some(&dir), MAX)?.bytes;
    let list: List = json::read(&bytes, CLIENT_JSON).map_err(|_| bad())?;
    Ok(list.apps.into_iter().filter_map(|entry| entry.read::<Entry>().ok()).filter(|it| !it.name.trim().is_empty() && it.name.chars().count() <= 80 && valid(&it.argv)).collect())
}
struct Declared {
    name: Line,
    folder: Place,
    argv: Vec<String>,
    cwd: String,
}
impl Work for Lists {
    type Made = Vec<Declared>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let mut apps = Vec::new();
        let mut names = BTreeSet::new();
        for folder in self.folders {
            // A malformed or unsafe declaration contributes no names, not a veto on other projects.
            let entries = match read(outside.files(), &folder) {
                Err(why) if why.code() == ErrorCode::BadArguments => continue,
                other => other?,
            };
            for it in entries {
                let name = Line::cleaned(&it.name);
                if !name.as_str().trim().is_empty() && names.insert(name.as_str().to_owned()) {
                    apps.push(Declared { name, folder: folder.clone(), argv: it.argv, cwd: it.cwd });
                }
            }
        }
        Ok(apps)
    }
}
impl Handle<TabHost> for AppList {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        apps::about(cx, apps::session(cx, self.session)?, None)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Self::Reply> {
        let lists = Lists::of(cx, apps::session(cx, self.session)?)?;
        cx.wait(on::work(lists.clone()), lists)
    }
}
impl Step for Lists {
    type Came = Vec<Declared>;
    type Reply = AppListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        let list = came?;
        self.current(cx)?;
        let apps = list.into_iter().map(|it| AppRow { name: it.name, argv: cx.see().all(it.argv), folder: cx.see().file(&it.folder) }).collect();
        Ok(AppListReply { session: self.session, apps }.into())
    }
}

/// The command's folder is relative to the list that named it, not to the innermost project.
#[derive(Debug, Clone, PartialEq)]
struct Resolve {
    lists: Lists,
    app: AppChoice,
}
impl Work for Resolve {
    type Made = apps::Launch;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let (base, cwd, argv, name) = match self.app {
            AppChoice::Listed(it) => {
                let mut all = self.lists.work(outside)?;
                let Some(index) = all.iter().position(|app| app.name.as_str() == it.name.as_str()) else {
                    let names = all.iter().map(|app| app.name.as_str()).collect::<Vec<_>>().join(", ");
                    return Err(Refusal::new(ErrorCode::NotFound, format!("No such app in .deckhand/apps.json. Declared: {}.", if names.is_empty() { "none" } else { &names })));
                };
                let app = all.swap_remove(index);
                (app.folder, app.cwd, app.argv, Some(app.name))
            }
            AppChoice::OneOff(it) => {
                if !valid(&it.argv) {
                    return Err(Refusal::new(ErrorCode::BadArguments, "Name a program, without zero bytes in its arguments."));
                }
                // A session without a working folder (such as Atlas) still opens a one-off with the window's default.
                let Some(base) = self.lists.folders.first() else {
                    if it.folder.is_some() {
                        return Err(Refusal::new(ErrorCode::OutsideProject, "This session has no working folder."));
                    }
                    return Ok(apps::Launch { name: None, argv: it.argv, folder: None });
                };
                (base.clone(), it.folder.map_or_else(String::new, |f| f.into_string()), it.argv, None)
            }
        };
        let outside_project = || Refusal::new(ErrorCode::OutsideProject, "The app must run inside the folder that declares it, or its session's folder for a one-off.");
        let path = if cwd.starts_with('/') { Place::new(&cwd).ok() } else { base.inside(&cwd) }.ok_or_else(outside_project)?;
        base.way_to(&path).ok_or_else(outside_project)?;
        let found = outside.files().at(&path, Last::Followed)?;
        if !found.is.is_some_and(|it| it.kind == Kind::Folder) || base.way_to(&found.real).is_none() {
            return Err(outside_project());
        }
        Ok(apps::Launch { name, argv, folder: Some(found.real) })
    }
}
impl Handle<TabHost> for AppOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        apps::about(cx, apps::session(cx, self.session)?, Some(matches!(self.app, AppChoice::Listed(_))))
    }
    fn run(mut self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        let session = apps::session(cx, self.session)?;
        apps::window(cx)?;
        let lists = Lists::of(cx, session)?;
        if let AppChoice::OneOff(it) = &mut self.app
            && let Some(arg) = &it.folder
        {
            it.folder = Some(cx.place(arg, lists.folders.first())?.told().into());
        }
        cx.wait(on::work(Resolve { lists: lists.clone(), app: self.app }), Resolved { lists, title: self.title })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Resolved {
    lists: Lists,
    title: Option<Line>,
}
impl Step for Resolved {
    type Came = apps::Launch;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<TabReply> {
        let launch = came?;
        self.lists.current(cx)?;
        apps::open(cx, self.lists.session, launch, self.title)
    }
}
