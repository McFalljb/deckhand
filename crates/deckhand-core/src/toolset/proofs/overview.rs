//! Proofs for `toolset::AtlasOverview`: caller authority matrix, paths (local vs browser), counts,
//! plugin pause/circuit-breaker flag, memory stats, and zero secret leakage.

use deckhand_protocol::{
    agent::Confinement,
    caller::{AgentRole, Caller},
    command::{
        automation::PluginPauseAll,
        desk::{AtlasOverview, AtlasOverviewReply, FolderKind, FolderSet, PolicySet},
    },
    error::ErrorCode,
    id::{AgentId, MachineId},
    message::{CoreMessage, Finally, Finished, ResultMessage, Said},
    plugin::PluginCapability,
    policy::{Control, Level, PolicyChange, PolicyControl, PolicyPreset},
    text::HostPath,
    which,
};
use serde_json::Value;

use crate::{
    engine::{
        testing::{Desk, Heard, Someone, a_machine, always, for_script},
        tokens::{Gets, Token},
    },
    policy::{self, Origin, StartedBy},
};
use Heard::{Done, Pending, Refused};

const DATA: &str = "/home/ada/.local/share/deckhand";

fn finished_reply<C: deckhand_protocol::command::CommandArgs>(desk: &mut Desk, who: &mut Someone) -> C::Reply {
    for msg in desk.hears(who) {
        if let CoreMessage::Finished(Finished { answer, .. }) | CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) = msg {
            return answer.read::<C>().unwrap();
        }
    }
    panic!("expected reply for {}", C::NAME);
}

fn overview_as(desk: &mut Desk, who: &mut Someone) -> Result<AtlasOverviewReply, ErrorCode> {
    desk.asks(who, AtlasOverview {});
    match desk.answer(who) {
        Pending => {
            desk.works("InspectOverview {");
            Ok(finished_reply::<AtlasOverview>(desk, who))
        }
        Refused(code) => Err(code),
        other => panic!("unexpected overview response: {other:?}"),
    }
}

fn agent_caller(desk: &mut Desk, id: AgentId, role: AgentRole, level: Level, control: Option<Control>) -> Someone {
    let mut window = desk.window();
    desk.asks(&mut window, PolicySet { change: PolicyChange::Preset(PolicyPreset { preset: level, role: Some(role) }), place: which::Place::Default(which::Yes {}) });
    assert_eq!(desk.answer(&mut window), Done);
    if let Some(ctrl) = control {
        desk.asks(&mut window, PolicySet { change: PolicyChange::Control(PolicyControl { role, control: ctrl }), place: which::Place::Default(which::Yes {}) });
        assert_eq!(desk.answer(&mut window), Done);
    }
    if id.machine.is_none() {
        desk.does(|cx| {
            policy::begins(cx, id, Origin::new(StartedBy::User { role, asked: None }, None, Confinement::None, true)).unwrap();
        });
    }
    desk.program(Token { caller: Caller::Agent { agent: id, role }, gets: Gets::Nothing, tab: None, session: None, good: always() })
}

