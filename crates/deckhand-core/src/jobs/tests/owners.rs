//! Whose a job is, by its note and then by its folder, and that nothing else hangs on it.

use deckhand_protocol::{
    command::automation::{JobCreate, JobOfProject, JobOwner, OwnedByAtlas, OwnedByChats, OwnedByNobody},
    error::ErrorCode,
    id::{JobId, ProjectId},
    text::FileArg,
};
use proptest::prelude::*;

use super::{super::*, *};
use crate::model::place::Place;

fn project(id: u64) -> JobOwner {
    JobOwner::Project(JobOfProject { project: ProjectId::here(id) })
}
const ATLAS: JobOwner = JobOwner::Atlas(OwnedByAtlas {});
const CHATS: JobOwner = JobOwner::Chats(OwnedByChats {});
const NOBODY: JobOwner = JobOwner::Nobody(OwnedByNobody {});

pub(super) fn places() -> Places {
    let place = |path: &str| Place::new(path).unwrap();
    let project = |id, folder: &str, name: &str, hidden| Project { id: ProjectId::here(id), folder: place(folder), name: name.into(), hidden };
    Places {
        home: place("/home/ada"),
        atlas: Some(place("/home/ada/main/atlas")),
        chats: Some(place("/home/ada/main/chats")),
        projects: vec![
            project(1, "/home/ada/work", "work", false),
            project(2, "/home/ada/work/api", "The API", false),
            project(3, "/srv/api", "api", false),
            project(4, "/home/ada/work/old", "old", true),
            project(5, "/home/ada", "home", false),
            project(6, "/home/ada/main/atlas", "its notes", false),
        ],
    }
}

#[test]
fn its_note_says_and_else_its_folder() {
    let places = places();
    for (said, folder, owner, unknown) in [
        ("", "~/work", Some(project(1)), None),
        ("", "~/work/api/src", Some(project(2)), None),
        ("", "~/work/apis", Some(project(1)), None),
        ("", "~/work/old/x", Some(project(1)), None),
        ("", "~/workshop", None, None),
        ("", "~", Some(project(5)), None),
        ("", "~/else", None, None),
        ("", "/", None, None),
        ("", "~/main/atlas/x", Some(ATLAS), None),
        ("", "~/main/chats", Some(CHATS), None),
        ("", "work", None, None),
        (" Atlas ", "~/work", Some(ATLAS), None),
        ("CHATS", "~/work", Some(CHATS), None),
        ("none", "~/work", Some(NOBODY), None),
        // By a folder, hidden ones too, or by a name.
        ("~/work/old/", "/", Some(project(4)), None),
        ("/home/ada/work/old", "/", Some(project(4)), None),
        ("the api", "/", Some(project(2)), None),
        ("OLD", "/", Some(project(4)), None),
        ("api", "~/work", Some(project(1)), Some(Unknown::Several)),
        ("nobody's", "~/work", Some(project(1)), Some(Unknown::NotListed)),
        ("~/work/none", "~/else", None, Some(Unknown::NotListed)),
    ] {
        assert_eq!(places.whose(said, folder), Whose { owner, unknown }, "{said:?} in {folder}");
    }
}

#[test]
fn another_owner_is_one_line_and_no_more_power() {
    let places = places();
    let before = note("folder: ~/work # here\naccess: full\nfor_project: \"~/x\" # whose", "## Prompt: a\nx\n## Recent runs\n- one\n## Prompt: b\ny\n");
    let to = |owner: Option<&JobOwner>| places.set_owner(&before, owner).unwrap().unwrap();
    for (owner, says) in [(project(2), "\"~/work/api\""), (project(3), "/srv/api"), (project(5), "\"~\""), (ATLAS, "atlas"), (CHATS, "chats"), (NOBODY, "none")] {
        let changed = to(Some(&owner));
        assert_eq!(changed, before.replace("\"~/x\"", says));
        let read = Note::read(&changed, "");
        assert_eq!(places.whose(&read.for_project, &read.folder).owner, Some(owner));
        assert_eq!(judge(Some(&before), &changed).grew, [], "it runs where it ran, with what it had");
    }
    assert_eq!(to(None), before.replace("for_project: \"~/x\" # whose\n", ""));
    assert!(places.set_owner(&before, Some(&project(9))).is_none());
    assert!(places.set_owner("no keys", Some(&ATLAS)).unwrap().is_err());
}

#[test]
fn a_new_job_of_theirs_runs_in_their_folder() {
    let mut places = places();
    let create = |places: &Places, owner: JobOwner, folder: Option<&str>| {
        let wish = JobCreate { name: None, schedule: None, prompt: None, folder: folder.map(|it| FileArg::new(it).unwrap()), owner: Some(owner) };
        create(&wish, places, &JobId::named("b2").unwrap(), jiff::civil::date(2026, 12, 27), &Secrets::default()).map(|made| Note::read(&made, "")).map_err(|refusal| refusal.code())
    };
    for (owner, says, folder) in
        [(project(2), "~/work/api", "~/work/api"), (project(3), "/srv/api", "/srv/api"), (ATLAS, "atlas", "~/main/atlas"), (CHATS, "chats", "~/main/chats"), (NOBODY, "none", "~")]
    {
        let made = create(&places, owner.clone(), None).unwrap();
        assert_eq!((&*made.for_project, &*made.folder), (says, folder));
        assert_eq!(places.whose(&made.for_project, &made.folder).owner, Some(owner.clone()));
        assert_eq!(create(&places, owner, Some("/x")).unwrap().folder, "/x", "somebody said where");
    }
    places.atlas = None;
    assert_eq!([create(&places, project(9), None), create(&places, ATLAS, None)].map(Result::unwrap_err), [ErrorCode::NotFound; 2]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(by_day(32)))]
    /// Whose it is by its folder is somebody whose folder it is in, and nobody's is deeper.
    #[test]
    fn a_folder_belongs_to_the_deepest(way in proptest::collection::vec(proptest::sample::select(vec!["home", "ada", "work", "api", "srv", "old", "main", "atlas"]), 0..5)) {
        let places = places();
        let folder = Place::new(&format!("/{}", way.join("/"))).unwrap();
        let depth = |place: &Place| String::from(place.clone()).len();
        let shown = places.projects.iter().filter(|it| !it.hidden && (it.folder == folder || it.folder != places.home)).map(|it| &it.folder).chain(&places.atlas).chain(&places.chats);
        let deepest = shown.filter(|it| it.way_to(&folder).is_some()).map(depth).max();
        let owner = places.whose("", &String::from(folder)).owner;
        let owners = owner.map(|owner| depth(&places.place(&places.folder_of(&owner).unwrap()).unwrap()));
        prop_assert_eq!(owners, deepest);
    }
}
