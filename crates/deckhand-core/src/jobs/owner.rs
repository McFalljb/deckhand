//! Whose a job is: a project's, Atlas's, that of the chats, or nobody's. It is for showing the job, and for the folder of a new
//! one. Where a job runs, and what it may, its note says elsewhere.

use deckhand_files::parsers::frontmatter::Value;
use deckhand_protocol::{
    command::automation::{JobOfProject, JobOwner, OwnedByAtlas, OwnedByChats, OwnedByNobody},
    id::ProjectId,
};

use super::edit;
use crate::model::place::Place;

/// A project in the list. `name`: as it is shown there.
#[derive(Debug, Clone)]
pub struct Project {
    pub id: ProjectId,
    pub folder: Place,
    pub name: String,
    pub hidden: bool,
}
#[derive(Debug)]
pub struct Places {
    pub home: Place,
    pub atlas: Option<Place>,
    pub chats: Option<Place>,
    pub projects: Vec<Project>,
}
#[derive(Debug, PartialEq)]
pub struct Whose {
    /// `None`: neither its note nor its folder says.
    pub owner: Option<JobOwner>,
    /// Its note names a project, and why that is none. So its folder decided.
    pub unknown: Option<Unknown>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unknown {
    NotListed,
    /// More than one has this name. A folder says which.
    Several,
}

/// Where `~`, `~/…` or a whole path is.
pub(super) fn place(home: &Place, written: &str) -> Option<Place> {
    match written.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => Place::new(&(String::from(home.clone()) + rest)).ok(),
        _ => Place::new(written).ok(),
    }
}
impl Places {
    pub fn place(&self, written: &str) -> Option<Place> {
        place(&self.home, written)
    }
    /// The same place as a note says it.
    fn written(&self, place: &Place) -> String {
        match self.home.way_to(place) {
            Some("") => "~".into(),
            Some(way) => format!("~/{way}"),
            None => place.clone().into(),
        }
    }

    /// By what its note says, `for_project` and `folder`.
    pub fn whose(&self, for_project: &str, folder: &str) -> Whose {
        let said = for_project.trim();
        let by_note = match &*said.to_lowercase() {
            "" => None,
            "atlas" => Some(Ok(JobOwner::Atlas(OwnedByAtlas {}))),
            "chats" => Some(Ok(JobOwner::Chats(OwnedByChats {}))),
            "none" => Some(Ok(JobOwner::Nobody(OwnedByNobody {}))),
            _ => Some(self.named(said).map(|project| owned_by(project.id))),
        };
        match by_note {
            Some(Ok(owner)) => Whose { owner: Some(owner), unknown: None },
            other => Whose { owner: self.place(folder).and_then(|folder| self.by_folder(&folder)), unknown: other.and_then(Result::err) },
        }
    }
    fn named(&self, said: &str) -> Result<&Project, Unknown> {
        let is_path = said.starts_with('/') || said == "~" || said.starts_with("~/");
        let place = self.place(said).filter(|_| is_path);
        let small = said.to_lowercase();
        let is_it = |project: &&Project| if is_path { Some(&project.folder) == place.as_ref() } else { [&*project.name, project.folder.name()].iter().any(|name| name.to_lowercase() == small) };
        let mut found = self.projects.iter().filter(is_it);
        match (found.next(), found.next()) {
            (Some(project), None) => Ok(project),
            (None, _) => Err(Unknown::NotListed),
            _ => Err(Unknown::Several),
        }
    }
    /// Whose a job is by where it runs alone.
    pub(super) fn of_folder(&self, folder: &str) -> Option<JobOwner> {
        self.place(folder).and_then(|folder| self.by_folder(&folder))
    }
    /// The deepest that it is in. Of the home folder and the root only a job that runs right there is.
    fn by_folder(&self, folder: &Place) -> Option<JobOwner> {
        let holds_all = |place: &Place| *place == self.home || place.folder().is_none();
        let projects = self.projects.iter().filter(|project| !project.hidden && (project.folder == *folder || !holds_all(&project.folder)));
        let chats = self.chats.iter().map(|place| (place, JobOwner::Chats(OwnedByChats {})));
        let atlas = self.atlas.iter().map(|place| (place, JobOwner::Atlas(OwnedByAtlas {})));
        let all = chats.chain(atlas).chain(projects.map(|project| (&project.folder, owned_by(project.id))));
        // (the first of those that are as deep)
        all.filter_map(|(place, owner)| Some((place.way_to(folder)?.len(), owner))).min_by_key(|(way, _)| *way).map(|(_, owner)| owner)
    }

    /// The note with another owner, or with none, so that its folder decides. It runs where it ran. `None`: no such project.
    pub fn set_owner(&self, note: &str, owner: Option<&JobOwner>) -> Option<Result<String, String>> {
        let value = match owner {
            Some(owner) => Some(Value::Text(self.for_project(owner)?)),
            None => None,
        };
        Some(edit::set(note, "for_project", value.as_ref()))
    }
    /// A project by its folder: that stays the same when it gets another name, and no other project has it.
    pub(super) fn for_project(&self, owner: &JobOwner) -> Option<String> {
        match owner {
            JobOwner::Project(_) => self.folder_of(owner),
            JobOwner::Atlas(_) => Some("atlas".into()),
            JobOwner::Chats(_) => Some("chats".into()),
            JobOwner::Nobody(_) => Some("none".into()),
        }
    }
    /// Where a new job of theirs runs.
    pub(super) fn folder_of(&self, owner: &JobOwner) -> Option<String> {
        let place = match owner {
            JobOwner::Project(JobOfProject { project }) => self.projects.iter().find(|it| it.id == *project).map(|it| &it.folder),
            JobOwner::Atlas(_) => self.atlas.as_ref(),
            JobOwner::Chats(_) => self.chats.as_ref(),
            JobOwner::Nobody(_) => Some(&self.home),
        };
        place.map(|place| self.written(place))
    }
}
fn owned_by(project: ProjectId) -> JobOwner {
    JobOwner::Project(JobOfProject { project })
}