#[test]
fn atlas_overview_authority_matrix_and_path_exposure() {
    let mut desk = Desk::new();
    {
        let world = desk.there.0.borrow();
        world.files.folder(format!("{DATA}/plugins"));
        world.files.folder("/home/ada/notes");
    }

    let mut window = desk.window();
    // Set main folder to /home/ada/notes.
    desk.asks(&mut window, FolderSet { folder: FolderKind::Main, path: Some(HostPath::new("/home/ada/notes").unwrap()), create: Some(false), also: None, finish: None });
    assert_eq!(desk.answer(&mut window), Pending);
    desk.works("Prepare {");
    let _ = finished_reply::<FolderSet>(&mut desk, &mut window);

    // 1. Local window (UserHere): allowed, gets both existing host paths.
    let local = overview_as(&mut desk, &mut window).expect("UserHere must be allowed");
    assert_eq!(local.plugins_folder.as_ref().map(HostPath::as_str), Some("/home/ada/.local/share/deckhand/plugins"));
    assert_eq!(local.main_folder.as_ref().map(HostPath::as_str), Some("/home/ada/notes"));

    // 2. Paired browser (UserInBrowser): allowed, gets counts, NO host paths!
    let mut browser = desk.browser();
    let remote_ui = overview_as(&mut desk, &mut browser).expect("UserInBrowser must be allowed");
    assert_eq!(remote_ui.plugins_folder, None, "browser must never receive host plugins_folder");
    assert_eq!(remote_ui.main_folder, None, "browser must never receive host main_folder");

    // 3. Local Atlas with Control::Deckhand (Free): allowed, gets counts and local paths.
    let mut atlas_free = agent_caller(&mut desk, AgentId::here(10), AgentRole::Atlas, Level::Free, Some(Control::Deckhand));
    let atlas_reply = overview_as(&mut desk, &mut atlas_free).expect("local Atlas with Control::Deckhand must be allowed");
    assert_eq!(atlas_reply.plugins_folder.as_ref().map(HostPath::as_str), Some("/home/ada/.local/share/deckhand/plugins"));
    assert_eq!(atlas_reply.main_folder.as_ref().map(HostPath::as_str), Some("/home/ada/notes"));

    // 4. Local Atlas WITHOUT Control::Deckhand (Strict / Control::OwnWork): refused!
    let mut atlas_strict = agent_caller(&mut desk, AgentId::here(11), AgentRole::Atlas, Level::Strict, Some(Control::OwnWork));
    assert!(overview_as(&mut desk, &mut atlas_strict).is_err(), "Atlas without Deckhand control must be refused");

    // 5. TabAgent (on Free preset — Control::OwnWork): refused!
    let mut tab_agent = agent_caller(&mut desk, AgentId::here(12), AgentRole::TabAgent, Level::Free, None);
    assert!(overview_as(&mut desk, &mut tab_agent).is_err(), "TabAgent must not read atlas.overview");

    // 6. Job agent (on Free preset — Control::Workspace, not Deckhand): refused!
    let mut job_agent = agent_caller(&mut desk, AgentId::here(13), AgentRole::Job, Level::Free, None);
    assert!(overview_as(&mut desk, &mut job_agent).is_err(), "Job agent must not read atlas.overview");

    // 7. Remote Atlas (on another machine): refused!
    let remote_id = AgentId::on(MachineId([7; 8]), 14);
    let mut remote_atlas = agent_caller(&mut desk, remote_id, AgentRole::Atlas, Level::Free, Some(Control::Deckhand));
    assert!(overview_as(&mut desk, &mut remote_atlas).is_err(), "remote Atlas must be refused");

    // 8. Script: refused!
    let mut script = desk.program(for_script());
    assert!(overview_as(&mut desk, &mut script).is_err(), "Script must be refused");

    // 9. Plugin (even with ReadState): refused!
    let mut plugin = desk.plugin("demo", &[PluginCapability::ReadState, PluginCapability::Display]);
    assert!(overview_as(&mut desk, &mut plugin).is_err(), "Plugin must be refused");

    // 10. Paired machine (UserElsewhere): refused!
    let mut machine = desk.pairs(a_machine()).unwrap();
    assert!(overview_as(&mut desk, &mut machine).is_err(), "UserElsewhere must be refused");
}

#[test]
fn atlas_overview_counts_missing_paths_memory_bytes_and_no_secrets() {
    let mut desk = Desk::new();
    let mut window = desk.window();

    // Missing plugins/main folders are omitted (None), never fabricated!
    let empty = overview_as(&mut desk, &mut window).expect("overview succeeds");
    assert_eq!(empty.plugins_folder, None);
    assert_eq!(empty.main_folder, None);
    assert_eq!(empty.proposals.get(), 0);
    assert_eq!(empty.drafts.get(), 0);
    assert_eq!(empty.plugins_waiting.get(), 0);
    assert_eq!(empty.jobs_unread.get(), 0);
    assert!(!empty.memory_indexing);
    assert_eq!(empty.memory_texts.get(), 0);
    assert_eq!(empty.memory_bytes.get(), 0);
    assert!(!empty.asks_again);

    // A manual pause is not an undo brake. Count real skill drafts, not active skills.
    let skills = crate::model::place::Place::new("/work/skills").unwrap();
    for (name, status) in [("idea", "status: draft\n"), ("ready", "")] {
        desk.there.0.borrow().files.put(format!("/work/skills/{name}/SKILL.md"), format!("---\nname: {name}\ndescription: How to {name}\n{status}---\n\n# {name}\n"));
    }
    desk.does(|cx| crate::library::reads_from(cx, crate::library::Folders { skills: Some(skills), instructions: None, own: vec![] }));
    desk.asks(&mut window, deckhand_protocol::command::library::SkillList { status: None, project: None, native: None, edit: None });
    desk.later(std::time::Duration::ZERO);
    while desk.is_at_work("Reads { root") {
        desk.works("Reads { root");
    }
    finished_reply::<deckhand_protocol::command::library::SkillList>(&mut desk, &mut window);
    {
        let world = desk.there.0.borrow();
        world.files.put(format!("{DATA}/v2/memory-index.db"), "x".repeat(4096));
        world.files.folder(format!("{DATA}/plugins"));
    }
    desk.asks(&mut window, PluginPauseAll { paused: true });
    assert_eq!(desk.answer(&mut window), Done);

    let updated = overview_as(&mut desk, &mut window).expect("overview succeeds");
    assert_eq!(updated.memory_bytes.get(), 4096);
    assert_eq!(updated.drafts.get(), 1);
    assert!(!updated.asks_again, "manual pause is not an undo brake");
    assert_eq!(updated.plugins_folder.as_ref().map(HostPath::as_str), Some("/home/ada/.local/share/deckhand/plugins"));

    // Serialized reply must contain ONLY the clean v2 fields and zero secret/retired fields.
    let json: Value = serde_json::to_value(&updated).unwrap();
    let obj = json.as_object().unwrap();
    assert!(!obj.contains_key("total_pending"));
    assert!(!obj.contains_key("user_md"));
    assert!(!obj.contains_key("memory_md"));
    assert!(!obj.contains_key("forgotten_md"));
    assert!(!obj.contains_key("token"));
}
