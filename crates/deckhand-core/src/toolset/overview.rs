//! `atlas.overview`: live counts, memory index stats, plugin circuit-breaker state, and clean local paths.

use std::time::Duration;

use deckhand_protocol::{
    caller::Caller,
    command::{
        desk::{AtlasOverview, AtlasOverviewReply, FolderKind},
        library::SkillStatus,
    },
    error::Refusal,
    number::Count,
};

use super::Toolset;
use crate::{
    atlas,
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Found, Kind, Last},
        },
        on,
    },
    harness, jobs, library, memory,
    model::place::Place,
    plugins,
    views::See,
};

#[derive(Debug, Clone, PartialEq)]
struct InspectOverview {
    data: Place,
    plugins_dir: Option<Place>,
    main_dir: Option<Place>,
}

#[derive(Debug, Clone, PartialEq)]
struct InspectedOverview {
    memory_texts: u64,
    memory_bytes: u64,
    plugins_exists: bool,
    main_exists: bool,
}

fn dir_exists(outside: &mut dyn Outside, place: Option<&Place>) -> bool {
    let Some(place) = place else {
        return false;
    };
    matches!(outside.files().at(place, Last::Followed), Ok(Found { is: Some(thing), .. }) if thing.kind == Kind::Folder)
}

impl Work for InspectOverview {
    type Made = InspectedOverview;
    const POOL: Pool = Pool::Index;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<InspectedOverview, Refusal> {
        let plugins_exists = dir_exists(outside, self.plugins_dir.as_ref());
        let main_exists = dir_exists(outside, self.main_dir.as_ref());

        let (memory_texts, mut memory_bytes) = outside.index().ok().and_then(|idx| idx.stats().ok()).unwrap_or((0, 0));

        if memory_bytes == 0
            && let Some(db_path) = self.data.inside("v2/memory-index.db")
            && let Ok(Found { is: Some(thing), .. }) = outside.files().at(&db_path, Last::Followed)
            && thing.kind == Kind::File
        {
            memory_bytes = thing.size;
        }

        Ok(InspectedOverview { memory_texts, memory_bytes, plugins_exists, main_exists })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct FinishOverview {
    plugins_dir: Option<Place>,
    main_dir: Option<Place>,
}

impl Step for FinishOverview {
    type Came = InspectedOverview;
    type Reply = AtlasOverviewReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<InspectedOverview, Refusal>) -> Outcome<AtlasOverviewReply> {
        let inspected = came?;
        let see = cx.see();
        // Authorized callers (`UserHere`, `UserInBrowser`, local `Atlas` with Deckhand control)
        // receive the same aggregate counts; host paths are emitted ONLY for local callers (`see.host`).
        let as_owner = See { model: cx.model, who: &Caller::UserHere {}, client: None };

        let proposals = atlas::atlas(&as_owner).map(|view| view.proposals.len() as u64).unwrap_or(0);

        let drafts = library::library(&as_owner).map(|view| view.skills.iter().filter(|skill| skill.status == SkillStatus::Draft).count() as u64).unwrap_or(0);

        let (plugins_waiting, asks_again) = plugins::overview(cx.model);

        let jobs_unread = jobs::jobs(&as_owner).map(|view| view.unread).unwrap_or_default();

        let memory_indexing = memory::is_indexing(cx.model);

        let plugins_folder = self.plugins_dir.filter(|_| inspected.plugins_exists).and_then(|p| see.host(&p));
        let main_folder = self.main_dir.filter(|_| inspected.main_exists).and_then(|p| see.host(&p));

        Ok(AtlasOverviewReply {
            proposals: Count::new(proposals).unwrap_or(Count::MAX),
            drafts: Count::new(drafts).unwrap_or(Count::MAX),
            plugins_waiting: Count::new(plugins_waiting as u64).unwrap_or(Count::MAX),
            jobs_unread,
            memory_indexing,
            memory_texts: Count::new(inspected.memory_texts).unwrap_or(Count::MAX),
            memory_bytes: Count::new(inspected.memory_bytes).unwrap_or(Count::MAX),
            asks_again,
            plugins_folder,
            main_folder,
        }
        .into())
    }
}

impl Handle<Toolset> for AtlasOverview {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AtlasOverviewReply> {
        let data = cx.model.engine.data().clone();
        let plugins_dir = data.inside("plugins");
        let main_dir = harness::folder(cx.model, FolderKind::Main);
        cx.wait(on::work(InspectOverview { data, plugins_dir: plugins_dir.clone(), main_dir: main_dir.clone() }), FinishOverview { plugins_dir, main_dir })
    }
}
