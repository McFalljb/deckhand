//! Proofs for W4-C C7 per-session library delivery (`library::give`).
//!
//! Covers:
//! 1. Independent small property model (`proptest`) verifying scope/account/harness/model/trust/draft isolation.
//! 2. Single `Given` agreement between `library.tools` explanations and session delivery.
//! 3. Every cell of `HARNESS_DIFFERENCES` across all five pure exporters (`pi`, `claude`, `codex`, `antigravity`, `copilot`).
//! 4. Companion asset trust, clean `SKILL.md` frontmatter stripping, ledger holds, TOCTOU, read-back verification,
//!    and zero writes to user-owned harness folders.
//! 5. Distinct-scope staging isolation, live mount pinning, and retention across restores.
//! 6. No `ToolState::Loaded` without a matching agent report, mixed-tab semantics, `RestartRequired`, and exit cleanup.
//! 7. Real-filesystem staging proof (`give_real_disk_*`) for permissions, symlinks, read-back verification, and GC.

use std::collections::BTreeSet;

use deckhand_protocol::{
    activity::{ActivityState, Exited, Outcome, Stopped},
    command::{
        desk::ConfirmAccept,
        library::{
            AgentProfilePurge, Inherited, InstructionTarget, LibraryInstructionsSet, LibraryPromptCreate, LibraryToolActivate, LibraryToolPolicy, LibraryTools, PlacedChoice, ProfileInProject,
            ProfileScope, ToolState,
        },
    },
    error::ErrorCode,
    id::{AgentId, ProjectId, SkillId},
    text::{Sha256, Text, Wall},
    version::Release,
    view::{Asked, ViewName},
    which::{ForOneHarness, Place as Where, ToolPlace, Yes},
};
use proptest::prelude::*;

use super::*;
use crate::{
    engine::{
        io::{Outside, PortBusy, ProcessId, ServiceControl, ServiceProcess, ServiceReceipt, Work, files::Files},
        testing::disk::{Steps, real as real_disk},
    },
    ledger::testing::{one, rests, undoes},
    library::give::{self, verify_staged_tree},
    library::skill::trust::scan_assets,
};

struct TestOutside<'a>(&'a mut dyn Files);
impl Outside for TestOutside<'_> {
    fn files(&mut self) -> &mut dyn Files {
        self.0
    }
    fn puts_own(&mut self, _: &Place, _: &[u8]) -> Result<(), Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "unused in library give proofs"))
    }
    fn accounts(&mut self, _: &Place, _: &mut dyn FnMut(&mut serde_json::Map<String, serde_json::Value>) -> bool) -> Result<(), Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "unused in library give proofs"))
    }
    fn index(&mut self) -> Result<&mut deckhand_files::sqlite::memory::Index, Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "unused in library give proofs"))
    }
    fn look(&mut self, _: &deckhand_launch::Look) -> Result<deckhand_launch::Looked, Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "unused in library give proofs"))
    }
    fn run(&mut self, _: &deckhand_launch::Run) -> Result<deckhand_files::program::Ran, Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "unused in library give proofs"))
    }
    fn capture(&mut self, _: &deckhand_launch::Run, _: &[u8], _: usize) -> Result<deckhand_files::program::Captured, Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "unused in library give proofs"))
    }
    fn plugin_host(&mut self) -> Result<deckhand_engine::engine::io::PluginHost, Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "unused in library give proofs"))
    }
    fn git(&mut self, _: &deckhand_engine::engine::io::UsersGit, _: std::time::Duration) -> Box<dyn deckhand_engine::engine::io::git::Git> {
        unimplemented!("unused in library give proofs")
    }
    fn end(&mut self, _: deckhand_engine::engine::io::ProcessId) -> Result<(), Refusal> {
        Err(Refusal::new(ErrorCode::Unsupported, "unused in library give proofs"))
    }
    fn processes(&mut self) -> Result<Vec<deckhand_engine::engine::io::Lives>, Refusal> {
        Ok(vec![])
    }
    fn tcp_probe(&mut self, _: u16, _: std::time::Duration) -> bool {
        panic!("library delivery must not probe ports")
    }
    fn port_owner(&mut self, _: u16) -> PortBusy {
        panic!("library delivery must not inspect ports")
    }
    fn service_port_held(&mut self, _: &Place, _: Option<ProcessId>, _: &ServiceReceipt, _: &[u16]) -> bool {
        panic!("library delivery must not inspect service ports")
    }
    fn service_inspect(&mut self, _: &Place, _: Option<ProcessId>) -> Result<ServiceProcess, Refusal> {
        panic!("library delivery must not inspect services")
    }
    fn service_attempt(&mut self, _: &Place, _: u64) -> Result<deckhand_holder_wire::launch::Attempt, Refusal> {
        panic!("library delivery must not prepare service starts")
    }
    fn discard_service_attempt(&mut self, _: &deckhand_holder_wire::launch::Attempt) -> Result<(), Refusal> {
        panic!("library delivery must not discard service starts")
    }
    fn service_control(&mut self, _: &Place, _: Option<ProcessId>, _: &ServiceReceipt, _: ServiceControl) -> Result<ServiceProcess, Refusal> {
        panic!("library delivery must not control services")
    }
    fn midnight(&self, wall: Wall) -> Wall {
        wall
    }
    fn cancelled(&self) -> bool {
        false
    }
}

fn run_cmd<C: CommandArgs>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
    desk.hears(who);
    desk.asks(who, command);
    rests(desk);
    answer::<C>(desk, who).expect("command completed")
}

fn data_dir(desk: &Desk) -> Place {
    desk.model().engine.data().clone()
}

fn skill_id(name: &str) -> SkillId {
    name.parse().unwrap()
}

fn all_five_folders() -> Folders {
    let own = vec![
        own("pi", None, ".pi/agent"),
        own("pi", Some("work"), "accounts/work"),
        own("claude", None, ".claude"),
        own("claude", Some("work"), "accounts/work"),
        own("codex", None, ".codex"),
        own("antigravity", None, ".gemini/antigravity"),
        own("copilot", None, ".copilot"),
    ];
    Folders { skills: Some(place(&main_folder("skills"))), instructions: Some(place(&main_folder("instructions"))), own }
}

fn a_full_desk() -> (Desk, [ProjectId; 3]) {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/mono", &["/w/mono-fix"]);
    disk.folder(main_folder("skills"));
    disk.folder(main_folder("instructions"));
    disk.folder(main_folder("instructions/agents"));
    let all = projects(&mut desk, [SITE, SITE_FIX, OTHER]);
    desk.attaches();
    desk.does(|cx| {
        launch::users_environment(cx, [("PATH".into(), "/bin".into())].into());
        reads_from(cx, all_five_folders());
    });
    (desk, all)
}

fn run_gather(desk: &Desk, req: &GiveRequest) -> Result<GatheredGive, Refusal> {
    let job = gather_for_launch(desk.model(), req)?;
    let mut disk_files = files(desk).files();
    let mut out = TestOutside(&mut disk_files);
    job.work(&mut out)
}

fn run_give_plan(desk: &Desk, req: &GiveRequest) -> Result<(Given, ExportPlan), Refusal> {
    let gathered = run_gather(desk, req)?;
    let given = resolve_given(desk.model(), req, &gathered)?;
    let plan = export_given(&given, &data_dir(desk), req)?;
    Ok((given, plan))
}

fn run_stage(desk: &mut Desk, plan: &ExportPlan, now: Wall) -> Result<StagedGive, Refusal> {
    let mut job_res = None;
    desk.does(|cx| {
        job_res = Some(stage_for_launch(cx, plan, now));
    });
    let job = job_res.expect("stage job")?;
    let reservation_id = job.reservation_id();
    let mut disk_files = files(desk).files();
    let mut out = TestOutside(&mut disk_files);
    let res = job.work(&mut out);
    if res.is_err() {
        desk.does(|cx| release_stage(cx, reservation_id));
    }
    res
}

fn run_verify(desk: &Desk, req: &GiveRequest, staged: &StagedGive, plan: &ExportPlan) -> Result<VerifiedDelivery, Refusal> {
    let job = verify_for_handoff(desk.model(), req, staged, plan)?;
    let mut disk_files = files(desk).files();
    let mut out = TestOutside(&mut disk_files);
    job.work(&mut out)
}

/// Use the real launch transaction with a synthetic holder. Never start a system program.
fn pin_test(cx: &mut Cx<'_>, agent: AgentId, req: &GiveRequest, given: Given, plan: ExportPlan, verified: VerifiedDelivery) -> Result<(ChildKey, LaunchDelivery), Refusal> {
    use deckhand_holder_wire::launch::{Role, Size};
    let tab = cx.new_id();
    pin_delivery(cx, &launch::Owner::Tab(tab), req, given, plan, verified, |cx, delivery| {
        let mut launch = launch::testing::plan(launch::Speaker::Script);
        launch.spec.program = place("/w/stand-in");
        launch.spec.args.clone_from(&delivery.args);
        launch.speaks = None;
        launch.role = Role::Terminal(Size { columns: 80, rows: 24, width: 0, height: 0 });
        let child = launch::plain_terminal(cx, launch::Owner::Tab(tab), launch, agent)?;
        cx.model[testing::probe::Probe].set(&format!("child.{}", tab.local), &child.get().to_string());
        activity::began(cx, agent, child);
        Ok((Some(child), (child, delivery.clone())))
    })
}

fn run_full_launch(desk: &mut Desk, agent: AgentId, req: &GiveRequest, now: Wall) -> Result<(ChildKey, LaunchDelivery), Refusal> {
    let (given, plan) = run_give_plan(desk, req)?;
    let staged = run_stage(desk, &plan, now)?;
    let reservation_id = staged.reservation_id();
    let verified = match run_verify(desk, req, &staged, &plan) {
        Ok(v) => v,
        Err(err) => {
            desk.does(|cx| release_stage(cx, reservation_id));
            return Err(err);
        }
    };
    let mut res = Err(Refusal::new(ErrorCode::NotNow, "unrun"));
    desk.does(|cx| {
        res = pin_test(cx, agent, req, given.clone(), plan.clone(), verified);
    });
    let (child, delivery) = res?;
    if activity::is_at(desk.model(), agent, child) {
        assert_eq!(desk.tries(|cx| note_loaded(cx, agent, child, delivery.delivery_digest)).unwrap_err().code(), ErrorCode::Stale);
    }
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
    Ok((child, delivery))
}

fn req_for(harness_name: &str, project: Option<ProjectId>, folder: Option<&str>) -> GiveRequest {
    GiveRequest {
        harness: harness(harness_name),
        pi_home: (harness_name == "pi").then(|| home().inside(".pi/agent").unwrap()),
        project,
        folder: place(folder.unwrap_or(HOME)),
        account: None,
        model: None,
        is_atlas: false,
        is_chat: false,
        shared_profile: false,
        user_args: vec![],
        codex_version: None,
        mcp_problem: None,
        claude_has_managed_mcp: false,
        codex_mcp_server_ids: vec![],
        copilot_mcp_server_ids: vec![],
    }
}

fn trust_skill_dir(desk: &mut Desk, skill_name: &str) -> Trusted {
    let dir = place(&main_folder(&format!("skills/{skill_name}")));
    let mut disk_files = files(desk).files();
    let verified = scan_assets(&mut disk_files, &dir, &dir).unwrap().expect("assets present");
    let trusted = Trusted { hash: verified.hash, count: verified.count, bytes: verified.bytes, at: Wall::at(1000) };
    let id = skill_id(skill_name);
    desk.does(|cx| {
        cx.model[Library].skill_trust.insert(id, trusted.clone());
    });
    trusted
}

fn file_text<'a>(plan: &'a ExportPlan, rel: &str) -> &'a str {
    let f = plan.files.iter().find(|f| f.rel == rel).unwrap_or_else(|| {
        let names: Vec<&str> = plan.files.iter().map(|x| x.rel.as_str()).collect();
        panic!("missing exported file {rel:?}; present: {names:?}");
    });
    std::str::from_utf8(&f.bytes).expect("utf-8 exported file")
}

fn env_val<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

// =========================================================================
// 1. FIRST: Independent small property model proving isolation
// =========================================================================

#[derive(Debug, Clone)]
struct ModelSkill {
    name: String,
    /// `None` = global, `Some(0)` = P1 (`SITE`), `Some(1)` = P2 (`OTHER`).
    scope_project: Option<u8>,
    /// Bitmask over `[pi, claude, codex, antigravity, copilot]`; 0 = all harnesses.
    scope_harnesses: u8,
    /// `None` = all models, `Some(idx)` = specific model pattern.
    scope_model: Option<u8>,
    /// 0 = active, 1 = draft, 2 = disabled, 3 = archived.
    status: u8,
    has_asset: bool,
    trust_matches: bool,
    catalog_off: bool,
    /// 0 = none, 1 = shadowed in default account, 2 = shadowed in `work` account.
    shadowed_account: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ModelSession {
    /// 0 = global (no project), 1 = P1 (`SITE`), 2 = P1 worktree (`SITE_FIX`), 3 = P2 (`OTHER`).
    place: u8,
    /// 0 = default account (`None`), 1 = `work` account.
    account: u8,
    /// 0..5 = pi, claude, codex, antigravity, copilot.
    harness: u8,
    /// 0 = None, 1 = claude-sonnet-4, 2 = gpt-5, 3 = antigravity/gemini-2.5-pro.
    model: u8,
    is_atlas: bool,
    shared_profile: bool,
}

const ALL_HARNESSES: [&str; 5] = ["pi", "claude", "codex", "antigravity", "copilot"];
const ALL_MODELS: [Option<&str>; 4] = [None, Some("claude-sonnet-4"), Some("gpt-5"), Some("antigravity/gemini-2.5-pro")];

/// Completely independent oracle sharing ZERO code with `library::scope` or `library::give`.
fn oracle_for_session(skills: &[ModelSkill], s: &ModelSession) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>) {
    let mut active = BTreeSet::new();
    let mut drafts = BTreeSet::new();
    let mut assets = BTreeSet::new();
    let is_agy_shared = s.harness == 3 && s.shared_profile;
    for sk in skills {
        // 1. Status gate: only active (0) and Pi drafts (1) can ever be delivered.
        if sk.status == 2 || sk.status == 3 {
            continue;
        }
        if sk.status == 1 && s.harness != 0 {
            continue;
        }
        // 2. Shared profile on Antigravity NEVER delivers project-scoped skills.
        if is_agy_shared && sk.scope_project.is_some() {
            continue;
        }
        // 3. Project scope isolation (P1 worktree shares P1's main repo; P2 is separate; global has no project).
        if let Some(req_p) = sk.scope_project {
            let sess_p = match s.place {
                1 | 2 => Some(0u8),
                3 => Some(1u8),
                _ => None,
            };
            if sess_p != Some(req_p) {
                continue;
            }
        }
        // 4. Harness scope isolation (Pi on antigravity/* model also counts as antigravity).
        if sk.scope_harnesses != 0 {
            let direct = (sk.scope_harnesses & (1 << s.harness)) != 0;
            let pi_on_agy = s.harness == 0 && s.model == 3 && (sk.scope_harnesses & (1 << 3)) != 0;
            if !direct && !pi_on_agy {
                continue;
            }
        }
        // 5. Model scope isolation (exact match against our 3 concrete model names).
        if let Some(req_m) = sk.scope_model
            && s.model != req_m + 1
        {
            continue;
        }
        // 6. Catalog off check (applies to active skills; Pi drafts are explicit-only and never catalog-toggled off).
        if sk.status == 0 && sk.catalog_off {
            continue;
        }
        // 7. Native account shadowing (only for that harness's matching account when managed_only is false).
        if sk.status == 0 {
            let shadowed_here = (sk.shadowed_account == 1 && s.account == 0) || (sk.shadowed_account == 2 && s.account == 1);
            // We place native shadow skills only under pi's default & work accounts in the test harness.
            if s.harness == 0 && shadowed_here {
                continue;
            }
            active.insert(sk.name.clone());
        } else {
            drafts.insert(sk.name.clone());
        }
        if sk.has_asset && sk.trust_matches {
            assets.insert(sk.name.clone());
        }
    }
    (active, drafts, assets)
}

fn arb_skill(idx: usize) -> impl Strategy<Value = ModelSkill> {
    (
        prop_oneof![Just(None), Just(Some(0u8)), Just(Some(1u8))],
        0u8..32u8,
        prop_oneof![Just(None), Just(Some(0u8)), Just(Some(1u8)), Just(Some(2u8))],
        0u8..4u8,
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        0u8..3u8,
    )
        .prop_map(move |(scope_project, scope_harnesses, scope_model, status, has_asset, trust_matches, catalog_off, shadowed_account)| ModelSkill {
            name: format!("sk-{idx}"),
            scope_project,
            scope_harnesses,
            scope_model,
            status,
            has_asset,
            trust_matches,
            catalog_off,
            shadowed_account,
        })
}

fn arb_session() -> impl Strategy<Value = ModelSession> {
    (0u8..4u8, 0u8..2u8, 0u8..5u8, 0u8..4u8, any::<bool>(), any::<bool>()).prop_map(|(place, account, harness, model, is_atlas, shared_profile)| ModelSession {
        place,
        account,
        harness,
        model,
        is_atlas,
        shared_profile: harness == 3 && shared_profile,
    })
}

fn session_to_request(s: &ModelSession, ids: [ProjectId; 3]) -> GiveRequest {
    let [site, site_fix, other] = ids;
    let (project, folder) = match s.place {
        1 => (Some(site), place(SITE)),
        2 => (Some(site_fix), place(SITE_FIX)),
        3 => (Some(other), place(OTHER)),
        _ => (None, place(HOME)),
    };
    let account = if s.account == 1 { Some(place(&format!("{HOME}/accounts/work"))) } else { None };
    GiveRequest {
        harness: harness(ALL_HARNESSES[s.harness as usize]),
        pi_home: (ALL_HARNESSES[s.harness as usize] == "pi").then(|| account.clone().unwrap_or_else(|| home().inside(".pi/agent").unwrap())),
        project,
        folder,
        account,
        model: ALL_MODELS[s.model as usize].map(line),
        is_atlas: s.is_atlas,
        is_chat: false,
        shared_profile: s.shared_profile,
        user_args: vec![],
        codex_version: Some(Release::parse("0.163.0").unwrap()),
        mcp_problem: None,
        claude_has_managed_mcp: false,
        codex_mcp_server_ids: vec![],
        copilot_mcp_server_ids: vec![],
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    #[test]
    fn prop_isolation_independent_oracle(
        skills in (arb_skill(0), arb_skill(1), arb_skill(2), arb_skill(3)),
        sess_a in arb_session(),
        sess_b in arb_session(),
    ) {
        let skills = vec![skills.0, skills.1, skills.2, skills.3];
        let (mut desk, ids) = a_full_desk();
        let disk = files(&desk);
        let mut catalog_choices = Vec::new();

        // Also seed a project-only profile in SITE and OTHER to verify exported profile isolation!
        disk.put(format!("{SITE}/.deckhand/agents/site-only-prof.md"), "---\ndescription: Site profile\nmode: read-only\n---\nSite body.\n");
        disk.put(format!("{OTHER}/.deckhand/agents/other-only-prof.md"), "---\ndescription: Other profile\nmode: read-only\n---\nOther body.\n");

        for sk in &skills {
            let mut head_extra = String::new();
            if let Some(p) = sk.scope_project {
                let p_path = if p == 0 { SITE } else { OTHER };
                head_extra.push_str(&format!("scope_projects: {p_path}\n"));
            }
            if sk.scope_harnesses != 0 {
                let hs: Vec<&str> = (0..5).filter(|&i| (sk.scope_harnesses & (1 << i)) != 0).map(|i| ALL_HARNESSES[i]).collect();
                head_extra.push_str(&format!("scope_harnesses: {}\n", hs.join(", ")));
            }
            if let Some(m) = sk.scope_model {
                head_extra.push_str(&format!("scope_models: {}\n", ALL_MODELS[(m + 1) as usize].unwrap()));
            }
            let status_str = match sk.status {
                1 => "draft",
                2 => "stale",
                3 => "archived",
                _ => "active",
            };
            head_extra.push_str(&format!("status: {status_str}\n"));

            disk.put(skill_file(&sk.name), a_skill(&sk.name, &head_extra));
            if sk.has_asset {
                disk.put(main_folder(&format!("skills/{}/scripts/helper.sh", sk.name)), "#!/bin/sh\necho hi\n");
                let mut t = trust_skill_dir(&mut desk, &sk.name);
                if !sk.trust_matches {
                    t.hash = Sha256([0xAA; 32]);
                    let id = skill_id(&sk.name);
                    desk.does(|cx| { cx.model[Library].skill_trust.insert(id, t); });
                }
            }
            if sk.catalog_off {
                catalog_choices.push(PlacedChoice { place: ToolPlace::Default(Yes), tool: line(&format!("skill:{}", sk.name)), set: Inherited::Off });
            }
            if sk.shadowed_account == 1 {
                disk.put(format!("{HOME}/.pi/agent/skills/{}/SKILL.md", sk.name), a_skill(&sk.name, ""));
            } else if sk.shadowed_account == 2 {
                disk.put(format!("{HOME}/accounts/work/skills/{}/SKILL.md", sk.name), a_skill(&sk.name, ""));
            }
        }
        if !catalog_choices.is_empty() {
            let cat_path = data_dir(&desk).inside("v2/tool-catalog.json").unwrap();
            let cat_json = serde_json::json!({
                "choices": catalog_choices,
                "assigned": [],
                "managed_only": false,
                "policies": [],
            });
            disk.put(cat_path.path(), cat_json.to_string());
        }

        let req_a = session_to_request(&sess_a, ids);
        let req_b = session_to_request(&sess_b, ids);

        let (given_a, plan_a) = run_give_plan(&desk, &req_a).unwrap();
        let (given_b, plan_b) = run_give_plan(&desk, &req_b).unwrap();

        for (sess, given, plan) in [(&sess_a, &given_a, &plan_a), (&sess_b, &given_b, &plan_b)] {
            let (exp_active, exp_drafts, exp_assets) = oracle_for_session(&skills, sess);
            let got_active: BTreeSet<String> = given.skills.iter().filter(|s| !s.explicit_only).map(|s| s.name.clone()).collect();
            let got_drafts: BTreeSet<String> = given.skills.iter().filter(|s| s.explicit_only).map(|s| s.name.clone()).collect();
            let got_assets: BTreeSet<String> = given.skills.iter().filter(|s| s.assets.is_some()).map(|s| s.name.clone()).collect();
            prop_assert_eq!(&got_active, &exp_active, "active skill mismatch for {:?}", sess);
            prop_assert_eq!(&got_drafts, &exp_drafts, "draft skill mismatch for {:?}", sess);
            prop_assert_eq!(&got_assets, &exp_assets, "trusted asset mismatch for {:?}", sess);

            // Assert actual exported `plan.files` match the oracle with zero foreign skill/asset/draft leaks!
            let exported_active: BTreeSet<String> = plan
                .files
                .iter()
                .filter_map(|f| f.rel.strip_prefix("skills/")?.strip_suffix("/SKILL.md").map(str::to_owned))
                .collect();
            let exported_drafts: BTreeSet<String> = plan
                .files
                .iter()
                .filter_map(|f| f.rel.strip_prefix("explicit/")?.strip_suffix("/SKILL.md").map(str::to_owned))
                .collect();
            let exported_assets: BTreeSet<String> = plan
                .files
                .iter()
                .filter_map(|f| {
                    let rest = f.rel.strip_prefix("skills/").or_else(|| f.rel.strip_prefix("explicit/"))?;
                    rest.strip_suffix("/scripts/helper.sh").map(str::to_owned)
                })
                .collect();
            prop_assert_eq!(exported_active, exp_active, "exported active SKILL.md mismatch for {:?}", sess);
            prop_assert_eq!(exported_drafts, exp_drafts, "exported draft SKILL.md mismatch for {:?}", sess);
            prop_assert_eq!(exported_assets, exp_assets, "exported companion asset mismatch for {:?}", sess);

            // Assert `DECKHAND_TOOLS_OFF` never leaks foreign-project skill IDs!
            if let Some(off_env) = env_val(&plan.env, "DECKHAND_TOOLS_OFF") {
                for sk in &skills {
                    let is_foreign = matches!((sk.scope_project, sess.place), (Some(0), 0 | 3) | (Some(1), 0..=2));
                    if is_foreign {
                        prop_assert!(!off_env.contains(&sk.name), "foreign skill {} leaked into DECKHAND_TOOLS_OFF={off_env}", sk.name);
                    }
                }
            }

            // Assert exported profile isolation across projects and shared profiles!
            let has_site_prof = plan.files.iter().any(|f| f.rel.contains("site-only-prof"));
            let has_other_prof = plan.files.iter().any(|f| f.rel.contains("other-only-prof"));
            let expect_site_prof = !sess.shared_profile && matches!(sess.place, 1 | 2);
            let expect_other_prof = !sess.shared_profile && sess.place == 3;
            prop_assert_eq!(has_site_prof, expect_site_prof, "site profile leak/missing for {:?}", sess);
            prop_assert_eq!(has_other_prof, expect_other_prof, "other profile leak/missing for {:?}", sess);

            // Every exported file must live strictly inside `<data>/v2/library-give/<harness>/<stage_key>`.
            let root = data_dir(&desk).inside(&format!("v2/library-give/{}", ALL_HARNESSES[sess.harness as usize])).unwrap();
            prop_assert!(root.way_to(&plan.stage_dir).is_some());
        }

        // Distinct scopes NEVER share a staged folder!
        if sess_a != sess_b {
            prop_assert_ne!(plan_a.stage_dir, plan_b.stage_dir, "distinct scopes shared stage_dir: {:?} vs {:?}", sess_a, sess_b);
        } else {
            prop_assert_eq!(plan_a.stage_dir, plan_b.stage_dir, "identical scopes must be deterministic");
        }
    }
}

// =========================================================================
// 2. One Given for list/explanation AND delivery
// =========================================================================

#[test]
fn list_explanation_and_delivery_share_one_rule() {
    let (mut desk, [site, _, other]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);

    disk.put(skill_file("alpha"), a_skill("alpha", ""));
    disk.put(skill_file("site-only"), a_skill("site-only", &format!("scope_projects: {SITE}\n")));
    disk.put(skill_file("locked-on"), a_skill("locked-on", "locked: true\n"));
    disk.put(main_folder("instructions/AGENTS.md"), "Global shared instruction.\n");
    disk.put(main_folder("instructions/pi.md"), "Pi specific addition.\n");

    // Disable `alpha` in `site` via the real `LibraryToolActivate` command.
    run_cmd(&mut desk, &mut user, LibraryToolActivate { choices: vec![PlacedChoice { place: ToolPlace::Project(site), tool: line("skill:alpha"), set: Inherited::Off }].try_into().unwrap() }).unwrap();

    // Query `library.tools` for `site` + `pi`.
    let listed = run_cmd(&mut desk, &mut user, LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None }).unwrap();

    // Resolve `Given` for the exact same scope (`site`, `SITE`, `pi`).
    let req = req_for("pi", Some(site), Some(SITE));
    let (given, plan) = run_give_plan(&desk, &req).unwrap();

    // Every skill row in `Given::explain()` agrees 100% with `LibraryTools` (`on`, `why`, `state`).
    for id in ["skill:alpha", "skill:site-only", "skill:locked-on"] {
        let from_list = listed.tools.iter().find(|r| r.tool.as_str() == id).unwrap_or_else(|| panic!("missing {id} in LibraryTools"));
        let from_give = given.explain().iter().find(|r| r.tool.as_str() == id).unwrap_or_else(|| panic!("missing {id} in Given"));
        assert_eq!(from_list.on, from_give.on, "disagreement on `on` for {id}");
        assert_eq!(from_list.why, from_give.why, "disagreement on `why` for {id}");
        assert_eq!(from_list.state, from_give.state, "disagreement on `state` for {id}");
        assert_eq!(from_give.state, ToolState::Configured, "must NEVER be Loaded before agent reports");
    }

    // Exported files match the resolved decisions: `alpha` is OFF (not exported), `site-only` & `locked-on` are ON.
    let exported_skills: BTreeSet<&str> = given.skills.iter().map(|s| s.name.as_str()).collect();
    assert!(!exported_skills.contains("alpha"));
    assert!(exported_skills.contains("site-only"));
    assert!(exported_skills.contains("locked-on"));
    assert!(plan.files.iter().any(|f| f.rel == "skills/site-only/SKILL.md"));
    assert!(plan.files.iter().any(|f| f.rel == "skills/locked-on/SKILL.md"));
    assert!(!plan.files.iter().any(|f| f.rel == "skills/alpha/SKILL.md"));

    // Instructions in `Given` match `LibraryInstructionPlan`.
    assert!(given.instructions.text.contains("Global shared instruction."));
    assert!(given.instructions.text.contains("Pi specific addition."));

    // Other project does NOT receive `site-only`, and DOES receive `alpha` (global default ON).
    let (given_other, _) = run_give_plan(&desk, &req_for("pi", Some(other), Some(OTHER))).unwrap();
    let other_skills: BTreeSet<&str> = given_other.skills.iter().map(|s| s.name.as_str()).collect();
    assert!(other_skills.contains("alpha"));
    assert!(!other_skills.contains("site-only"));
}

// =========================================================================
// 3. Per-harness differences table (all 5 harnesses, every cell tested)
// =========================================================================

#[test]
fn harness_differences_table_covers_all_five_harnesses() {
    let seen: BTreeSet<&str> = HARNESS_DIFFERENCES.iter().map(|r| r.harness).collect();
    for h in ALL_HARNESSES {
        assert!(seen.contains(h), "HARNESS_DIFFERENCES missing harness {h}");
    }
    assert!(HARNESS_DIFFERENCES.len() >= 10);
    for row in HARNESS_DIFFERENCES {
        assert!(!row.aspect.is_empty() && !row.rule.is_empty() && !row.v1_ref.is_empty());
    }
}

#[test]
fn pi_exporter_drafts_bundled_prompts_managed_only_and_accounts() {
    let (mut desk, [site, _, other]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);

    disk.put(skill_file("live-sk"), a_skill("live-sk", ""));
    disk.put(skill_file("draft-sk"), a_skill("draft-sk", "status: draft\n"));
    // Shadow `live-sk` ONLY in the `work` Pi account.
    disk.put(format!("{HOME}/accounts/work/skills/live-sk/SKILL.md"), a_skill("live-sk", ""));

    // Create a global managed prompt `review` (replaces bundled `prompt:pi:review`)
    // and a project-local prompt `implement` in `site` (replaces bundled only in `site`).
    run_cmd(
        &mut desk,
        &mut user,
        LibraryPromptCreate { harness: harness("pi"), name: line("review"), scope: ProfileScope::Everywhere(deckhand_protocol::command::library::ProfileEverywhere {}), from: None },
    )
    .unwrap();
    run_cmd(&mut desk, &mut user, LibraryPromptCreate { harness: harness("pi"), name: line("implement"), scope: ProfileScope::Project(ProfileInProject { project: site }), from: None }).unwrap();

    // Enable managed-only mode in global catalog via the real command.
    run_cmd(&mut desk, &mut user, LibraryToolPolicy { place: Where::Default(Yes), managed_only: Inherited::On }).unwrap();

    // Non-Atlas Pi launch in `site`, default account.
    let (given, plan) = run_give_plan(&desk, &req_for("pi", Some(site), Some(SITE))).unwrap();
    assert!(given.managed_only.on);

    // Active skill is passed via `--skill <stage_dir>/skills` and NOT in `explicit/`.
    assert!(plan.files.iter().any(|f| f.rel == "skills/live-sk/SKILL.md"));
    assert!(plan.args.windows(2).any(|w| w[0] == "--skill" && w[1].ends_with("/skills")));

    // Draft skill is exported ONLY to `explicit/draft-sk/SKILL.md` and `DECKHAND_PI_SKILL_DIRS`, NEVER `--skill`.
    assert!(plan.files.iter().any(|f| f.rel == "explicit/draft-sk/SKILL.md"));
    assert!(!plan.files.iter().any(|f| f.rel == "skills/draft-sk/SKILL.md"));
    assert!(!plan.args.iter().any(|a| a.contains("draft-sk")));
    let skill_dirs: Vec<String> = serde_json::from_str(env_val(&plan.env, "DECKHAND_PI_SKILL_DIRS").expect("DECKHAND_PI_SKILL_DIRS set")).unwrap();
    assert!(skill_dirs.iter().any(|d| d.ends_with("/explicit")));

    // Bundled `prompt:pi:review` is suppressed in `DECKHAND_TOOLS_OFF` because global `review` replaces it.
    let tools_off: Vec<String> = serde_json::from_str(env_val(&plan.env, "DECKHAND_TOOLS_OFF").expect("DECKHAND_TOOLS_OFF set")).unwrap();
    assert!(tools_off.iter().any(|x| x == "prompt:pi:review"), "tools_off={tools_off:?}");
    assert!(plan.files.iter().any(|f| f.rel == "prompts/review.md"));
    assert!(plan.args.windows(2).any(|w| w[0] == "--prompt-template" && w[1].ends_with("/prompts/review.md")));

    // Non-Atlas managed-only passes `--no-skills`, `--no-prompt-templates`, `--no-mcp`, NEVER `--no-extensions`.
    assert!(plan.args.iter().any(|a| a == "--no-skills"));
    assert!(plan.args.iter().any(|a| a == "--no-prompt-templates"));
    assert!(plan.args.iter().any(|a| a == "--no-mcp"));
    assert!(!plan.args.iter().any(|a| a == "--no-extensions"));

    // Atlas tab MUST NOT receive `--no-skills` / `--no-prompt-templates` / `--no-mcp`.
    let mut atlas_req = req_for("pi", Some(site), Some(SITE));
    atlas_req.is_atlas = true;
    let (_, atlas_plan) = run_give_plan(&desk, &atlas_req).unwrap();
    assert!(!atlas_plan.args.iter().any(|a| a == "--no-skills" || a == "--no-prompt-templates" || a == "--no-mcp"));
    assert_ne!(plan.stage_dir, atlas_plan.stage_dir);

    // Disable managed-only and verify account-scoped native shadowing: `work` hides `live-sk`, default keeps it.
    run_cmd(&mut desk, &mut user, LibraryToolPolicy { place: Where::Default(Yes), managed_only: Inherited::Off }).unwrap();
    let mut work_req = req_for("pi", Some(other), Some(OTHER));
    work_req.account = Some(place(&format!("{HOME}/accounts/work")));
    work_req.pi_home.clone_from(&work_req.account);
    let (given_work, plan_work) = run_give_plan(&desk, &work_req).unwrap();
    assert!(!given_work.skills.iter().any(|s| s.name == "live-sk"));
    let (given_default, plan_default) = run_give_plan(&desk, &req_for("pi", Some(other), Some(OTHER))).unwrap();
    assert!(given_default.skills.iter().any(|s| s.name == "live-sk"));
    assert_ne!(plan_work.stage_dir, plan_default.stage_dir);
}

#[test]
fn claude_exporter_plugin_agents_json_readonly_and_managed_only() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);

    disk.put(skill_file("deploy"), a_skill("deploy", ""));
    disk.put(main_folder("instructions/prompts/release.md"), "Release checklist prompt.\n");
    run_cmd(&mut desk, &mut user, LibraryToolPolicy { place: Where::Default(Yes), managed_only: Inherited::On }).unwrap();

    // 1. Global user-owned profile with explicit non-wildcard MCP (valid for `--agents` JSON).
    disk.put(profile_file("auditor"), "---\nname: auditor\ndescription: Audits changes\nmode: read-only\ntools: [read, search]\nmcp_servers: [github]\n---\nAudit everything carefully.\n");
    // 2. Global read-only profile with ZERO effective tools (excludes defaults) + valid `permissionMode: plan` -> must disallow Edit, Write, NotebookEdit AND enter `--agents` JSON.
    disk.put(
        profile_file("pure-reader"),
        "---\nname: pure-reader\ndescription: Pure read-only advisor\nmode: read-only\nexcludeTools: [read, search, execute]\npermissionMode: plan\n---\nAdvise without editing.\n",
    );
    // 3. Global wildcard MCP profile -> allowed in plugin `agents/`, REJECTED from `--agents` JSON.
    disk.put(profile_file("wild"), "---\nname: wild\ndescription: Wildcard MCP user\nmode: writer\nmcp_servers: [\"*\"]\n---\nWild body.\n");
    // 4. Global profile colliding with Claude built-in name (`explore` -> case-insensitive `Explore`) -> REJECTED from `--agents` JSON.
    disk.put(profile_file("explore"), "---\nname: explore\ndescription: Shadow built-in\nmode: read-only\nmcp_servers: [github]\n---\nExplore body.\n");
    // 5. Project-scoped profile in `.deckhand/agents/` -> allowed in plugin `agents/`, NEVER in `--agents` JSON!
    disk.put(
        format!("{SITE}/.deckhand/agents/proj-helper.md"),
        "---\nname: proj-helper\ndescription: Project helper\nmode: read-only\ntools: [read]\nmcp_servers: [github]\n---\nProject-local instructions.\n",
    );

    let req = req_for("claude", Some(site), Some(SITE));
    let (_, plan) = run_give_plan(&desk, &req).unwrap();

    // Plugin manifest + skills + agents + commands.
    let manifest: serde_json::Value = serde_json::from_str(file_text(&plan, ".claude-plugin/plugin.json")).unwrap();
    assert_eq!(manifest["name"], "deckhand-skills");
    assert!(plan.files.iter().any(|f| f.rel == "skills/deploy/SKILL.md"));
    assert!(plan.files.iter().any(|f| f.rel == "commands/release.md"));
    assert!(plan.args.windows(2).any(|w| w[0] == "--plugin-dir" && w[1] == plan.stage_dir.path().to_string_lossy()));

    // Read-only zero-tools profile MUST emit `disallowedTools:` including Edit, Write, NotebookEdit.
    let pure_reader_md = file_text(&plan, "agents/pure-reader.md");
    assert!(pure_reader_md.contains("disallowedTools:") && pure_reader_md.contains("Edit") && pure_reader_md.contains("Write") && pure_reader_md.contains("NotebookEdit"), "got:\n{pure_reader_md}");

    // `--agents` JSON rights boundary:
    let agents_idx = plan.args.iter().position(|a| a == "--agents").expect("--agents flag present");
    let agents_json_str = &plan.args[agents_idx + 1];
    assert!(agents_json_str.len() <= 128 * 1024);
    let agents_json: serde_json::Map<String, serde_json::Value> = serde_json::from_str(agents_json_str).unwrap();
    assert!(agents_json.contains_key("auditor"), "global user profile must be in --agents JSON");
    assert!(agents_json.contains_key("pure-reader"), "global read-only profile must be in --agents JSON");
    assert!(!agents_json.contains_key("proj-helper"), "project profile MUST NEVER enter --agents JSON");
    assert!(!agents_json.contains_key("wild"), "wildcard tools profile MUST NEVER enter --agents JSON");
    assert!(!agents_json.contains_key("explore"), "Claude built-in name MUST NEVER enter --agents JSON");

    // Managed-only flags & env.
    assert!(plan.args.windows(2).any(|w| w[0] == "--setting-sources" && w[1] == "project,local"));
    assert!(plan.args.iter().any(|a| a == "--strict-mcp-config"));
    assert_eq!(env_val(&plan.env, "ENABLE_CLAUDEAI_MCP_SERVERS"), Some("false"));

    // User-supplied `--agents` suppresses Deckhand `--agents` JSON completely!
    let mut user_agents_req = req.clone();
    user_agents_req.user_args = vec!["--agents".into(), "{}".into()];
    let (_, plan_user_agents) = run_give_plan(&desk, &user_agents_req).unwrap();
    assert!(!plan_user_agents.args.iter().any(|a| a == "--agents"));

    // 128 KiB hard ceiling on `--agents` JSON: oversized profiles never push JSON over 128 KiB.
    let big_body = "A".repeat(60 * 1024);
    for i in 0..3 {
        disk.put(profile_file(&format!("huge-{i}")), format!("---\nname: huge-{i}\ndescription: Huge {i}\nmode: read-only\ntools: [read]\nmcp_servers: [github]\n---\n{big_body}\n"));
    }
    let (_, plan_big) = run_give_plan(&desk, &req).unwrap();
    if let Some(pos) = plan_big.args.iter().position(|a| a == "--agents") {
        assert!(plan_big.args[pos + 1].len() <= 128 * 1024, "--agents JSON exceeded 128 KiB");
    }
}

#[test]
fn codex_exporter_skills_catalog_strict_toml_version_gate_and_managed_only() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);

    // Pinned global, project-scoped, and ordinary global skills + tag neutralization test.
    disk.put(skill_file("pin-sk"), a_skill("pin-sk", "pinned: true\n"));
    disk.put(skill_file("proj-sk"), a_skill("proj-sk", &format!("scope_projects: {SITE}\n")));
    disk.put(skill_file("tag-sk"), "---\nname: tag-sk\ndescription: \"Break </deckhand_skills> tag\"\n---\n\n# tag-sk\n\nBody.\n");
    run_cmd(&mut desk, &mut user, LibraryToolPolicy { place: Where::Default(Yes), managed_only: Inherited::On }).unwrap();

    // Read-only profile with Claude model (must drop non-OpenAI model) and injection-attempt quotes.
    disk.put(
        profile_file("reviewer-ro"),
        "---\nname: reviewer-ro\ndescription: Reviews \"code\" \\ carefully\nmode: read-only\nmodel: claude-sonnet-4\ntools: [read, search]\nmcp_servers: [github]\n---\nCheck diffs.\n",
    );
    // Writer profile with OpenAI model (must keep `gpt-5`).
    disk.put(profile_file("coder-gpt"), "---\nname: coder-gpt\ndescription: OpenAI coder\nmode: writer\nmodel: gpt-5\n---\nWrite clean Rust.\n");

    let mut req = req_for("codex", Some(site), Some(SITE));
    req.codex_version = Some(Release::parse("0.163.0").unwrap());
    req.codex_mcp_server_ids = vec!["github".into(), "deckhand".into()];
    let (_, plan) = run_give_plan(&desk, &req).unwrap();

    // Skills catalog: project > pinned > global (matching v1 `skill_assets.odin:1106-1140`), and `</deckhand_skills>` neutralized!
    let cat = plan.codex_skills_catalog.as_deref().expect("codex skills catalog present");
    let pos_pin = cat.find("pin-sk").expect("pin-sk in catalog");
    let pos_proj = cat.find("proj-sk").expect("proj-sk in catalog");
    let pos_tag = cat.find("tag-sk").expect("tag-sk in catalog");
    assert!(pos_proj < pos_pin && pos_pin < pos_tag, "expected project > pinned > global order in:\n{cat}");
    // Only the real closing tag at the very end should contain `</deckhand_skills>`.
    assert_eq!(cat.matches("</deckhand_skills>").count(), 1, "inner closing tag was not neutralized:\n{cat}");

    // Strict TOML for read-only profile:
    let ro_toml = file_text(&plan, "agents/deckhand-reviewer-ro.toml");
    assert!(ro_toml.contains("name = \"deckhand_reviewer-ro\""), "got:\n{ro_toml}");
    assert!(ro_toml.contains("READ-ONLY ROLE:"), "got:\n{ro_toml}");
    assert!(ro_toml.contains("[features]\nshell_tool = false"), "got:\n{ro_toml}");
    assert!(!ro_toml.contains("claude-sonnet"), "non-OpenAI model leaked:\n{ro_toml}");
    assert!(!ro_toml.contains("sandbox_mode"), "sandbox_mode must NEVER be emitted:\n{ro_toml}");
    assert!(!ro_toml.contains("approval_policy"), "approval_policy must NEVER be emitted:\n{ro_toml}");
    assert!(!ro_toml.contains("mcp_servers"), "mcp_servers must NEVER be emitted:\n{ro_toml}");

    // Writer profile keeps OpenAI model `gpt-5` and omits `shell_tool = false`.
    let gpt_toml = file_text(&plan, "agents/deckhand-coder-gpt.toml");
    assert!(gpt_toml.contains("model = \"gpt-5\""), "got:\n{gpt_toml}");
    assert!(!gpt_toml.contains("shell_tool = false"), "writer should not disable shell_tool:\n{gpt_toml}");

    // `-c` subagent args present at 0.163.0.
    assert!(plan.args.iter().any(|a| a.starts_with("agents.deckhand_reviewer-ro.config_file=")));

    // Managed-only NEVER sets/overrides `CODEX_HOME`, disables bundled skills and non-deckhand MCP servers.
    assert!(env_val(&plan.env, "CODEX_HOME").is_none());
    assert!(plan.args.iter().any(|a| a == "skills.bundled.enabled=false"));
    assert!(plan.args.iter().any(|a| a == "mcp_servers.github.enabled=false"));
    assert!(!plan.args.iter().any(|a| a == "mcp_servers.deckhand.enabled=false"));

    // Version floor `< 0.163.0` disables subagent `-c` args!
    let mut old_req = req.clone();
    old_req.codex_version = Some(Release::parse("0.162.9").unwrap());
    let (_, old_plan) = run_give_plan(&desk, &old_req).unwrap();
    assert!(!old_plan.args.iter().any(|a| a.contains("agents.deckhand_")), "Codex < 0.163.0 must not emit -c agents.*");

    // User `-c agents.enabled=false` or `-c agents={enabled=false}` suppresses subagent `-c` args!
    for disable_arg in ["agents.enabled=false", "agents={enabled=false}"] {
        let mut dis_req = req.clone();
        dis_req.user_args = vec!["-c".into(), disable_arg.into()];
        let (_, dis_plan) = run_give_plan(&desk, &dis_req).unwrap();
        assert!(!dis_plan.args.iter().any(|a| a.contains("agents.deckhand_")), "must respect {disable_arg}");
    }
}

#[test]
fn antigravity_exporter_manifest_hooks_shared_profile_tiers_allowlist_and_readonly() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);

    // Even with ZERO skills, Antigravity ALWAYS emits `plugin.json` and `hooks.json`.
    let (_, empty_plan) = run_give_plan(&desk, &req_for("antigravity", None, None)).unwrap();
    assert!(empty_plan.files.iter().any(|f| f.rel == "plugin.json"));
    assert!(empty_plan.files.iter().any(|f| f.rel == "hooks.json"));

    disk.put(skill_file("global-sk"), a_skill("global-sk", ""));
    disk.put(skill_file("proj-sk"), a_skill("proj-sk", &format!("scope_projects: {SITE}\n")));
    run_cmd(&mut desk, &mut user, LibraryToolPolicy { place: Where::Default(Yes), managed_only: Inherited::On }).unwrap();

    // Profile with model tier mapping (`haiku -> flash_lite`, `sonnet -> flash`, `opus -> pro`),
    // `search -> read_file` (NOT `run_command`), and read-only zero tools + unspecified MCP.
    disk.put(profile_file("fast-ro"), "---\nname: fast-ro\ndescription: Fast search reviewer\nmode: read-only\nmodel: claude-haiku-4\ntools: [search, bash]\n---\nReview fast.\n");
    disk.put(profile_file("empty-ro"), "---\nname: empty-ro\ndescription: Zero tools read-only\nmode: read-only\nmodel: claude-opus-4\nexcludeTools: [read, search, execute]\n---\nOnly reason.\n");
    disk.put(format!("{SITE}/.deckhand/agents/site-agent.md"), "---\nname: site-agent\ndescription: Site agent\nmode: read-only\ntools: [read]\n---\nSite only.\n");

    // Non-shared profile in `site`: gets both global + project skills and `site-agent` under `subagents/agents/`.
    let (_, plan) = run_give_plan(&desk, &req_for("antigravity", Some(site), Some(SITE))).unwrap();
    assert!(plan.files.iter().any(|f| f.rel == "skills/global-sk/SKILL.md"));
    assert!(plan.files.iter().any(|f| f.rel == "skills/proj-sk/SKILL.md"));
    assert!(plan.files.iter().any(|f| f.rel == "subagents/plugin.json"));
    assert!(plan.files.iter().any(|f| f.rel == "subagents/agents/site-agent.md"));
    assert_eq!(env_val(&plan.env, "DECKHAND_AGY_MANAGED_ONLY"), Some("1"));

    // Verify `fast-ro`: tier `flash_lite`, `search -> read_file`, read-only strips `run_command`/`bash`, unspecified `mcpServers: []`.
    let fast_md = file_text(&plan, "subagents/agents/fast-ro.md");
    assert!(fast_md.contains("model: flash_lite"), "got:\n{fast_md}");
    assert!(fast_md.contains("read_file"), "search must map to read_file:\n{fast_md}");
    assert!(!fast_md.contains("run_command"), "read-only must never emit run_command:\n{fast_md}");
    assert!(fast_md.contains("mcpServers: []"), "read-only unspecified mcpServers must be []:\n{fast_md}");

    // Verify `empty-ro`: tier `pro`, read-only ALWAYS emits `tools: []` even when empty!
    let empty_md = file_text(&plan, "subagents/agents/empty-ro.md");
    assert!(empty_md.contains("model: pro"), "got:\n{empty_md}");
    assert!(empty_md.contains("tools: []"), "read-only with zero tools MUST emit tools: []:\n{empty_md}");
    assert!(empty_md.contains("mcpServers: []"), "got:\n{empty_md}");

    // Shared profile: MUST omit project skills and project-scoped agents!
    let mut shared_req = req_for("antigravity", Some(site), Some(SITE));
    shared_req.shared_profile = true;
    let (_, shared_plan) = run_give_plan(&desk, &shared_req).unwrap();
    assert!(shared_plan.files.iter().any(|f| f.rel == "skills/global-sk/SKILL.md"));
    assert!(!shared_plan.files.iter().any(|f| f.rel == "skills/proj-sk/SKILL.md"), "shared profile leaked project skill");
    assert!(!shared_plan.files.iter().any(|f| f.rel == "subagents/agents/site-agent.md"), "shared profile leaked project agent");
    assert_ne!(plan.stage_dir, shared_plan.stage_dir);
}

#[test]
fn copilot_exporter_plugin_agents_30k_cap_mcp_and_managed_only() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);

    disk.put(skill_file("lint-sk"), a_skill("lint-sk", ""));
    run_cmd(&mut desk, &mut user, LibraryToolPolicy { place: Where::Default(Yes), managed_only: Inherited::On }).unwrap();

    // Profile with >30,000-char body (line-oriented), MCP server `github`, and quotes in description.
    let line_chunk = "1234567890123456789012345678901234567890123456789\n"; // 50 chars
    let huge_body = line_chunk.repeat(700); // 35,000 chars
    disk.put(profile_file("cop-mcp"), format!("---\nname: cop-mcp\ndescription: Copilot \"reviewer\"\nmode: writer\nmcp_servers: [github]\n---\n{huge_body}"));
    disk.put(profile_file("cop-star"), "---\nname: cop-star\ndescription: Full writer\nmode: writer\ntools: [\"*\"]\n---\nFull tools.\n");

    let mut req = req_for("copilot", Some(site), Some(SITE));
    req.copilot_mcp_server_ids = vec!["slack".into(), "linear".into(), "deckhand".into()];
    let (_, plan) = run_give_plan(&desk, &req).unwrap();

    // Plugin manifest + skills + agents.
    let manifest: serde_json::Value = serde_json::from_str(file_text(&plan, "plugin.json")).unwrap();
    assert_eq!(manifest["name"], "deckhand-skills");
    assert!(plan.files.iter().any(|f| f.rel == "skills/lint-sk/SKILL.md"));

    // Verify `cop-mcp.agent.md`:
    let mcp_agent = file_text(&plan, "agents/cop-mcp.agent.md");
    assert!(mcp_agent.contains(r#"description: "Copilot \"reviewer\"""#), "description must be double-quoted:\n{mcp_agent}");
    assert!(mcp_agent.contains(r#""github/*""#), "MCP server must expand to <server>/*:\n{mcp_agent}");
    assert!(!mcp_agent.contains(r#""*""#), "specific MCP list must expand defaults without bare '*':\n{mcp_agent}");
    assert!(!mcp_agent.contains("mcp-servers:"), "must NEVER emit mcp-servers:\n{mcp_agent}");
    assert!(!mcp_agent.contains("modelPolicy"), "must NEVER emit modelPolicy:\n{mcp_agent}");
    // Body strictly <= 30,000 chars!
    let body_after_fm = mcp_agent.splitn(3, "---\n").nth(2).expect("frontmatter + body");
    assert!(body_after_fm.trim().chars().count() <= 30_000, "Copilot body exceeded 30,000 chars: {}", body_after_fm.trim().chars().count());

    // Verify `cop-star.agent.md`: quoted `["*"]`.
    let star_agent = file_text(&plan, "agents/cop-star.agent.md");
    assert!(star_agent.contains(r#"tools: ["*"]"#), "got:\n{star_agent}");

    // Managed-only keeps `COPILOT_HOME` untouched and passes `--disable-builtin-mcps` + `--disable-mcp-server=...` (excluding `deckhand`).
    assert!(env_val(&plan.env, "COPILOT_HOME").is_none());
    assert!(plan.args.iter().any(|a| a == "--disable-builtin-mcps"));
    assert!(plan.args.iter().any(|a| a == "--disable-mcp-server=slack"));
    assert!(plan.args.iter().any(|a| a == "--disable-mcp-server=linear"));
    assert!(!plan.args.iter().any(|a| a == "--disable-mcp-server=deckhand"));
}

#[test]
fn gating_errors_not_exported_and_preview_profile_export() {
    let (desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);

    // Custom profile with empty body -> gated out of staged exports, preview explains why.
    disk.put(profile_file("empty-body"), "---\nname: empty-body\ndescription: Missing body\nmode: read-only\n---\n   \n");
    // Custom profile with broken YAML frontmatter -> gated out of staged exports.
    disk.put(profile_file("bad-yaml"), "---\nname: bad-yaml\nmode: bogus-mode\n---\nSome body.\n");
    // Valid custom profile for preview across all 5 harnesses.
    disk.put(profile_file("valid-pro"), "---\nname: valid-pro\ndescription: Valid preview profile\nmode: read-only\nmodel: gpt-5\ntools: [read, search]\n---\nInspect cleanly.\n");

    for h in ["claude", "codex", "antigravity", "copilot"] {
        let mut req = req_for(h, Some(site), Some(SITE));
        req.codex_version = Some(Release::parse("0.163.0").unwrap());
        let (given, plan) = run_give_plan(&desk, &req).unwrap();
        assert!(!plan.files.iter().any(|f| f.rel.contains("empty-body")), "{h} exported empty-body profile");
        assert!(!plan.files.iter().any(|f| f.rel.contains("bad-yaml")), "{h} exported bad-yaml profile");
        assert!(plan.files.iter().any(|f| f.rel.contains("valid-pro")), "{h} missing valid-pro profile");
        let valid_p = given.profiles.iter().find(|p| p.role == "valid-pro").unwrap();
        let preview = preview_profile_export(&harness(h), valid_p);
        assert!(preview.contains("Inspect cleanly."), "{h} preview missing body:\n{preview}");
        if let Some(bad_p) = given.profiles.iter().find(|p| p.role == "empty-body") {
            let bad_preview = preview_profile_export(&harness(h), bad_p);
            assert!(bad_preview.contains("Not exported"), "{h} should explain why empty-body is gated:\n{bad_preview}");
        }
    }
}

// =========================================================================
// 4. Trust, clean SKILL.md export, ledger holds, nested git, tamper & zero native writes
// =========================================================================

#[test]
fn trust_frontmatter_ledger_holds_nested_git_and_tamper_detection() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);

    // User-owned skill with Deckhand-internal fields + extra `allowed-tools` + trusted companion asset.
    disk.put(
        skill_file("user-sk"),
        "---\nname: user-sk\ndescription: User skill\nscope_projects: /w/mono/site\nstatus: active\nlocked: true\npinned: true\nversion: 3\ncreated_by: user\nallow_atlas_patches: true\nallowed-tools: Read, Grep\n---\n\n# User Skill\n\nBody.\n",
    );
    disk.put(main_folder("skills/user-sk/scripts/run.sh"), "#!/bin/sh\necho ok\n");
    trust_skill_dir(&mut desk, "user-sk");

    // Agent-authored skill with extra `hooks` and `allowed-tools` -> MUST be stripped!
    disk.put(skill_file("agent-sk"), "---\nname: agent-sk\ndescription: Agent skill\ncreated_by: agent\nallowed-tools: Bash(*)\nhooks: PreToolUse\n---\n\n# Agent Skill\n\nBody.\n");

    // Snapshot user-owned harness folders before staging across ALL 5 harnesses.
    let native_paths = [
        format!("{HOME}/.pi/agent/AGENTS.md"),
        format!("{HOME}/.claude/CLAUDE.md"),
        format!("{HOME}/.codex/AGENTS.md"),
        format!("{HOME}/.gemini/GEMINI.md"),
        format!("{HOME}/.copilot/copilot-instructions.md"),
    ];
    for p in &native_paths {
        disk.put(p, "user-native-untouched");
    }

    let req = req_for("claude", Some(site), Some(SITE));
    let (_, plan) = run_give_plan(&desk, &req).unwrap();

    // User skill keeps `allowed-tools`, strips all Deckhand-internal fields, and includes trusted asset.
    let user_md = file_text(&plan, "skills/user-sk/SKILL.md");
    assert!(user_md.contains("allowed-tools: Read, Grep"), "user extra field lost:\n{user_md}");
    for forbidden in ["scope_projects", "status:", "locked:", "pinned:", "version:", "created_by:", "allow_atlas_patches"] {
        assert!(!user_md.contains(forbidden), "Deckhand-internal field {forbidden} leaked:\n{user_md}");
    }
    assert!(plan.files.iter().any(|f| f.rel == "skills/user-sk/scripts/run.sh"));

    // Agent-authored skill strips `hooks` and `allowed-tools`!
    let agent_md = file_text(&plan, "skills/agent-sk/SKILL.md");
    assert!(!agent_md.contains("allowed-tools"), "agent-authored allowed-tools leaked:\n{agent_md}");
    assert!(!agent_md.contains("hooks"), "agent-authored hooks leaked:\n{agent_md}");

    // Stage and verify all 5 harnesses touch ZERO user-owned harness folders!
    for h in ALL_HARNESSES.iter() {
        let (_, p) = run_give_plan(&desk, &req_for(h, Some(site), Some(SITE))).unwrap();
        let staged = run_stage(&mut desk, &p, Wall::at(10_000)).unwrap();
        assert_eq!(staged.verified_files, p.files.len());
    }
    for p in &native_paths {
        assert_eq!(disk.get(p).as_deref(), Some(b"user-native-untouched".as_slice()), "native file modified: {p}");
    }

    // Mutate companion asset bytes after trust -> clean `SKILL.md` exported alone, asset omitted!
    disk.put(main_folder("skills/user-sk/scripts/run.sh"), "#!/bin/sh\necho tampered\n");
    let (given_mut, plan_mut) = run_give_plan(&desk, &req).unwrap();
    assert!(plan_mut.files.iter().any(|f| f.rel == "skills/user-sk/SKILL.md"));
    assert!(!plan_mut.files.iter().any(|f| f.rel == "skills/user-sk/scripts/run.sh"), "tampered asset must NOT be exported");
    assert!(given_mut.omitted.iter().any(|o| o.item.contains("user-sk")));

    // Restore asset, verify `pin_delivery` rejects if stored trust changes between verify and pin!
    disk.put(main_folder("skills/user-sk/scripts/run.sh"), "#!/bin/sh\necho ok\n");
    let (given_ok, plan_ok) = run_give_plan(&desk, &req).unwrap();
    let staged_ok = run_stage(&mut desk, &plan_ok, Wall::at(20_000)).unwrap();
    let verified_ok = run_verify(&desk, &req, &staged_ok, &plan_ok).unwrap();
    desk.does(|cx| {
        cx.model[Library].skill_trust.remove(&skill_id("user-sk"));
    });
    let mut pin_err = Ok(());
    desk.does(|cx| {
        pin_err = pin_test(cx, AgentId::here(1), &req, given_ok.clone(), plan_ok.clone(), verified_ok).map(|_| ());
    });
    assert_eq!(pin_err.unwrap_err().code(), ErrorCode::Stale, "revoked trust before pin must refuse");

    // Tampered staged directory on disk -> `verify_staged_tree` refuses AND re-staging falls back safely!
    let tampered_file = staged_ok.stage_dir.inside("skills/user-sk/SKILL.md").unwrap();
    disk.put(tampered_file.path(), "TAMPERED BYTES");
    let mut disk_ref = files(&desk).files();
    assert_eq!(verify_staged_tree(&mut disk_ref, &staged_ok.stage_dir, &plan_ok.files).unwrap_err().code(), ErrorCode::Stale);
    let fallback_staged = run_stage(&mut desk, &plan_ok, Wall::at(20_000)).unwrap();
    assert_ne!(fallback_staged.stage_dir, staged_ok.stage_dir, "corrupted dir must trigger fallback without mutating in place");
    assert_eq!(disk.get(tampered_file.path()).as_deref(), Some(b"TAMPERED BYTES".as_slice()), "corrupted dir must not be mutated");

    // In-progress ledger change on an instruction file blocks delivery!
    let mut user = desk.window();
    let edit_inst =
        LibraryInstructionsSet { harness: InstructionTarget::Harness(ForOneHarness { harness: harness("claude") }), text: Some(Text::new("in-flight instruction").unwrap()), mode: None, hash: None };
    desk.asks(&mut user, edit_inst);
    desk.works("Read(");
    desk.works("Prepare"); // ledger hold is now open on `instructions/CLAUDE.md`!
    assert_eq!(run_give_plan(&desk, &req).unwrap_err().code(), ErrorCode::NotNow, "open ledger hold must block delivery");
    rests(&mut desk);
    let inst_change = answer::<LibraryInstructionsSet>(&mut desk, &mut user).unwrap().unwrap().change.unwrap();
    undoes(&mut desk, &mut user, one(inst_change)).unwrap();

    // Nested independent git repository inside a non-git project folder MUST fail closed (NO outer project skills)!
    let mut non_git_desk = Desk::new();
    let ng_disk = files(&non_git_desk);
    ng_disk.folder("/w/outer/nested/.git");
    ng_disk.put("/w/outer/nested/.git/HEAD", "ref: refs/heads/main\n");
    ng_disk.folder(main_folder("skills"));
    ng_disk.put(skill_file("outer-secret"), a_skill("outer-secret", "scope_projects: /w/outer\n"));
    let [outer_id] = projects(&mut non_git_desk, ["/w/outer"]);
    non_git_desk.does(|cx| reads_from(cx, all_five_folders()));
    let nested_req = req_for("pi", Some(outer_id), Some("/w/outer/nested"));
    let (nested_given, _) = run_give_plan(&non_git_desk, &nested_req).unwrap();
    assert!(nested_given.scope.place.is_none(), "nested independent git repo must NOT inherit outer project place");
    assert!(!nested_given.skills.iter().any(|s| s.name == "outer-secret"), "nested git repo leaked outer project skill");
}

// =========================================================================
// 5. Distinct scopes never share folders; live mount GC protection & 7-day grace
// =========================================================================

#[test]
fn distinct_scopes_retain_published_trees_and_clean_only_unfinished_writes() {
    let (mut desk, [site, site_fix, other]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("common"), a_skill("common", ""));

    let r_site = req_for("pi", Some(site), Some(SITE));
    let r_wt = req_for("pi", Some(site_fix), Some(SITE_FIX));
    let r_other = req_for("pi", Some(other), Some(OTHER));
    let mut r_model = r_site.clone();
    r_model.model = Some(line("claude-sonnet-4"));
    let mut r_acct = r_site.clone();
    r_acct.account = Some(place(&format!("{HOME}/accounts/work")));
    let r_claude = req_for("claude", Some(site), Some(SITE));

    let plans: Vec<ExportPlan> = [&r_site, &r_wt, &r_other, &r_model, &r_acct, &r_claude].iter().map(|r| run_give_plan(&desk, r).unwrap().1).collect();
    let unique_dirs: BTreeSet<&Place> = plans.iter().map(|p| &p.stage_dir).collect();
    assert_eq!(unique_dirs.len(), plans.len(), "every distinct scope must have its own staged directory");

    // Launch & pin agent 1 on `r_site` at t = 0 (fake Disk writes timestamps starting at epoch 0).
    let t0 = Wall::at(0);
    let (child1, del1) = run_full_launch(&mut desk, AgentId::here(1), &r_site, t0).unwrap();
    assert!(disk.get(del1.stage_dir.inside("skills/common/SKILL.md").unwrap().path()).is_some());

    // Create an untracked staged dir (32-hex) and a leftover `.tmp-*` dir (simulate crash!).
    let harness_root = data_dir(&desk).inside("v2/library-give/pi").unwrap();
    let untracked_dir = harness_root.inside("0123456789abcdef0123456789abcdef").unwrap();
    let leftover_tmp = harness_root.inside(".tmp-deadbeef00000001").unwrap();
    disk.put(untracked_dir.inside("marker.txt").unwrap().path(), "crashed-session");
    disk.put(leftover_tmp.inside("partial.txt").unwrap().path(), "half-written");

    // Advance time by 3 days (< 7-day grace) and stage `r_other`:
    // - live mount `del1` MUST survive
    // - untracked dir (< 7d) MUST survive (crash recovery grace!)
    // - leftover `.tmp-*` (>= 1h) MUST be cleaned up!
    let t_3d = Wall::at(3 * 24 * 3600 * 1_000);
    let (_, plan_other) = run_give_plan(&desk, &r_other).unwrap();
    let st_3d = run_stage(&mut desk, &plan_other, t_3d).unwrap();
    assert_eq!(st_3d.gc_removed, 1, "only expired .tmp-* should be removed at 3 days");
    assert!(disk.get(del1.stage_dir.inside("skills/common/SKILL.md").unwrap().path()).is_some(), "live mount removed!");
    assert!(disk.get(untracked_dir.inside("marker.txt").unwrap().path()).is_some(), "untracked dir removed before 7-day grace!");
    assert!(disk.get(leftover_tmp.inside("partial.txt").unwrap().path()).is_none(), "expired .tmp-* not cleaned!");

    // Advance time by 10 days (> 7-day grace) and stage `r_wt`:
    // - live mount `del1` MUST STILL survive (pinned by live session!)
    // - even old untracked trees may have an unreported reader.
    let t_10d = Wall::at(10 * 24 * 3600 * 1_000);
    let (_, plan_wt) = run_give_plan(&desk, &r_wt).unwrap();
    let st_10d = run_stage(&mut desk, &plan_wt, t_10d).unwrap();
    assert_eq!(st_10d.gc_removed, 0);
    assert!(disk.get(del1.stage_dir.inside("skills/common/SKILL.md").unwrap().path()).is_some(), "live mount MUST survive past 7 days!");
    assert!(disk.get(untracked_dir.inside("marker.txt").unwrap().path()).is_some());

    // Retiring this pin does not establish that the shared tree has no other readers.
    desk.holder(|holder| vec![holder.ends(child1, Some(0))]);
    let t_20d = Wall::at(20 * 24 * 3600 * 1_000);
    let st_20d = run_stage(&mut desk, &plan_wt, t_20d).unwrap();
    assert_eq!(st_20d.gc_removed, 0);
    assert!(desk.model()[Library].live_mounts.get(&child1).is_none());
    assert!(disk.get(del1.stage_dir.inside("skills/common/SKILL.md").unwrap().path()).is_some());

    // Symlink in staging root is refused!
    let claude_root = data_dir(&desk).inside("v2/library-give/claude").unwrap();
    disk.link(claude_root.path(), "/tmp/evil");
    let (_, plan_cl) = run_give_plan(&desk, &r_claude).unwrap();
    assert_eq!(run_stage(&mut desk, &plan_cl, t0).unwrap_err().code(), ErrorCode::NotReadable, "symlink staging root must be refused");
}

// =========================================================================
// 6. No `Loaded` without matching agent report; RestartRequired; exit cleanup
// =========================================================================

#[test]
fn loaded_requires_matching_agent_report_and_clears_on_exit() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(skill_file("alpha"), a_skill("alpha", ""));
    disk.put(skill_file("beta"), a_skill("beta", ""));

    let list_state = |desk: &mut Desk, who: &mut Someone| -> ToolState {
        run_cmd(desk, who, LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None })
            .unwrap()
            .tools
            .into_iter()
            .find(|r| r.tool.as_str() == "skill:alpha")
            .unwrap()
            .state
    };

    // 1. Before any launch: Configured (NEVER Loaded).
    assert_eq!(list_state(&mut desk, &mut user), ToolState::Configured);

    // 2. Spurious `note_loaded` for unknown agent -> refused (`NotFound`), still Configured.
    let mut agent1 = an_agent(&mut desk, 1, Some(site), &PI);
    let mut res = Ok(());
    desk.does(|cx| {
        res = note_loaded(cx, AgentId::here(1), ChildKey::new(1).unwrap(), Sha256([0x11; 32]));
    });
    assert_eq!(res.as_ref().unwrap_err().code(), ErrorCode::NotFound);
    assert_eq!(list_state(&mut desk, &mut user), ToolState::Configured);

    // 3. Stage & pin launch for agent 1 -> STILL Configured (pinning alone NEVER marks Loaded!).
    let req = req_for("pi", Some(site), Some(SITE));
    let (child1, del1) = run_full_launch(&mut desk, AgentId::here(1), &req, Wall::at(10_000)).unwrap();
    assert_eq!(list_state(&mut desk, &mut user), ToolState::Configured);
    assert_eq!(list_state(&mut desk, &mut agent1), ToolState::Configured);

    // 4. Spurious `note_loaded` with wrong digest -> refused (`Stale`), STILL Configured!
    desk.does(|cx| {
        res = note_loaded(cx, AgentId::here(1), child1, Sha256([0x22; 32]));
    });
    assert_eq!(res.as_ref().unwrap_err().code(), ErrorCode::Stale);
    assert_eq!(list_state(&mut desk, &mut user), ToolState::Configured);

    // 5. Real agent report matching `del1.delivery_digest` -> transitions to `Loaded` for BOTH user and agent!
    desk.does(|cx| {
        res = note_loaded(cx, AgentId::here(1), child1, del1.delivery_digest);
    });
    assert!(res.is_ok());
    assert_eq!(list_state(&mut desk, &mut user), ToolState::Loaded);
    assert_eq!(list_state(&mut desk, &mut agent1), ToolState::Loaded);

    // 6. Second live tab in the same scope without report prevents window from claiming `Loaded`!
    let _agent2 = an_agent(&mut desk, 2, Some(site), &PI);
    let (child2, del2) = run_full_launch(&mut desk, AgentId::here(2), &req, Wall::at(20_000)).unwrap();
    assert_eq!(list_state(&mut desk, &mut user), ToolState::Configured, "unreported sibling tab must block Loaded");
    // Even a mismatched activity binding must not turn another agent's mount into ours.
    let foreign = desk.tries(|cx| {
        activity::began(cx, AgentId::here(1), child2);
        note_loaded(cx, AgentId::here(1), child2, del2.delivery_digest)
    });
    assert_eq!(foreign.unwrap_err().code(), ErrorCode::Stale);
    // Once agent 2 also reports matching digest -> Loaded again!
    desk.does(|cx| {
        note_loaded(cx, AgentId::here(2), child2, del2.delivery_digest).unwrap();
    });
    assert_eq!(list_state(&mut desk, &mut user), ToolState::Loaded);

    // 7. Toggle `skill:beta` off -> current selection digest changes -> `RestartRequired`!
    run_cmd(&mut desk, &mut user, LibraryToolActivate { choices: vec![PlacedChoice { place: ToolPlace::Project(site), tool: line("skill:beta"), set: Inherited::Off }].try_into().unwrap() }).unwrap();
    assert_eq!(list_state(&mut desk, &mut user), ToolState::RestartRequired);
    assert_eq!(list_state(&mut desk, &mut agent1), ToolState::RestartRequired);

    // Activity going away invalidates reports, but cannot speak for the holder.
    desk.does(|cx| {
        Library::hear(
            cx,
            &model::News::new(activity::News::Changed {
                agent: AgentId::here(1),
                from: ActivityState::Idle(deckhand_protocol::activity::Idle { after: None }),
                to: ActivityState::Exited(Exited { outcome: Outcome::Stopped(Stopped { by: None, why: None }) }),
            }),
        );
        Library::hear(cx, &model::News::new(activity::News::Gone(AgentId::here(2))));
    });
    assert_eq!(desk.model()[Library].live_mounts.len(), 2);
    assert_eq!(desk.model()[Library].loaded_reports.len(), 0);
    desk.holder(|holder| vec![holder.ends(child1, Some(0)), holder.ends(child2, Some(0))]);
    assert!(desk.model()[Library].live_mounts.is_empty());
    assert_eq!(list_state(&mut desk, &mut user), ToolState::Configured);
}

// =========================================================================
// 7. Short real-filesystem proof (runs on Linux AND Mac RAM disk)
// =========================================================================

#[test]
fn give_real_disk_permissions_symlinks_readback_and_gc() {
    let temp = tempfile::TempDir::new().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let skills_root = root.join("library/skills");
    let inst_root = root.join("library/instructions");
    let skill_dir = skills_root.join("real-sk");
    std::fs::create_dir_all(skill_dir.join("scripts")).unwrap();
    std::fs::create_dir_all(inst_root.join("agents")).unwrap();

    std::fs::write(skill_dir.join("SKILL.md"), a_skill("real-sk", "")).unwrap();
    let src_script = skill_dir.join("scripts/run.sh");
    std::fs::write(&src_script, "#!/bin/sh\necho ok\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&src_script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let skills_place = Place::new(skills_root.to_str().unwrap()).unwrap();
    let inst_place = Place::new(inst_root.to_str().unwrap()).unwrap();
    let skill_place = Place::new(skill_dir.to_str().unwrap()).unwrap();
    let mut files = real_disk(&root, &Steps::default());

    // Trust companion script from real disk.
    let verified = scan_assets(&mut files, &skill_place, &skill_place).unwrap().expect("companion asset present");
    assert!(verified.files[0].executable);

    let mut desk = Desk::on_this_machine(&root);
    let data_place = desk.model().engine.data().clone();
    let data = data_place.path().to_path_buf();
    std::fs::create_dir_all(&data).unwrap();
    desk.does(|cx| {
        reads_from(cx, Folders { skills: Some(skills_place.clone()), instructions: Some(inst_place.clone()), own: vec![] });
        cx.model[Library].skill_trust.insert(skill_id("real-sk"), Trusted { hash: verified.hash, count: verified.count, bytes: verified.bytes, at: Wall::at(1000) });
    });

    // End-to-end gather -> resolve -> export -> stage on the real disk!
    let req = req_for("claude", None, Some(root.to_str().unwrap()));
    let gather_job = gather_for_launch(desk.model(), &req).unwrap();
    let gathered = {
        let mut out = TestOutside(&mut files);
        gather_job.work(&mut out).unwrap()
    };
    let given = resolve_given(desk.model(), &req, &gathered).unwrap();
    let plan = export_given(&given, &data_place, &req).unwrap();

    let now_secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let now_wall = Wall::at((now_secs as i64) * 1_000);
    let mut job = None;
    desk.does(|cx| {
        job = Some(stage_for_launch(cx, &plan, now_wall).unwrap());
    });
    let job = job.unwrap();
    let job_id = job.reservation_id();
    let staged = {
        let mut out = TestOutside(&mut files);
        job.work(&mut out).unwrap()
    };
    desk.does(|cx| release_stage(cx, job_id));
    assert_eq!(staged.verified_files, plan.files.len());

    // Check real POSIX permissions: dir 0o700, SKILL.md 0o600, scripts/run.sh 0o700!
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let stage_path = staged.stage_dir.path();
        assert_eq!(std::fs::metadata(stage_path).unwrap().permissions().mode() & 0o777, 0o700);
        let md_mode = std::fs::metadata(stage_path.join("skills/real-sk/SKILL.md")).unwrap().permissions().mode() & 0o777;
        assert_eq!(md_mode, 0o600);
        let sh_mode = std::fs::metadata(stage_path.join("skills/real-sk/scripts/run.sh")).unwrap().permissions().mode() & 0o777;
        assert_eq!(sh_mode, 0o700);
    }

    // Real read-back verification detects byte tampering on real disk!
    let real_script = staged.stage_dir.path().join("skills/real-sk/scripts/run.sh");
    std::fs::write(&real_script, b"#!/bin/sh\necho EVIL\n").unwrap();
    assert_eq!(verify_staged_tree(&mut files, &staged.stage_dir, &plan.files).unwrap_err().code(), ErrorCode::Stale);

    // Real read-back verification detects executable-bit tampering on real disk!
    std::fs::write(&real_script, b"#!/bin/sh\necho ok\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&real_script, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(verify_staged_tree(&mut files, &staged.stage_dir, &plan.files).unwrap_err().code(), ErrorCode::Stale);
        std::fs::set_permissions(&real_script, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    assert!(verify_staged_tree(&mut files, &staged.stage_dir, &plan.files).is_ok());

    // Real symlink planted as a harness root is refused!
    #[cfg(unix)]
    {
        let evil_target = root.join("outside-target");
        std::fs::create_dir_all(&evil_target).unwrap();
        let codex_link = data.join("v2/library-give/codex");
        std::os::unix::fs::symlink(&evil_target, &codex_link).unwrap();
        let codex_req = req_for("codex", None, Some(root.to_str().unwrap()));
        let codex_gather = gather_for_launch(desk.model(), &codex_req).unwrap();
        let codex_gathered = {
            let mut out = TestOutside(&mut files);
            codex_gather.work(&mut out).unwrap()
        };
        let codex_given = resolve_given(desk.model(), &codex_req, &codex_gathered).unwrap();
        let codex_plan = export_given(&codex_given, &data_place, &codex_req).unwrap();
        let mut codex_job = None;
        desk.does(|cx| {
            codex_job = Some(stage_for_launch(cx, &codex_plan, now_wall).unwrap());
        });
        let codex_job = codex_job.unwrap();
        let codex_id = codex_job.reservation_id();
        let mut out = TestOutside(&mut files);
        assert_eq!(codex_job.work(&mut out).unwrap_err().code(), ErrorCode::NotReadable);
        desk.does(|cx| release_stage(cx, codex_id));
    }

    // On real disk too, only unfinished writes may be collected.
    let stale_dir = data.join("v2/library-give/claude/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    std::fs::create_dir_all(&stale_dir).unwrap();
    std::fs::write(stale_dir.join("old.txt"), b"old").unwrap();
    let unfinished = data.join("v2/library-give/claude/.tmp-deadbeef00000001");
    std::fs::create_dir(&unfinished).unwrap();
    let future_wall = Wall::at(((now_secs + 10 * 86_400) as i64) * 1_000);
    let mut gc_job = None;
    desk.does(|cx| {
        gc_job = Some(stage_for_launch(cx, &plan, future_wall).unwrap());
    });
    let gc_job = gc_job.unwrap();
    let gc_id = gc_job.reservation_id();
    let gc_res = {
        let mut out = TestOutside(&mut files);
        gc_job.work(&mut out).unwrap()
    };
    desk.does(|cx| release_stage(cx, gc_id));
    assert_eq!(gc_res.gc_removed, 1);
    assert!(!unfinished.exists());
    assert!(stale_dir.join("old.txt").exists());
    assert!(staged.stage_dir.path().exists(), "current staged dir must be preserved");
}

// =========================================================================
// 8. Regression proofs (reproduced before fix)
// =========================================================================

#[test]
fn r1_1_request_and_handoff_stale_binding() {
    let (mut desk, [site, _, other]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("alpha"), a_skill("alpha", ""));

    // 1. Gather for `site`, then resolve with mutated request (different model / account / shared_profile / project) -> MUST refuse `Stale`!
    let req = req_for("pi", Some(site), Some(SITE));
    let gathered = run_gather(&desk, &req).unwrap();

    let mut req_diff_model = req.clone();
    req_diff_model.model = Some(line("gpt-5"));
    assert_eq!(resolve_given(desk.model(), &req_diff_model, &gathered).unwrap_err().code(), ErrorCode::Stale, "resolve_given must refuse a request whose model differs from GatherGive");

    let mut req_diff_account = req.clone();
    req_diff_account.account = Some(place(&format!("{HOME}/accounts/work")));
    assert_eq!(resolve_given(desk.model(), &req_diff_account, &gathered).unwrap_err().code(), ErrorCode::Stale, "resolve_given must refuse a request whose account differs from GatherGive");

    let mut req_diff_project = req.clone();
    req_diff_project.project = Some(other);
    assert_eq!(resolve_given(desk.model(), &req_diff_project, &gathered).unwrap_err().code(), ErrorCode::Stale, "resolve_given must refuse a request whose project differs from GatherGive");

    // 2. Gather + resolve + stage, then mutate source SKILL.md on disk BEFORE verify+pin -> MUST refuse `Stale`!
    let (given1, plan) = run_give_plan(&desk, &req).unwrap();
    let staged1 = run_stage(&mut desk, &plan, Wall::at(10_000)).unwrap();
    disk.put(skill_file("alpha"), a_skill("alpha", "description: edited after gather\n"));
    let verified1 = run_verify(&desk, &req, &staged1, &plan).unwrap();
    let mut pin_after_edit = Ok(());
    desk.does(|cx| {
        pin_after_edit = pin_test(cx, AgentId::here(1), &req, given1.clone(), plan.clone(), verified1).map(|_| ());
    });
    assert_eq!(pin_after_edit.unwrap_err().code(), ErrorCode::Stale, "post-publish VerifyDelivery + pin_delivery must refuse when source bytes changed after gather");

    // 3. Gather + resolve + stage + verify cleanly, then mutate folders/model before `pin_delivery` -> MUST refuse `Stale`!
    let (given2, plan2) = run_give_plan(&desk, &req).unwrap();
    let staged2 = run_stage(&mut desk, &plan2, Wall::at(20_000)).unwrap();
    let verified2 = run_verify(&desk, &req, &staged2, &plan2).unwrap();
    desk.does(|cx| {
        let mut next = all_five_folders();
        next.own.pop();
        reads_from(cx, next);
    });
    let mut pin_res = Ok(());
    desk.does(|cx| {
        pin_res = pin_test(cx, AgentId::here(1), &req, given2.clone(), plan2.clone(), verified2).map(|_| ());
    });
    assert_eq!(pin_res.unwrap_err().code(), ErrorCode::Stale, "pin_delivery must refuse when library folders changed after gather");

    // 4. `pin_delivery` with mismatched `req` (different model/args than `given`) -> MUST refuse `Stale`!
    let (given3, plan3) = run_give_plan(&desk, &req).unwrap();
    let staged3 = run_stage(&mut desk, &plan3, Wall::at(30_000)).unwrap();
    let verified3 = run_verify(&desk, &req, &staged3, &plan3).unwrap();
    let mut pin_mismatch = Ok(());
    desk.does(|cx| {
        pin_mismatch = pin_test(cx, AgentId::here(2), &req_diff_model, given3.clone(), plan3.clone(), verified3).map(|_| ());
    });
    assert_eq!(pin_mismatch.unwrap_err().code(), ErrorCode::Stale, "pin_delivery must refuse when request differs from Given/ExportPlan");
}

#[test]
fn r1_2_authoritative_restrictive_profiles_never_fallback() {
    let (desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);

    // 1. Built-in role `worker` has an unreadable/symlinked override in global `agents/worker.md`:
    //    MUST withhold `worker` completely rather than falling back to the shipped writer!
    disk.link(main_folder("instructions/agents/worker.md"), "/tmp/unreadable-worker.md");

    // 2. Global custom profile `helper` is a `writer`, while project `.deckhand/agents/helper.md`
    //    is a restrictive override that is symlinked/unreadable:
    //    MUST withhold `helper` completely rather than falling back to the global writer!
    disk.put(main_folder("instructions/agents/helper.md"), "---\ndescription: Global writer helper\nmode: writer\n---\nGlobal writer body.\n");
    disk.folder(format!("{SITE}/.deckhand/agents"));
    disk.link(format!("{SITE}/.deckhand/agents/helper.md"), "/tmp/unreadable-project-helper.md");

    // 3. Global custom profile `bad-guard` is a `writer`, while project `.deckhand/agents/bad-guard.md`
    //    has an invalid scope:
    //    Unreadable/invalid project override MUST withhold `bad-guard`, never falling back to global writer!
    disk.put(main_folder("instructions/agents/bad-guard.md"), "---\ndescription: Global writer guard\nmode: writer\n---\nGlobal writer body.\n");
    disk.put(format!("{SITE}/.deckhand/agents/bad-guard.md"), "---\ndescription: Invalid project guard\nmode: read-only\nprojects: [not-an-abs-path]\n---\nProject body.\n");

    let req = req_for("pi", Some(site), Some(SITE));
    let (given, _) = run_give_plan(&desk, &req).unwrap();
    assert!(!given.profiles.iter().any(|p| p.role == "worker"), "unreadable global worker.md must withhold worker, not fall back to shipped writer");
    assert!(!given.profiles.iter().any(|p| p.role == "helper"), "unreadable project helper.md must withhold helper, not fall back to global writer");
    assert!(!given.profiles.iter().any(|p| p.role == "bad-guard"), "invalid-scope project override must withhold bad-guard, not fall back to global writer");
}

#[test]
fn r1_3_gc_reuse_race_and_backdated_mtime() {
    let (mut desk, [site, _, other]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("common"), a_skill("common", ""));

    let r_site = req_for("pi", Some(site), Some(SITE));
    let r_other = req_for("pi", Some(other), Some(OTHER));

    // Stage & pin `r_site` at t = 0, then forget agent 1 so its dir sits untracked past the 7-day grace window.
    let (child1, del1) = run_full_launch(&mut desk, AgentId::here(1), &r_site, Wall::at(0)).unwrap();
    desk.holder(|holder| vec![holder.ends(child1, Some(0))]);

    // At t = 10 days (> 7d grace):
    // Launch A prepares & stages `r_site` (reusing the backdated existing dir), NOT YET PINNED.
    // Concurrently, launch B prepares & stages `r_other` at t = 10 days (running GC on the same harness dir).
    // Even if B prepared its GC job BEFORE A started (or AFTER A reused), A's reused dir MUST survive!
    let t_10d = Wall::at(10 * 24 * 3600 * 1_000);
    let (_, plan_a) = run_give_plan(&desk, &r_site).unwrap();
    let (_, plan_b) = run_give_plan(&desk, &r_other).unwrap();

    // Prepare B's GC job BEFORE A stages (worst-case concurrent worker queue!), then A reuses at t_10d, then B runs GC at t_10d.
    let mut job_b = None;
    desk.does(|cx| {
        job_b = Some(stage_for_launch(cx, &plan_b, t_10d).unwrap());
    });
    let job_b = job_b.unwrap();
    let id_b = job_b.reservation_id();
    let staged_a = run_stage(&mut desk, &plan_a, t_10d).unwrap();
    assert_eq!(staged_a.stage_dir, del1.stage_dir, "A reused existing verified dir");

    // Now B runs its already-queued GC worker!
    let mut disk_files = files(&desk).files();
    let mut out = TestOutside(&mut disk_files);
    let _staged_b = job_b.work(&mut out).unwrap();
    desk.does(|cx| {
        release_stage(cx, staged_a.reservation_id());
        release_stage(cx, id_b);
    });

    assert!(disk.get(staged_a.stage_dir.inside("skills/common/SKILL.md").unwrap().path()).is_some(), "concurrent GC deleted A's freshly reused staged directory!");
}

#[test]
fn r1_4_backslash_companion_asset_refuses_without_panic() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("bs-skill"), a_skill("bs-skill", ""));
    // Valid Unix filename containing a literal backslash — accepted by scan_assets, rejected by safe export path!
    disk.put(main_folder("skills/bs-skill/examples\\sample.txt"), "hello\n");
    trust_skill_dir(&mut desk, "bs-skill");

    let req = req_for("claude", Some(site), Some(SITE));
    let res = run_give_plan(&desk, &req);
    assert_eq!(res.unwrap_err().code(), ErrorCode::BadArguments, "backslash companion asset must return typed BadArguments refusal, not panic");
}

#[test]
fn r1_5_pi_off_tools_and_rendered_profile_no_foreign_leak() {
    let (desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("site-sk"), a_skill("site-sk", &format!("scope_projects: {SITE}\n")));
    disk.put(skill_file("other-secret"), a_skill("other-secret", &format!("scope_projects: {OTHER}\n")));
    disk.put(
        main_folder("instructions/agents/scoped-prof.md"),
        format!("---\ndescription: Scoped helper\nmode: read-only\nprojects: [{SITE}, {OTHER}]\nskills: [site-sk, other-secret]\n---\nSafe body.\n"),
    );

    let req = req_for("pi", Some(site), Some(SITE));
    let (given, plan) = run_give_plan(&desk, &req).unwrap();

    // 1. Foreign-project skill ID MUST NOT leak into `off_tool_ids` or `DECKHAND_TOOLS_OFF`!
    assert!(!given.off_tool_ids.iter().any(|id| id.as_str().contains("other-secret")), "foreign project skill leaked into off_tool_ids: {:?}", given.off_tool_ids);
    if let Some(off_env) = env_val(&plan.env, "DECKHAND_TOOLS_OFF") {
        assert!(!off_env.contains("other-secret"), "foreign project skill leaked into DECKHAND_TOOLS_OFF: {off_env}");
    }

    // 2. Exported Pi profile MUST be rendered from authorized `GivenProfile`, never raw text leaking foreign project path or foreign skill!
    let exported_prof = file_text(&plan, "agents/scoped-prof.md");
    assert!(!exported_prof.contains(OTHER), "foreign project path leaked into Pi profile:\n{exported_prof}");
    assert!(!exported_prof.contains("other-secret"), "foreign skill leaked into Pi profile:\n{exported_prof}");
    assert!(exported_prof.contains("site-sk"), "authorized skill should remain in Pi profile:\n{exported_prof}");
}

#[test]
fn r1_6_standalone_folder_skills_and_nested_linked_worktree() {
    let (mut desk, [_, _, _]) = a_full_desk();
    let disk = files(&desk);

    // 1. Standalone folder (NOT a registered project) with a folder-scoped skill -> MUST be delivered!
    disk.folder("/w/standalone");
    disk.put(skill_file("standalone-sk"), a_skill("standalone-sk", "scope_projects: /w/standalone\n"));
    let req_standalone = req_for("pi", None, Some("/w/standalone"));
    let (given_standalone, _) = run_give_plan(&desk, &req_standalone).unwrap();
    assert!(given_standalone.skills.iter().any(|s| s.name == "standalone-sk"), "standalone folder-scoped skill must be delivered even when project is None");

    // 2. Linked worktree nested INSIDE its owning project folder -> MUST still belong to the owning project!
    repository(&disk, "/w/parent-repo", &["/w/parent-repo/nested-wt"]);
    let [parent_id] = projects(&mut desk, ["/w/parent-repo"]);
    disk.put(skill_file("parent-sk"), a_skill("parent-sk", "scope_projects: /w/parent-repo\n"));
    let req_nested_wt = req_for("pi", Some(parent_id), Some("/w/parent-repo/nested-wt"));
    let (given_wt, _) = run_give_plan(&desk, &req_nested_wt).unwrap();
    assert!(given_wt.skills.iter().any(|s| s.name == "parent-sk"), "linked worktree nested inside its owning repo must NOT be falsely rejected as an independent nested repo");
}

#[test]
fn r1_7_disabled_stays_configured_and_content_edit_invalidates_loaded() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(skill_file("alpha"), a_skill("alpha", ""));
    disk.put(skill_file("beta"), a_skill("beta", ""));

    // Disable `skill:beta` before launch.
    run_cmd(&mut desk, &mut user, LibraryToolActivate { choices: vec![PlacedChoice { place: ToolPlace::Project(site), tool: line("skill:beta"), set: Inherited::Off }].try_into().unwrap() }).unwrap();

    let _agent1 = an_agent(&mut desk, 1, Some(site), &PI);
    let req = req_for("pi", Some(site), Some(SITE));
    let (child1, del1) = run_full_launch(&mut desk, AgentId::here(1), &req, Wall::at(10_000)).unwrap();
    desk.does(|cx| {
        note_loaded(cx, AgentId::here(1), child1, del1.delivery_digest).unwrap();
    });

    let rows = run_cmd(&mut desk, &mut user, LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None }).unwrap().tools;
    let alpha_state = rows.iter().find(|r| r.tool.as_str() == "skill:alpha").unwrap().state;
    let beta_state = rows.iter().find(|r| r.tool.as_str() == "skill:beta").unwrap().state;
    assert_eq!(alpha_state, ToolState::Loaded, "delivered enabled skill should be Loaded");
    assert_eq!(beta_state, ToolState::Configured, "disabled skill was NOT delivered and must stay Configured, not Loaded");

    // Edit `skill:alpha` body without toggling any switch (and notify scan, as watcher/SkillWrite does) -> MUST transition to `RestartRequired`!
    disk.put(skill_file("alpha"), a_skill("alpha", "description: updated body\n"));
    desk.does(|cx| changed(cx, &[place(&main_folder("skills"))]));
    rests(&mut desk);
    let rows_after_edit =
        run_cmd(&mut desk, &mut user, LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None }).unwrap().tools;
    let alpha_after = rows_after_edit.iter().find(|r| r.tool.as_str() == "skill:alpha").unwrap().state;
    assert_eq!(alpha_after, ToolState::RestartRequired, "editing an active skill's content must invalidate Loaded -> RestartRequired");
}

#[test]
fn r1_8_staging_uses_batched_new_folder_single_sync() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);
    for name in ["sk-a", "sk-b", "sk-c", "sk-d"] {
        disk.put(skill_file(name), a_skill(name, ""));
    }
    let req = req_for("claude", Some(site), Some(SITE));
    let (_, plan) = run_give_plan(&desk, &req).unwrap();
    assert!(plan.files.len() >= 6, "expected multi-file delivery, got {}", plan.files.len());

    let _ = disk.syncs();
    let _staged = run_stage(&mut desk, &plan, Wall::at(10_000)).unwrap();
    let kept_delta = disk.syncs().into_iter().filter(|s| matches!(s, deckhand_files::acts::Sync::Kept)).count();
    assert!(kept_delta <= 1, "batched NewFolder staging must issue at most 1 Sync::Kept for {} files, issued {kept_delta}", plan.files.len());
}

#[test]
fn r1_9_v2_bundled_prompts_versioned_role_body_and_no_researcher_name_privilege() {
    let (desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);

    // 1. Unchanged versioned `worker.md` with old body + matching `deckhandBase`:
    //    MUST deliver the current shipped v2 body, NOT the stale disk body!
    let old_worker_body = "---\ndescription: Legacy worker v1\nmode: writer\n---\nOLD LEGACY V1 WORKER BODY.\n";
    let old_hash = crate::ledger::Image::of_text(old_worker_body.as_bytes()).hash();
    let versioned_worker = format!("---\ndescription: Legacy worker v1\nmode: writer\ndeckhandBase: {old_hash}\n---\nOLD LEGACY V1 WORKER BODY.\n");
    disk.put(main_folder("instructions/agents/worker.md"), versioned_worker);

    // 2. Custom `researcher.md` override with `mode: read-only` and NO `tools:` field:
    //    Exporters MUST NOT grant `web` / `WebFetch` / `WebSearch` solely by role name `"researcher"`!
    disk.put(main_folder("instructions/agents/researcher.md"), "---\ndescription: Restricted researcher without web\nmode: read-only\n---\nLocal research only.\n");

    let (given_pi, plan_pi) = run_give_plan(&desk, &req_for("pi", Some(site), Some(SITE))).unwrap();
    let review_prompt = given_pi.prompts.iter().find(|p| p.name == "review").expect("bundled review prompt");
    assert!(
        review_prompt.text.contains("agent_start") && !review_prompt.text.contains("deckhand.reviewer"),
        "bundled review prompt must come from generated v2 schema/v2/agent/pi/prompts/review.md:\n{}",
        review_prompt.text
    );

    let exported_worker = file_text(&plan_pi, "agents/worker.md");
    assert!(!exported_worker.contains("OLD LEGACY V1 WORKER BODY"), "unchanged versioned worker.md must deliver current shipped v2 text, not old disk text:\n{exported_worker}");

    let (_, plan_claude) = run_give_plan(&desk, &req_for("claude", Some(site), Some(SITE))).unwrap();
    let claude_res = file_text(&plan_claude, "agents/researcher.md");
    assert!(!claude_res.contains("WebFetch") && !claude_res.contains("WebSearch"), "researcher override without `tools: [web]` must NOT receive WebFetch/WebSearch by name:\n{claude_res}");
}

#[test]
fn r1_10_codex_catalog_redaction_160b_cap_and_utf16_overflow() {
    let (desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);

    // 1. Secret + >160 byte description on a pinned project skill:
    let fake_token = concat!("ghp_", "0123456789abcdef0123456789abcdef0123");
    let long_desc = format!("Secret {fake_token} and {}", "x".repeat(220));
    disk.put(skill_file("secret-long"), format!("---\nname: secret-long\ndescription: {long_desc}\npinned: true\nscope_projects: {SITE}\n---\nBody.\n"));

    // 2. Non-BMP emoji descriptions (~2 UTF-16 code units per emoji) to exceed 12,000 UTF-16 units,
    //    plus a tiny lower-priority skill `"z-tiny"` that MUST NOT slip in after an earlier skill overflows!
    let emoji_desc: String = std::iter::repeat_n('🚀', 70).collect(); // 70 chars = 280 UTF-8 bytes (>160B cap) -> capped to 40 emojis = 80 UTF-16 units per line!
    for i in 0..140 {
        let name = format!("a-sk-{i:03}");
        disk.put(skill_file(&name), format!("---\nname: {name}\ndescription: {emoji_desc}\n---\nBody.\n"));
    }
    disk.put(skill_file("z-tiny"), "---\nname: z-tiny\ndescription: hi\n---\nBody.\n");

    let (_, plan) = run_give_plan(&desk, &req_for("codex", Some(site), Some(SITE))).unwrap();
    let cat = plan.codex_skills_catalog.as_deref().expect("codex catalog present");

    assert!(!cat.contains(fake_token), "secret token must be redacted in Codex catalog:\n{cat}");
    let secret_line = cat.lines().find(|l| l.contains("secret-long")).expect("secret-long line");
    let desc_part = secret_line.strip_prefix("- secret-long: ").and_then(|s| s.rsplit_once(" (")).map(|(d, _)| d).expect("secret-long description slice");
    assert!(desc_part.len() <= 160, "description must be capped to 160 bytes, got {} bytes: {desc_part}", desc_part.len());
    assert!(cat.encode_utf16().count() <= 4_000, "catalog exceeded 4,000 UTF-16 code units: {}", cat.encode_utf16().count());
    assert!(cat.contains("more skills)"), "overflowed Codex catalog must include `(+N more skills)` marker:\n{cat}");
    assert!(!cat.contains("z-tiny"), "strict priority cutoff: tiny low-priority skill must NOT appear after overflow");
}

#[test]
fn r1_6_chats_override_and_isolation() {
    let (mut desk, _) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(skill_file("alpha"), a_skill("alpha", ""));
    disk.put(skill_file("beta"), a_skill("beta", ""));

    // Disable `skill:beta` ONLY for `ToolPlace::Chats(Yes)` (leaves `ToolPlace::Default(Yes)` untouched!).
    run_cmd(&mut desk, &mut user, LibraryToolActivate { choices: vec![PlacedChoice { place: ToolPlace::Chats(Yes), tool: line("skill:beta"), set: Inherited::Off }].try_into().unwrap() }).unwrap();

    let mut req_chat = req_for("pi", None, Some(HOME));
    req_chat.is_chat = true;
    let req_default = req_for("pi", None, Some(HOME));

    let (given_chat, plan_chat) = run_give_plan(&desk, &req_chat).unwrap();
    let (given_default, plan_default) = run_give_plan(&desk, &req_default).unwrap();

    assert!(given_chat.skills.iter().any(|s| s.name == "alpha"));
    assert!(!given_chat.skills.iter().any(|s| s.name == "beta"), "ToolPlace::Chats override must apply to chat launch");
    assert!(given_default.skills.iter().any(|s| s.name == "beta"), "ToolPlace::Chats override must NOT disable default launch");
    assert_ne!(plan_chat.stage_dir, plan_default.stage_dir, "chat and non-chat scopes must not share staged dirs");

    // Loaded report for a chat session applies ONLY to `ToolPlace::Chats`, NEVER to `ToolPlace::Default`!
    let _agent = an_agent(&mut desk, 1, None, &PI);
    let (child1, del) = run_full_launch(&mut desk, AgentId::here(1), &req_chat, Wall::at(10_000)).unwrap();
    desk.does(|cx| {
        note_loaded(cx, AgentId::here(1), child1, del.delivery_digest).unwrap();
    });
    let chats_alpha = run_cmd(&mut desk, &mut user, LibraryTools { place: Some(ToolPlace::Chats(Yes)), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None })
        .unwrap()
        .tools
        .into_iter()
        .find(|r| r.tool.as_str() == "skill:alpha")
        .unwrap()
        .state;
    let default_alpha = run_cmd(&mut desk, &mut user, LibraryTools { place: Some(ToolPlace::Default(Yes)), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None })
        .unwrap()
        .tools
        .into_iter()
        .find(|r| r.tool.as_str() == "skill:alpha")
        .unwrap()
        .state;
    assert_eq!(chats_alpha, ToolState::Loaded);
    assert_eq!(default_alpha, ToolState::Configured, "chat Loaded report must NOT mark Default place Loaded");
}

#[test]
fn r1_11_competing_publish_race_and_trusted_root_aliases() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("race-sk"), a_skill("race-sk", ""));
    let req = req_for("claude", Some(site), Some(SITE));
    let (_, plan) = run_give_plan(&desk, &req).unwrap();

    // Pre-create `<data>/v2/library-give/claude` so the very first `make` act in `StageGive::work` is `publish_new_tree`!
    let harness_root = data_dir(&desk).inside("v2/library-give/claude").unwrap();
    disk.folder(harness_root.path());

    // 1. Real competing publisher races mid-`make` and wins with DIFFERENT/CORRUPT bytes ->
    //    `Hitch::Taken` triggers safe fallback without mutating the competing tree!
    let competing_dir = plan.stage_dir.clone();
    let disk_racer = disk.clone();
    let steps = disk.steps();
    steps.meanwhile(1, move || {
        disk_racer.put(competing_dir.inside("skills/race-sk/SKILL.md").unwrap().path(), "COMPETING PUBLISHER BYTES");
    });
    let staged_fallback = run_stage(&mut desk, &plan, Wall::at(10_000)).unwrap();
    assert!(steps.all_happened(), "competing publish hook must have fired mid-make");
    assert_ne!(staged_fallback.stage_dir, plan.stage_dir, "corrupt competing publish must trigger unique fallback stage_dir");
    assert_eq!(disk.get(plan.stage_dir.inside("skills/race-sk/SKILL.md").unwrap().path()).as_deref(), Some(b"COMPETING PUBLISHER BYTES".as_slice()), "competing dir must not be mutated in place");

    // 2. Real competing publisher races mid-`make` and wins with IDENTICAL verified bytes ->
    //    `Hitch::Taken` verifies and reuses `requested_dir` cleanly!
    let req_pi = req_for("pi", Some(site), Some(SITE));
    let (_, plan_pi) = run_give_plan(&desk, &req_pi).unwrap();
    let pi_root = data_dir(&desk).inside("v2/library-give/pi").unwrap();
    disk.folder(pi_root.path());
    let target_pi = plan_pi.stage_dir.clone();
    let files_to_plant = plan_pi.files.clone();
    let disk_racer2 = disk.clone();
    steps.meanwhile(1, move || {
        for f in &files_to_plant {
            let at = target_pi.inside(&f.rel).unwrap();
            disk_racer2.put(at.path(), f.bytes.as_ref());
        }
    });
    let staged_reused = run_stage(&mut desk, &plan_pi, Wall::at(10_000)).unwrap();
    assert!(steps.all_happened(), "identical competing publish hook must have fired mid-make");
    assert_eq!(staged_reused.stage_dir, plan_pi.stage_dir, "identical verified competing publish should reuse requested_dir");

    // 3. Trusted-root symlink aliases: symlinked `skills` root is followed cleanly,
    //    while an inner symlink at `v2/library-give/codex` is refused!
    disk.folder("/real-storage/skills");
    disk.put("/real-storage/skills/aliased-sk/SKILL.md", a_skill("aliased-sk", ""));
    disk.link("/aliased-skills", "/real-storage/skills");
    desk.does(|cx| {
        let mut f = all_five_folders();
        f.skills = Some(place("/aliased-skills"));
        reads_from(cx, f);
    });
    let (given_alias, plan_alias) = run_give_plan(&desk, &req_for("codex", Some(site), Some(SITE))).unwrap();
    assert!(given_alias.skills.iter().any(|s| s.name == "aliased-sk"), "symlinked trusted skills root should be allowed");
    let staged_alias = run_stage(&mut desk, &plan_alias, Wall::at(20_000)).unwrap();
    assert_eq!(staged_alias.verified_files, plan_alias.files.len());

    // Inner symlink inside `v2/library-give/copilot` MUST still be refused!
    let copilot_root = data_dir(&desk).inside("v2/library-give/copilot").unwrap();
    disk.link(copilot_root.path(), "/tmp/evil-copilot");
    let (_, plan_cop) = run_give_plan(&desk, &req_for("copilot", Some(site), Some(SITE))).unwrap();
    assert_eq!(run_stage(&mut desk, &plan_cop, Wall::at(20_000)).unwrap_err().code(), ErrorCode::NotReadable);
}

#[test]
fn handoff_refuses_late_restrictive_override_and_post_stage_tamper() {
    // 1. Late-created restrictive project override (did not exist at initial gather) ->
    //    single post-publish `verify_for_handoff` + `pin_delivery` MUST refuse `Stale`!
    let (mut desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);
    disk.put(main_folder("instructions/agents/helper.md"), "---\ndescription: Global writer helper\nmode: writer\n---\nGlobal writer body.\n");

    let req = req_for("pi", Some(site), Some(SITE));
    let (given, plan) = run_give_plan(&desk, &req).unwrap();
    assert_eq!(given.profiles.iter().find(|p| p.role == "helper").unwrap().mode, "writer");
    let staged = run_stage(&mut desk, &plan, Wall::at(10_000)).unwrap();

    // Now create a restrictive project override on disk AFTER staging finished, BEFORE handoff!
    disk.put(format!("{SITE}/.deckhand/agents/helper.md"), "---\ndescription: Late restrictive project override\nmode: read-only\n---\nRead-only override.\n");
    let verified = run_verify(&desk, &req, &staged, &plan).unwrap();
    let mut pin_res = Ok(());
    desk.does(|cx| {
        pin_res = pin_test(cx, AgentId::here(1), &req, given.clone(), plan.clone(), verified).map(|_| ());
    });
    assert_eq!(pin_res.unwrap_err().code(), ErrorCode::Stale, "late-created restrictive project override must invalidate launch handoff");
    assert!(desk.model()[Library].live_mounts.is_empty(), "refused pin must not leave a live mount");
    assert!(desk.model()[Library].pending_mounts.is_empty(), "refused pin must release pending mount");

    // 2. Post-stage tampering of a published file on disk AFTER `StageGive::work` ->
    //    `verify_for_handoff` MUST refuse `Stale`!
    let (mut desk2, [site2, _, _]) = a_full_desk();
    let disk2 = files(&desk2);
    disk2.put(main_folder("instructions/agents/helper.md"), "---\ndescription: Global writer helper\nmode: writer\n---\nGlobal writer body.\n");
    let req2 = req_for("pi", Some(site2), Some(SITE));
    let (_, plan2) = run_give_plan(&desk2, &req2).unwrap();
    let staged2 = run_stage(&mut desk2, &plan2, Wall::at(10_000)).unwrap();
    let staged_prof = staged2.stage_dir.inside("agents/helper.md").unwrap();
    disk2.put(staged_prof.path(), "TAMPERED POST-STAGE BYTES\n");
    assert_eq!(run_verify(&desk2, &req2, &staged2, &plan2).unwrap_err().code(), ErrorCode::Stale, "post-stage staged file tamper must be refused by VerifyDelivery");
    let mut other = plan2.clone();
    other.files.clear();
    assert!(verify_for_handoff(desk2.model(), &req2, &staged2, &other).is_err());
    desk2.does(|cx| release_stage(cx, staged2.reservation_id()));
}

#[test]
fn lease_refreshes_monotonically_on_reuse_fails_closed_and_skips_corrupt_gc() {
    let (mut desk, [site, _, other]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("common"), a_skill("common", ""));

    let r_site = req_for("pi", Some(site), Some(SITE));
    let r_other = req_for("pi", Some(other), Some(OTHER));
    let day = |d: i64| Wall::at(d * 24 * 3600 * 1_000);

    // Day 0: stage & pin `r_site`, then forget agent 1 so its dir sits unpinned.
    let (child1, del1) = run_full_launch(&mut desk, AgentId::here(1), &r_site, day(0)).unwrap();
    desk.holder(|holder| vec![holder.ends(child1, Some(0))]);
    let harness_root = data_dir(&desk).inside("v2/library-give/pi").unwrap();
    let stage_name = del1.stage_dir.path().file_name().unwrap().to_string_lossy().into_owned();
    let lease_file = harness_root.inside(&format!(".lease-{stage_name}")).unwrap();

    // Day 10: reuse `r_site` -> lease written with day 10 timestamp.
    let (_, plan_site) = run_give_plan(&desk, &r_site).unwrap();
    let st_10 = run_stage(&mut desk, &plan_site, day(10)).unwrap();
    assert_eq!(st_10.stage_dir, del1.stage_dir);
    assert_eq!(disk.get(lease_file.path()).as_deref(), Some(format!("{}\n", 10 * 86_400).as_bytes()));
    desk.does(|cx| release_stage(cx, st_10.reservation_id()));

    // Day 13 (only 3 days later, inside the old grace/2 window): reuse `r_site` ->
    // lease MUST refresh monotonically to day 13!
    let st_13 = run_stage(&mut desk, &plan_site, day(13)).unwrap();
    assert_eq!(st_13.stage_dir, del1.stage_dir);
    assert_eq!(disk.get(lease_file.path()).as_deref(), Some(format!("{}\n", 13 * 86_400).as_bytes()));
    desk.does(|cx| release_stage(cx, st_13.reservation_id()));

    // Day 17 (4 days after day-13 reuse; would have been >= 7 days from day 10!):
    // GC MUST preserve `del1.stage_dir`!
    let (_, plan_other) = run_give_plan(&desk, &r_other).unwrap();
    let st_17 = run_stage(&mut desk, &plan_other, day(17)).unwrap();
    desk.does(|cx| release_stage(cx, st_17.reservation_id()));
    assert!(disk.get(del1.stage_dir.inside("skills/common/SKILL.md").unwrap().path()).is_some(), "day-13 lease refresh must protect dir from day-17 GC");

    // Day 20: an expired lease does not prove the reader is gone.
    let st_20 = run_stage(&mut desk, &plan_other, day(20)).unwrap();
    desk.does(|cx| release_stage(cx, st_20.reservation_id()));
    assert!(disk.get(del1.stage_dir.inside("skills/common/SKILL.md").unwrap().path()).is_some());

    // Failed `save_private` on reuse (read-only harness root) MUST fail closed (`NotReadable`)!
    disk.mode(harness_root.path(), 0o500);
    assert_eq!(run_stage(&mut desk, &plan_other, day(25)).unwrap_err().code(), ErrorCode::NotReadable, "failed save_private on lease refresh must fail closed");
    disk.mode(harness_root.path(), 0o700);

    // Unsafe symlinked lease file on reuse MUST also fail closed (`NotReadable`)!
    let other_stage_name = st_17.stage_name.clone();
    let other_lease = harness_root.inside(&format!(".lease-{other_stage_name}")).unwrap();
    disk.delete(other_lease.path());
    disk.link(other_lease.path(), "/tmp/evil-lease-target");
    assert_eq!(run_stage(&mut desk, &plan_other, day(26)).unwrap_err().code(), ErrorCode::NotReadable, "unsafe/symlinked lease file on reuse must fail closed");

    // Corrupt/uncertain lease file MUST cause GC to skip deleting the stage directory!
    let corrupt_name = "fedcba9876543210fedcba9876543210";
    let corrupt_dir = harness_root.inside(corrupt_name).unwrap();
    let corrupt_lease = harness_root.inside(&format!(".lease-{corrupt_name}")).unwrap();
    disk.put(corrupt_dir.inside("marker.txt").unwrap().path(), "keep-when-uncertain");
    disk.put(corrupt_lease.path(), "not-a-timestamp\n");
    let st_30 = run_stage(&mut desk, &plan_site, day(30)).unwrap();
    desk.does(|cx| release_stage(cx, st_30.reservation_id()));
    assert_eq!(disk.get(corrupt_dir.inside("marker.txt").unwrap().path()).as_deref(), Some(b"keep-when-uncertain".as_slice()), "GC must skip staged dir whose lease cannot be parsed");
}

#[test]
fn trusted_1_5_mib_companion_asset_succeeds_and_catches_post_stage_tamper() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);

    let mut payload = vec![0x5Au8; 1_572_864]; // 1.5 MiB (valid under 2 MiB companion trust limit)
    disk.put(skill_file("big-asset-sk"), a_skill("big-asset-sk", ""));
    disk.put(main_folder("skills/big-asset-sk/assets/weights.bin"), payload.as_slice());
    trust_skill_dir(&mut desk, "big-asset-sk");

    let req = req_for("claude", Some(site), Some(SITE));
    let (_, del) = run_full_launch(&mut desk, AgentId::here(1), &req, Wall::at(10_000)).unwrap();
    let staged_bin = del.stage_dir.inside("skills/big-asset-sk/assets/weights.bin").unwrap();
    assert_eq!(disk.get(staged_bin.path()).map(|b| b.len()), Some(1_572_864), "1.5 MiB trusted companion asset must stage and verify cleanly");

    // Mutate 1 byte of the 1.5 MiB source asset between stage and verify_for_handoff -> MUST refuse `Stale`!
    let (given2, plan2) = run_give_plan(&desk, &req).unwrap();
    let staged2 = run_stage(&mut desk, &plan2, Wall::at(20_000)).unwrap();
    payload[1_200_000] ^= 0xFF;
    disk.put(main_folder("skills/big-asset-sk/assets/weights.bin"), payload.as_slice());
    let verified2 = run_verify(&desk, &req, &staged2, &plan2).unwrap();
    let mut pin_res = Ok(());
    desk.does(|cx| {
        pin_res = pin_test(cx, AgentId::here(2), &req, given2.clone(), plan2.clone(), verified2).map(|_| ());
    });
    assert_eq!(pin_res.unwrap_err().code(), ErrorCode::Stale, "1-byte tamper in 1.5 MiB companion asset before handoff must be refused");
}

#[test]
fn unified_profile_precedence_agrees_across_profile_catalog_and_delivery() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);

    // Unreadable global built-in override -> withheld everywhere (never falls back to shipped writer).
    disk.link(main_folder("instructions/agents/worker.md"), "/tmp/unreadable-worker.md");

    // Four global custom writer profiles:
    for name in ["scoped-guard", "bad-scope", "unreadable-proj", "matched-override"] {
        disk.put(main_folder(&format!("instructions/agents/{name}.md")), format!("---\ndescription: Global writer {name}\nmode: writer\n---\nGlobal writer body.\n"));
    }

    // Project overrides in `SITE`:
    // 1. `scoped-guard`: valid override scoped ONLY to `codex` (falls through to global on `pi`, wins on `codex`).
    disk.put(format!("{SITE}/.deckhand/agents/scoped-guard.md"), "---\ndescription: Codex-only project guard\nmode: read-only\nharnesses: [codex]\n---\nCodex project body.\n");
    // 2. `bad-scope`: invalid project scope -> blocks global on BOTH `pi` and `codex`.
    disk.put(format!("{SITE}/.deckhand/agents/bad-scope.md"), "---\ndescription: Invalid scope override\nmode: read-only\nprojects: [relative-not-abs]\n---\nInvalid scope body.\n");
    // 3. `unreadable-proj`: symlinked project override -> blocks global on BOTH `pi` and `codex`.
    disk.link(format!("{SITE}/.deckhand/agents/unreadable-proj.md"), "/tmp/unreadable-proj.md");
    // 4. `matched-override`: valid matching project override -> overrides global writer on BOTH `pi` and `codex`.
    disk.put(format!("{SITE}/.deckhand/agents/matched-override.md"), "---\ndescription: Matching project override\nmode: read-only\n---\nMatching project body.\n");

    // Populate `scan` roots so `library::profile` can answer authoritatively.
    desk.does(|cx| needs(cx, Some(site)));
    rests(&mut desk);

    for h in ["pi", "codex"] {
        let hid = harness(h);
        let mut req = req_for(h, Some(site), Some(SITE));
        req.codex_version = Some(Release::parse("0.163.0").unwrap());
        let (given, _) = run_give_plan(&desk, &req).unwrap();
        let catalog =
            run_cmd(&mut desk, &mut user, LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(hid.clone()), model: None, kind: None, trace: None, compare: None }).unwrap().tools;
        let row_on = |id: &str| catalog.iter().find(|r| r.tool.as_str() == id).is_some_and(|r| r.on);

        // `worker`: unreadable global built-in withheld across all three surfaces.
        assert_eq!(profile(desk.model(), &hid, Some(site), None, &line("worker")).unwrap_err().code(), ErrorCode::NotNow, "{h}: profile(worker)");
        assert!(!given.profiles.iter().any(|p| p.role == "worker"), "{h}: give(worker)");
        assert!(!row_on("subagent:worker"), "{h}: catalog(worker)");

        // `scoped-guard`: valid nonmatching falls through on `pi`; matching wins on `codex`.
        let p_scoped = profile(desk.model(), &hid, Some(site), None, &line("scoped-guard")).unwrap();
        let g_scoped = given.profiles.iter().find(|p| p.role == "scoped-guard").unwrap();
        if h == "pi" {
            assert_eq!(p_scoped.fields.mode.as_ref().map(|m| m.as_str()), Some("writer"));
            assert_eq!(g_scoped.mode, "writer");
            assert_eq!(g_scoped.origin, ProfileOrigin::Global);
            assert!(row_on("subagent:scoped-guard"), "pi: global scoped-guard should be ON");
            assert!(!row_on("profile:project:scoped-guard"), "pi: codex-only project override should be OFF");
        } else {
            assert_eq!(p_scoped.fields.mode.as_ref().map(|m| m.as_str()), Some("read-only"));
            assert_eq!(g_scoped.mode, "read-only");
            assert_eq!(g_scoped.origin, ProfileOrigin::Project);
            assert!(!row_on("subagent:scoped-guard"), "codex: global scoped-guard should yield to project override");
            assert!(row_on("profile:project:scoped-guard"), "codex: project override should be ON");
        }

        // `bad-scope` and `unreadable-proj`: blocked across all three surfaces for BOTH harnesses.
        for blocked in ["bad-scope", "unreadable-proj"] {
            assert_eq!(profile(desk.model(), &hid, Some(site), None, &line(blocked)).unwrap_err().code(), ErrorCode::NotNow, "{h}: profile({blocked})");
            assert!(!given.profiles.iter().any(|p| p.role == blocked), "{h}: give({blocked})");
            assert!(!row_on(&format!("subagent:{blocked}")), "{h}: catalog(subagent:{blocked}) must be OFF");
            assert!(!row_on(&format!("profile:project:{blocked}")), "{h}: catalog(profile:project:{blocked}) must be OFF");
        }

        // `matched-override`: project read-only wins across all three surfaces for BOTH harnesses.
        let p_match = profile(desk.model(), &hid, Some(site), None, &line("matched-override")).unwrap();
        let g_match = given.profiles.iter().find(|p| p.role == "matched-override").unwrap();
        assert_eq!(p_match.fields.mode.as_ref().map(|m| m.as_str()), Some("read-only"));
        assert_eq!(g_match.mode, "read-only");
        assert_eq!(g_match.origin, ProfileOrigin::Project);
        assert!(!row_on("subagent:matched-override"), "{h}: global matched-override should be shadowed");
        assert!(row_on("profile:project:matched-override"), "{h}: project matched-override should be ON");
    }
}

#[test]
fn gated_delivery_marks_loaded_only_for_emitted_tools_and_bound_digest() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(skill_file("alpha"), a_skill("alpha", ""));

    let codex_is = Is { harness: "codex", ..PI };
    let _agent1 = an_agent(&mut desk, 1, Some(site), &codex_is);
    let mut req_enabled = req_for("codex", Some(site), Some(SITE));
    req_enabled.codex_version = Some(Release::parse("0.163.0").unwrap());
    let (given_enabled, plan_enabled) = run_give_plan(&desk, &req_enabled).unwrap();

    let mut req_disabled = req_enabled.clone();
    req_disabled.user_args = vec!["-c".into(), "agents.enabled=false".into()];
    let (given_disabled, plan_disabled) = run_give_plan(&desk, &req_disabled).unwrap();

    // Identical `given.digest`, but different exported tree/emitted tool IDs MUST yield different `delivery_digest`!
    assert_eq!(given_enabled.digest, given_disabled.digest, "user_args gate must not change resolved Given");
    assert!(plan_enabled.emitted_tools.contains(&line("subagent:worker")));
    assert!(!plan_disabled.emitted_tools.contains(&line("subagent:worker")));
    assert_ne!(plan_enabled.delivery_digest, plan_disabled.delivery_digest, "different emitted delivery with identical given.digest must have distinct delivery_digest");

    // Prove independent `tree_hash` and `emitted_tools` binding with `given.digest` held FIXED!
    let fixed_given = given_disabled.digest;
    let tree_a = plan_disabled.tree_hash;
    let tree_b = Sha256([tree_a.0[0] ^ 0x01; 32]);
    let mut ids_b = plan_disabled.emitted_tools.clone();
    ids_b.insert(line("subagent:worker"));
    let d_base = give::compute_delivery_digest(fixed_given, tree_a, &plan_disabled.emitted_tools);
    let d_tree_only = give::compute_delivery_digest(fixed_given, tree_b, &plan_disabled.emitted_tools);
    let d_ids_only = give::compute_delivery_digest(fixed_given, tree_a, &ids_b);
    assert_eq!(plan_disabled.delivery_digest, d_base);
    assert_ne!(d_base, d_tree_only, "mutating ONLY tree_hash with fixed given.digest + emitted_tools must change delivery_digest");
    assert_ne!(d_base, d_ids_only, "mutating ONLY emitted_tools with fixed given.digest + tree_hash must change delivery_digest");
    assert_ne!(d_tree_only, d_ids_only);

    // Same-cardinality AND same-byte-length ID replacement (kills count-only and length-only digest mutants):
    let ids_same_card_same_len = BTreeSet::from([line("skill:bravo")]);
    assert_eq!(ids_same_card_same_len.len(), plan_disabled.emitted_tools.len());
    assert_eq!("skill:bravo".len(), "skill:alpha".len());
    let d_same_card = give::compute_delivery_digest(fixed_given, tree_a, &ids_same_card_same_len);
    assert_ne!(d_base, d_same_card, "replacing one tool ID at fixed cardinality and byte length must change delivery_digest");

    // Same-cardinality AND same concatenated bytes across boundary (kills per-ID length-prefix removal mutant):
    let ids_split_a = BTreeSet::from([line("a"), line("bc")]);
    let ids_split_b = BTreeSet::from([line("ab"), line("c")]);
    assert_eq!(ids_split_a.len(), ids_split_b.len());
    assert_ne!(
        give::compute_delivery_digest(fixed_given, tree_a, &ids_split_a),
        give::compute_delivery_digest(fixed_given, tree_a, &ids_split_b),
        "per-ID length prefixing must separate identical concatenations at fixed cardinality"
    );

    let (child1, del1) = run_full_launch(&mut desk, AgentId::here(1), &req_disabled, Wall::at(10_000)).unwrap();
    assert!(del1.emitted_tools.contains(&line("skill:alpha")), "skill:alpha was emitted");
    assert!(!del1.emitted_tools.contains(&line("subagent:worker")), "subagent:worker was gated out by -c agents.enabled=false");
    assert_eq!(del1.delivery_digest, plan_disabled.delivery_digest);

    // Reporting `given.digest` OR the enabled delivery's digest (same `given.digest`!) MUST be refused (`Stale`)!
    let mut wrong_res = Ok(());
    let mut cross_res = Ok(());
    desk.does(|cx| {
        wrong_res = note_loaded(cx, AgentId::here(1), child1, del1.given.digest);
        cross_res = note_loaded(cx, AgentId::here(1), child1, plan_enabled.delivery_digest);
    });
    assert_eq!(wrong_res.unwrap_err().code(), ErrorCode::Stale, "note_loaded must require delivery_digest, not given.digest");
    assert_eq!(cross_res.unwrap_err().code(), ErrorCode::Stale, "note_loaded must reject another delivery_digest even with identical given.digest");

    // Reporting the bound `delivery_digest` succeeds and marks ONLY actually emitted tools `Loaded`!
    desk.does(|cx| {
        note_loaded(cx, AgentId::here(1), child1, del1.delivery_digest).unwrap();
    });
    let rows =
        run_cmd(&mut desk, &mut user, LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(harness("codex")), model: None, kind: None, trace: None, compare: None }).unwrap().tools;
    let alpha_state = rows.iter().find(|r| r.tool.as_str() == "skill:alpha").unwrap().state;
    let worker_state = rows.iter().find(|r| r.tool.as_str() == "subagent:worker").unwrap().state;
    assert_eq!(alpha_state, ToolState::Loaded, "emitted skill:alpha must transition to Loaded");
    assert_eq!(worker_state, ToolState::Configured, "gated-out subagent:worker must remain Configured, never Loaded");

    // Same for Codex version `< 0.163.0` (subagent `-c` floor not met):
    desk.holder(|holder| vec![holder.ends(child1, Some(0))]);
    let _agent2 = an_agent(&mut desk, 2, Some(site), &codex_is);
    let mut req_old = req_for("codex", Some(site), Some(SITE));
    req_old.codex_version = Some(Release::parse("0.162.9").unwrap());
    let (child2, del2) = run_full_launch(&mut desk, AgentId::here(2), &req_old, Wall::at(20_000)).unwrap();
    assert!(del2.emitted_tools.contains(&line("skill:alpha")));
    assert!(!del2.emitted_tools.contains(&line("subagent:worker")));
    desk.does(|cx| {
        note_loaded(cx, AgentId::here(2), child2, del2.delivery_digest).unwrap();
    });
    let rows2 =
        run_cmd(&mut desk, &mut user, LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(harness("codex")), model: None, kind: None, trace: None, compare: None }).unwrap().tools;
    assert_eq!(rows2.iter().find(|r| r.tool.as_str() == "skill:alpha").unwrap().state, ToolState::Loaded);
    assert_eq!(rows2.iter().find(|r| r.tool.as_str() == "subagent:worker").unwrap().state, ToolState::Configured);
}

struct LeaseRaceFiles<'a> {
    inner: &'a mut dyn Files,
    lease_path: Place,
    on_read: Option<Box<dyn FnMut()>>,
    on_save: Option<Box<dyn FnMut()>>,
}

impl Files for LeaseRaceFiles<'_> {
    fn read(&mut self, from: &Place, most: usize, over: crate::engine::io::files::Over) -> Result<crate::engine::io::files::Read, Refusal> {
        self.inner.read(from, most, over)
    }
    fn read_to_remember(&mut self, from: &Place, within: Option<&Place>, most: usize) -> Result<crate::engine::io::files::Read, Refusal> {
        let res = self.inner.read_to_remember(from, within, most);
        if *from == self.lease_path
            && let Some(cb) = &mut self.on_read
        {
            cb();
        }
        res
    }
    fn chat<'a>(&'a mut self, chat: &Place, root: &Place) -> Result<Box<dyn crate::engine::io::files::Chat + 'a>, Refusal> {
        self.inner.chat(chat, root)
    }
    fn save(&mut self, save: &crate::engine::io::Save) -> deckhand_files::save::Saved {
        self.inner.save(save)
    }
    fn save_over(&mut self, is: &deckhand_files::acts::Thing, save: &crate::engine::io::Save) -> deckhand_files::save::Saved {
        self.inner.save_over(is, save)
    }
    fn save_private(&mut self, is: Option<&deckhand_files::acts::Thing>, save: &crate::engine::io::Save) -> deckhand_files::save::Saved {
        if save.to == self.lease_path
            && let Some(cb) = &mut self.on_save
        {
            cb();
        }
        self.inner.save_private(is, save)
    }
    fn at(&mut self, place: &Place, last: crate::engine::io::files::Last) -> Result<crate::engine::io::files::Found, Refusal> {
        self.inner.at(place, last)
    }
    fn writable(&mut self, place: &Place) -> bool {
        self.inner.writable(place)
    }
    fn is_secret(&self, place: &Place) -> bool {
        self.inner.is_secret(place)
    }
    fn class(&self, place: &Place) -> deckhand_files::credentials::SignIn {
        self.inner.class(place)
    }
    fn ignores_case(&mut self, folder: &Place) -> Result<bool, Refusal> {
        self.inner.ignores_case(folder)
    }
    fn spelled(&mut self, item: &crate::engine::io::files::Item) -> Result<Place, Refusal> {
        self.inner.spelled(item)
    }
    fn list(&mut self, folder: &Place, reach: &crate::engine::io::files::Reach<'_>) -> Result<crate::engine::io::files::Listed, Refusal> {
        self.inner.list(folder, reach)
    }
    fn page(&mut self, folder: &Place, after: Option<&crate::model::place::Way>, most: usize) -> Result<crate::engine::io::files::Page, Refusal> {
        self.inner.page(folder, after, most)
    }
    fn make_kept(
        &mut self,
        at: &Place,
        what: &crate::engine::io::files::New,
    ) -> Result<(crate::engine::io::files::Item, Result<(), crate::engine::io::files::Hitch>), crate::engine::io::files::NotDone> {
        self.inner.make_kept(at, what)
    }
    fn move_to(&mut self, item: &crate::engine::io::files::Item, to: &Place) -> Result<crate::engine::io::files::Item, crate::engine::io::files::NotDone> {
        self.inner.move_to(item, to)
    }
    fn exchange(
        &mut self,
        a: &crate::engine::io::files::Item,
        b: &crate::engine::io::files::Item,
    ) -> Result<(crate::engine::io::files::Item, crate::engine::io::files::Item), crate::engine::io::files::NotDone> {
        self.inner.exchange(a, b)
    }
    fn set_mode(&mut self, item: &crate::engine::io::files::Item, mode: u32) -> Result<(), crate::engine::io::files::NotDone> {
        self.inner.set_mode(item, mode)
    }
    fn copy(&mut self, what: &crate::engine::io::files::Listed, to: &Place) -> Result<crate::engine::io::files::Copied, crate::engine::io::files::NotDone> {
        self.inner.copy(what, to)
    }
    fn keep(&mut self, what: &crate::engine::io::files::Listed) -> Result<(), crate::engine::io::files::NotDone> {
        self.inner.keep(what)
    }
    fn promises_restore(&self) -> bool {
        self.inner.promises_restore()
    }
    fn trash(&mut self, item: &crate::engine::io::files::Item) -> Result<crate::engine::io::files::Trashed, crate::engine::io::files::NotDone> {
        self.inner.trash(item)
    }
    fn bring_back(&mut self, trashed: &crate::engine::io::files::Trashed) -> Result<crate::engine::io::files::Item, crate::engine::io::files::NotDone> {
        self.inner.bring_back(trashed)
    }
    fn remove(&mut self, what: &crate::engine::io::files::Listed) -> Result<(), crate::engine::io::files::NotDone> {
        self.inner.remove(what)
    }
}

#[test]
fn verified_delivery_requires_live_matching_reservation_and_never_clobbers_others() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("alpha"), a_skill("alpha", ""));
    let req = req_for("pi", Some(site), Some(SITE));

    // 1. Cancelled reservation cannot be pinned after `release_stage`.
    let (given1, plan1) = run_give_plan(&desk, &req).unwrap();
    let staged1 = run_stage(&mut desk, &plan1, Wall::at(10_000)).unwrap();
    let id1 = staged1.reservation_id();
    let verified1 = run_verify(&desk, &req, &staged1, &plan1).unwrap();
    assert_eq!(verified1.reservation_id(), id1);
    desk.does(|cx| release_stage(cx, id1));
    let mut res1 = Ok(());
    desk.does(|cx| {
        res1 = pin_test(cx, AgentId::here(1), &req, given1.clone(), plan1.clone(), verified1).map(|_| ());
    });
    assert_eq!(res1.unwrap_err().code(), ErrorCode::Stale, "pin_delivery must refuse after reservation was cancelled");
    assert!(desk.model()[Library].live_mounts.is_empty());

    // 2. Late duplicate `release_stage(id_a)` AND stale `pin_delivery(verified_a)` from cancelled
    //    launch A MUST NOT disturb successor launch B's live reservation!
    let (given_a, plan_a) = run_give_plan(&desk, &req).unwrap();
    let staged_a = run_stage(&mut desk, &plan_a, Wall::at(20_000)).unwrap();
    let id_a = staged_a.reservation_id();
    let verified_a = run_verify(&desk, &req, &staged_a, &plan_a).unwrap();
    desk.does(|cx| release_stage(cx, id_a));

    let (given_b, plan_b) = run_give_plan(&desk, &req).unwrap();
    let staged_b = run_stage(&mut desk, &plan_b, Wall::at(30_000)).unwrap();
    let id_b = staged_b.reservation_id();
    assert!(id_b > id_a, "writer-minted StageReservationId must be strictly monotone");
    let verified_b = run_verify(&desk, &req, &staged_b, &plan_b).unwrap();
    assert!(desk.model()[Library].pending_mounts.get(&id_b).is_some());

    // Late duplicate cleanup of cancelled launch A must NOT cancel successor B!
    desk.does(|cx| release_stage(cx, id_a));
    assert!(desk.model()[Library].pending_mounts.get(&id_b).is_some(), "late release_stage(id_a) must NOT disturb successor launch B");

    // Stale pin of cancelled launch A must refuse without disturbing B!
    let mut stale_res = Ok(());
    desk.does(|cx| {
        stale_res = pin_test(cx, AgentId::here(1), &req, given_a.clone(), plan_a.clone(), verified_a).map(|_| ());
    });
    assert_eq!(stale_res.unwrap_err().code(), ErrorCode::Stale, "stale verification from cancelled launch A must be refused");
    assert!(desk.model()[Library].pending_mounts.get(&id_b).is_some(), "refused stale pin must NOT remove successor launch B's reservation");

    // Launch B's own verification MUST still pin cleanly!
    let mut b_res = Ok(());
    desk.does(|cx| {
        b_res = pin_test(cx, AgentId::here(2), &req, given_b.clone(), plan_b.clone(), verified_b).map(|_| ());
    });
    assert!(b_res.is_ok(), "successor launch B must still pin cleanly after stale A release and pin");
    assert!(desk.model()[Library].pending_mounts.get(&id_b).is_none(), "successful pin must consume reservation");

    // 3. Running `verify_for_handoff` twice for one reservation: first pin consumes it, second MUST refuse,
    //    and late `release_stage(id_c)` after consumption is a harmless no-op.
    let (given_c, plan_c) = run_give_plan(&desk, &req).unwrap();
    let staged_c = run_stage(&mut desk, &plan_c, Wall::at(40_000)).unwrap();
    let id_c = staged_c.reservation_id();
    let v_c1 = run_verify(&desk, &req, &staged_c, &plan_c).unwrap();
    let v_c2 = run_verify(&desk, &req, &staged_c, &plan_c).unwrap();
    let mut c1_res = Ok(());
    let mut c2_res = Ok(());
    desk.does(|cx| {
        c1_res = pin_test(cx, AgentId::here(3), &req, given_c.clone(), plan_c.clone(), v_c1).map(|_| ());
        c2_res = pin_test(cx, AgentId::here(4), &req, given_c.clone(), plan_c.clone(), v_c2).map(|_| ());
        release_stage(cx, id_c);
    });
    assert!(c1_res.is_ok());
    assert_eq!(c2_res.unwrap_err().code(), ErrorCode::Stale, "second pin using the same consumed reservation must refuse");

    // 4. Restart-safe fallback disk naming: corrupt primary dir, publish fallback #1, simulate core
    //    restart resetting Live state (`give_reservation_seq = 0`), then publish fallback #2 ->
    //    must succeed on the very first post-restart attempt with a distinct valid fallback dir!
    let tampered = plan_a.stage_dir.inside("skills/alpha/SKILL.md").unwrap();
    disk.put(tampered.path(), "CORRUPTED PRIMARY\n");
    let fb1 = run_stage(&mut desk, &plan_a, Wall::at(45_000)).unwrap();
    assert_ne!(fb1.stage_dir, plan_a.stage_dir);
    desk.does(|cx| {
        cx.model[Library].pending_mounts.remove(&fb1.reservation_id());
        cx.model[Library].give_reservation_seq.insert((), 0);
    });
    let fb2 = run_stage(&mut desk, &plan_a, Wall::at(46_000)).unwrap();
    assert_ne!(fb2.stage_dir, plan_a.stage_dir);
    assert_ne!(fb2.stage_dir, fb1.stage_dir, "post-restart fallback must use a fresh unique disk name");
    desk.does(|cx| release_stage(cx, fb2.reservation_id()));

    // 5. Checked sequence exhaustion (`u64::MAX`): MUST refuse `NotNow` without reusing IDs or
    //    disturbing any active reservation!
    let live_staged = run_stage(&mut desk, &plan_b, Wall::at(48_000)).unwrap();
    let id_live = live_staged.reservation_id();
    let mut exhaust_res = Ok(());
    desk.does(|cx| {
        cx.model[Library].give_reservation_seq.insert((), u64::MAX);
        exhaust_res = stage_for_launch(cx, &plan_b, Wall::at(50_000)).map(|_| ());
    });
    assert_eq!(exhaust_res.unwrap_err().code(), ErrorCode::NotNow, "sequence exhaustion at u64::MAX must refuse NotNow instead of saturating/reusing");
    assert_eq!(desk.model()[Library].give_reservation_seq.get(&()), Some(&u64::MAX));
    assert!(desk.model()[Library].pending_mounts.get(&id_live).is_some(), "exhaustion refusal must leave active reservations untouched");
    assert_eq!(desk.model()[Library].pending_mounts.iter().count(), 1);
    desk.does(|cx| release_stage(cx, id_live));
}

#[test]
fn concurrent_lease_refresh_never_regresses_and_fails_closed_on_persistent_conflict() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("common"), a_skill("common", ""));
    let req = req_for("pi", Some(site), Some(SITE));
    let day = |d: i64| Wall::at(d * 24 * 3600 * 1_000);

    // Publish at day 0 and seed lease at day 5.
    let (child1, del0) = run_full_launch(&mut desk, AgentId::here(1), &req, day(0)).unwrap();
    desk.holder(|holder| vec![holder.ends(child1, Some(0))]);
    let harness_root = data_dir(&desk).inside("v2/library-give/pi").unwrap();
    let stage_name = del0.stage_dir.path().file_name().unwrap().to_string_lossy().into_owned();
    let lease_file = harness_root.inside(&format!(".lease-{stage_name}")).unwrap();
    disk.put(lease_file.path(), format!("{}\n", 5 * 86_400));

    // Deterministic interleaving: Worker A (day 10) reads day 5; right after its first read,
    // concurrent Worker B writes day 13. Worker A MUST NOT regress the lease back to day 10!
    let (_, plan) = run_give_plan(&desk, &req).unwrap();
    let mut job_a = None;
    desk.does(|cx| {
        job_a = Some(stage_for_launch(cx, &plan, day(10)).unwrap());
    });
    let job_a = job_a.unwrap();
    let id_a = job_a.reservation_id();
    let disk_b = disk.clone();
    let lease_b = lease_file.clone();
    let mut injected = false;
    {
        let mut raw_files = files(&desk).files();
        let mut raced = LeaseRaceFiles {
            inner: &mut raw_files,
            lease_path: lease_file.clone(),
            on_read: Some(Box::new(move || {
                if !injected {
                    injected = true;
                    disk_b.put(lease_b.path(), format!("{}\n", 13 * 86_400));
                }
            })),
            on_save: None,
        };
        let mut out = TestOutside(&mut raced);
        job_a.work(&mut out).unwrap();
    }
    desk.does(|cx| release_stage(cx, id_a));
    assert_eq!(disk.get(lease_file.path()).as_deref(), Some(format!("{}\n", 13 * 86_400).as_bytes()), "older worker A must NEVER regress concurrent newer worker B's day-13 lease back to day 10");

    // Persistent conflict on every `save_private` attempt (concurrent writer bumps 6 -> 7 -> 8 < 10)
    // MUST fail closed (`NotReadable`) rather than succeeding with an unrefreshed lease!
    disk.put(lease_file.path(), format!("{}\n", 5 * 86_400));
    let mut job_conflict = None;
    desk.does(|cx| {
        job_conflict = Some(stage_for_launch(cx, &plan, day(10)).unwrap());
    });
    let job_conflict = job_conflict.unwrap();
    let id_conflict = job_conflict.reservation_id();
    let disk_c = disk.clone();
    let lease_c = lease_file.clone();
    let mut bumped = 6u64;
    let conflict_res = {
        let mut raw_files = files(&desk).files();
        let mut raced = LeaseRaceFiles {
            inner: &mut raw_files,
            lease_path: lease_file.clone(),
            on_read: None,
            on_save: Some(Box::new(move || {
                disk_c.put(lease_c.path(), format!("{}\n", bumped * 86_400));
                bumped += 1;
            })),
        };
        let mut out = TestOutside(&mut raced);
        job_conflict.work(&mut out)
    };
    desk.does(|cx| release_stage(cx, id_conflict));
    assert_eq!(conflict_res.unwrap_err().code(), ErrorCode::NotReadable, "persistent CAS conflict on lease refresh must fail closed");
}

#[test]
fn archive_purge_hold_and_browser_invalid_project_override_block_global_fallback() {
    let (mut desk, [site, _, _]) = a_full_desk();
    let mut window = desk.window();
    let mut browser = desk.browser();
    desk.watch(&mut window, &[ViewName::Confirmations]);
    let disk = files(&desk);

    // 1. Archive-only custom project profile hold (during `AgentProfilePurge`):
    //    Global custom writer `arch-guard` + archived project override `.archived/arch-guard.md`.
    disk.put(main_folder("instructions/agents/arch-guard.md"), "---\ndescription: Global writer arch-guard\nmode: writer\n---\nGlobal body.\n");
    disk.put(format!("{SITE}/.deckhand/agents/.archived/arch-guard.md"), "---\ndescription: Archived project guard\nmode: read-only\n---\nArchived project body.\n");

    // 2. Invalid-scope and unreadable project overrides for Browser parity check:
    disk.put(main_folder("instructions/agents/bad-scope.md"), "---\ndescription: Global writer bad-scope\nmode: writer\n---\nGlobal body.\n");
    disk.put(format!("{SITE}/.deckhand/agents/bad-scope.md"), "---\ndescription: Invalid project scope\nmode: read-only\nprojects: [relative-not-abs]\n---\nInvalid project body.\n");
    disk.put(main_folder("instructions/agents/unreadable-proj.md"), "---\ndescription: Global writer unreadable-proj\nmode: writer\n---\nGlobal body.\n");
    disk.link(format!("{SITE}/.deckhand/agents/unreadable-proj.md"), "/tmp/unreadable-browser-proj.md");

    // Sync `scan` so `library::profile`, `LibraryTools`, and `AgentProfilePurge` see the archived project file.
    desk.does(|cx| needs(cx, Some(site)));
    rests(&mut desk);

    // Start `AgentProfilePurge` on the project archived file and pause while its ledger hold is OPEN!
    desk.asks(&mut window, AgentProfilePurge { role: line("arch-guard"), scope: ProfileScope::Project(ProfileInProject { project: site }) });
    desk.hears(&mut window);
    let (&ask, question) = window.views.views().confirmations.as_ref().unwrap().0.iter().next().unwrap();
    let Asked::Confirm(it) = &question.asked else { panic!("expected purge confirmation") };
    let accept = ConfirmAccept { ask, token: it.token.clone().unwrap() };
    desk.asks(&mut window, accept);
    desk.works("Prepare"); // ledger hold is now open on `{SITE}/.deckhand/agents/.archived/arch-guard.md`!
    let archive_path = place(&format!("{SITE}/.deckhand/agents/.archived/arch-guard.md"));
    assert!(crate::ledger::is_open(desk.model(), &archive_path), "archive purge hold must be open");

    // While archive purge hold is open, ALL surfaces MUST withhold `arch-guard` (no global fallback!):
    let pi = harness("pi");
    assert_eq!(profile(desk.model(), &pi, Some(site), None, &line("arch-guard")).unwrap_err().code(), ErrorCode::NotNow, "library::profile must refuse during project archive purge");
    let (given_during_purge, _) = run_give_plan(&desk, &req_for("pi", Some(site), Some(SITE))).unwrap();
    assert!(!given_during_purge.profiles.iter().any(|p| p.role == "arch-guard"), "delivery must NOT launch global fallback while project archive purge holds .archived/arch-guard.md");

    // Query `LibraryTools` for BOTH Window and Browser while stepping ONLY read/scan jobs so the purge hold stays open!
    for (label, who) in [("window", &mut window), ("browser", &mut browser)] {
        desk.hears(who);
        desk.asks(who, LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(pi.clone()), model: None, kind: None, trace: None, compare: None });
        while desk.is_at_work("Read(") || desk.is_at_work("Reads") {
            if desk.is_at_work("Read(") {
                desk.works("Read(");
            } else {
                desk.works("Reads");
            }
        }
        assert!(crate::ledger::is_open(desk.model(), &archive_path), "{label}: archive purge hold must still be open during catalog query");
        let rows = answer::<LibraryTools>(&mut desk, who).expect("LibraryTools completed").unwrap().tools;
        let row_on = |id: &str| rows.iter().find(|r| r.tool.as_str() == id).is_some_and(|r| r.on);
        assert!(!row_on("subagent:arch-guard"), "{label}: subagent:arch-guard must be OFF during project archive purge");
        assert!(!row_on("subagent:bad-scope"), "{label}: invalid project override must block global subagent:bad-scope");
        assert!(!row_on("subagent:unreadable-proj"), "{label}: unreadable project override must block global subagent:unreadable-proj");
    }

    // Finish the purge cleanly.
    rests(&mut desk);
}

#[test]
fn publishing_the_same_roots_does_not_invalidate_an_inflight_launch() {
    let (mut desk, [site, ..]) = a_full_desk();
    let req = req_for("pi", Some(site), Some(SITE));
    let gathered = run_gather(&desk, &req).unwrap();
    desk.does(|cx| reads_from(cx, all_five_folders()));
    resolve_given(desk.model(), &req, &gathered).unwrap();
}

#[test]
fn replaced_child_keeps_its_fallback_through_restart_and_gc() {
    let (mut desk, [site, _, other]) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("common"), a_skill("common", ""));
    let req = req_for("pi", Some(site), Some(SITE));
    let (_, plan) = run_give_plan(&desk, &req).unwrap();
    let path = "skills/common/SKILL.md";
    disk.put(plan.stage_dir.inside(path).unwrap().path(), "damaged");
    let _agent = an_agent(&mut desk, 1, Some(site), &PI);
    let (child1, first) = run_full_launch(&mut desk, AgentId::here(1), &req, Wall::at(0)).unwrap();
    assert_ne!(first.stage_dir, plan.stage_dir);
    assert!(first.args.iter().any(|arg| arg.contains(&first.stage_dir.told().into_string())));
    let next = req_for("pi", Some(other), Some(OTHER));
    let (child2, second) = run_full_launch(&mut desk, AgentId::here(1), &next, Wall::at(1)).unwrap();
    assert_eq!(desk.tries(|cx| note_loaded(cx, AgentId::here(1), child1, first.delivery_digest)).unwrap_err().code(), ErrorCode::Stale);
    desk.tries(|cx| note_loaded(cx, AgentId::here(1), child2, second.delivery_digest)).unwrap();
    let first_argv = desk.there.0.borrow().holder.launch(child1).argv;
    desk.there.0.borrow_mut().store.insert(("starts".into(), child2.get().to_string()), r#"{"newer":true}"#.into());
    assert!(first_argv.ends_with(&first.args));
    desk.restart(testing::Ends::Killed);
    assert_eq!(launch::may_run(desk.model(), child2), launch::MayRun::NobodyKnows);
    desk.does(|cx| reads_from(cx, all_five_folders()));
    let (_, gc) = run_give_plan(&desk, &req_for("pi", None, None)).unwrap();
    run_stage(&mut desk, &gc, Wall::at(10 * 86_400_000)).unwrap();
    for delivery in [&first, &second] {
        assert!(disk.get(delivery.stage_dir.inside(path).unwrap().path()).is_some(), "lost a live mount");
    }
    desk.attaches();
    desk.holder(|holder| vec![holder.ends(child1, Some(0))]);
    run_stage(&mut desk, &gc, Wall::at(20 * 86_400_000)).unwrap();
    assert!(desk.model()[Library].live_mounts.get(&child1).is_none());
    assert!(disk.get(first.stage_dir.inside(path).unwrap().path()).is_some());
    assert!(disk.get(second.stage_dir.inside(path).unwrap().path()).is_some());
    assert!(desk.model()[Library].live_mounts.get(&child2).is_some());
}

#[test]
fn setup_and_account_discovery_publish_library_roots() {
    use deckhand_protocol::command::desk::{FolderKind, FolderSet};
    let mut desk = Desk::with_adapters();
    let mut window = desk.window();
    let disk = files(&desk);
    disk.put(skill_file("common"), a_skill("common", ""));
    disk.put(skill_file("shared"), a_skill("shared", ""));
    disk.put(format!("{HOME}/.agents/skills/shared/SKILL.md"), a_skill("shared", ""));
    let main = format!("{HOME}/Deckhand");
    let set = FolderSet { folder: FolderKind::Main, path: Some(main.parse().unwrap()), create: None, also: None, finish: None };
    run_cmd(&mut desk, &mut window, set).unwrap();
    let check = |desk: &Desk| {
        let (given, _) = run_give_plan(desk, &req_for("pi", None, None)).unwrap();
        assert!(given.skills.iter().any(|it| it.name == "common"));
        assert_eq!(workspace::chats(desk.model()), Some(&place(&main_folder("chats"))));
        let folders = desk.model()[Library].folders.get(&()).unwrap();
        assert_eq!(folders.instructions, Some(place(&main_folder("instructions"))));
        assert!(folders.own.iter().any(|it| it.skills.contains(&place(&format!("{HOME}/.pi/agent/skills")))));
    };
    check(&desk);
    desk.restart(testing::Ends::Killed);
    check(&desk);
    desk.does(|cx| {
        crate::launch::users_environment(cx, [("PATH".into(), "/bin".into()), ("CODEX_HOME".into(), "/accounts/selected".into())].into());
        crate::harness::looks_anew(cx);
    });
    rests(&mut desk);
    check(&desk);
    assert!(
        desk.model()[Library].folders.get(&()).unwrap().own.iter().any(|it| it.is_of(&harness("codex"), Some(&place("/accounts/selected"))) && it.skills.contains(&place("/accounts/selected/skills")))
    );
    let (given, _) = run_give_plan(&desk, &req_for("pi", None, None)).unwrap();
    assert!(!given.skills.iter().any(|it| it.name == "shared"), "Pi's shared native skill wins");
    let mut user = desk.window();
    let shared = format!("{HOME}/.agents/skills");
    let alias = format!("{HOME}/.pi/agent/skills");
    disk.link(&alias, &shared);
    disk.put(format!("{HOME}/.claude/skills/mine/SKILL.md"), a_skill("mine", ""));
    let inventory = skills_of(&mut desk, &mut user);
    assert!(inventory.native.iter().any(|it| it.name == line("shared") && !it.can_archive));
    assert!(inventory.native.iter().any(|it| it.name == line("mine") && it.can_archive));
    for root in [alias, shared.clone()] {
        let native = Some(deckhand_protocol::text::FileArg::new(format!("{root}/shared")).unwrap());
        let cmd = deckhand_protocol::command::library::SkillRemove { skill: skill_id("shared"), native, links_too: Some(true), version: None };
        assert_eq!(run_cmd(&mut desk, &mut user, cmd).unwrap_err().code(), ErrorCode::WrongKind);
    }
    assert!(disk.get(format!("{shared}/shared/SKILL.md")).is_some());
}

#[test]
fn reservation_ends_on_cancel_refusal_or_success_without_launch() {
    use crate::engine::{Step, Unasked, on};
    use deckhand_protocol::command::desk::Done;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Finish {
        Cancel,
        Refuse,
        NoLaunch,
    }
    impl Unasked for Finish {}
    impl Step for Finish {
        type Came = StagedGive;
        type Reply = Done;
        fn go_on(self, _: &mut Cx<'_>, came: Result<StagedGive, Refusal>) -> crate::engine::Outcome<Done> {
            came?;
            match self {
                Self::NoLaunch => Ok(Done {}.into()),
                Self::Refuse => Err(Refusal::new(ErrorCode::Stale, "The choices changed.")),
                Self::Cancel => panic!("the deadline should have expired"),
            }
        }
    }
    let (mut desk, [site, ..]) = a_full_desk();
    let (_, plan) = run_give_plan(&desk, &req_for("pi", Some(site), Some(SITE))).unwrap();
    let other = run_stage(&mut desk, &plan, Wall::at(0)).unwrap().reservation_id();
    for finish in [Finish::Cancel, Finish::Refuse, Finish::NoLaunch] {
        let id = desk
            .tries(|cx| {
                let job = stage_for_launch(cx, &plan, cx.now().wall)?;
                let id = job.reservation_id();
                id.begin(cx, on::work(job), finish)?;
                Ok(id)
            })
            .unwrap();
        if finish == Finish::Cancel {
            desk.later(Duration::from_secs(31));
        }
        desk.works("StageGive");
        assert!(desk.model()[Library].pending_mounts.get(&id).is_none(), "{finish:?} leaked its reservation");
        assert!(desk.model()[Library].pending_mounts.get(&other).is_some());
    }
}

#[test]
fn only_one_fresh_launch_for_the_owner_can_claim_a_delivery() {
    use deckhand_holder_wire::launch::{Role, Size};
    let (mut desk, [site, ..]) = a_full_desk();
    let req = req_for("pi", Some(site), Some(SITE));
    let (given, plan) = run_give_plan(&desk, &req).unwrap();
    let agent = AgentId::here(1);
    let owner = launch::Owner::Tab(deckhand_protocol::id::TabId::here(1));
    let submit = |cx: &mut Cx<'_>, owner| {
        let mut start = launch::testing::plan(launch::Speaker::Script);
        start.speaks = None;
        start.role = Role::Terminal(Size { columns: 80, rows: 24, width: 0, height: 0 });
        launch::plain_terminal(cx, owner, start, agent)
    };
    let old = desk.tries(|cx| submit(cx, owner.clone())).unwrap();
    let before = desk.there.0.borrow().holder.unread();
    for case in ["old", "wrong owner", "two", "unclaimed", "late stale", "preflight"] {
        let staged = run_stage(&mut desk, &plan, Wall::at(0)).unwrap();
        let verified = run_verify(&desk, &req, &staged, &plan).unwrap();
        let result = desk.tries(|cx| {
            pin_delivery(cx, &owner, &req, given.clone(), plan.clone(), verified, |cx, _| {
                let claimed = match case {
                    "old" => Some(old),
                    "wrong owner" => Some(submit(cx, launch::Owner::Tab(deckhand_protocol::id::TabId::here(2)))?),
                    "two" => {
                        submit(cx, owner.clone())?;
                        Some(submit(cx, owner.clone())?)
                    }
                    "unclaimed" => {
                        submit(cx, owner.clone())?;
                        None
                    }
                    "late stale" => {
                        submit(cx, owner.clone())?;
                        return Err(Refusal::new(ErrorCode::Stale, "The native channel changed."));
                    }
                    "preflight" => None,
                    _ => unreachable!(),
                };
                Ok((claimed, ()))
            })
        });
        assert_eq!(result.is_ok(), case == "preflight", "{case}");
        assert!(desk.model()[Library].live_mounts.is_empty());
        assert_eq!(desk.there.0.borrow().holder.unread(), before);
        if let Err(why) = result {
            assert_eq!(why.code(), ErrorCode::Internal, "never retry {case} in the launch unit");
            desk.does(|cx| release_stage(cx, staged.reservation_id()));
        }
        assert!(desk.model()[Library].pending_mounts.is_empty());
    }
    let staged = run_stage(&mut desk, &plan, Wall::at(0)).unwrap();
    let verified = run_verify(&desk, &req, &staged, &plan).unwrap();
    let run = launch::Owner::Run(deckhand_protocol::id::RunId::named("test").unwrap());
    let child = desk
        .tries(|cx| {
            pin_delivery(cx, &run, &req, given, plan, verified, |cx, _| {
                let mut start = launch::testing::plan(launch::Speaker::Script);
                start.speaks = None;
                let child = launch::start(cx, run.clone(), start)?;
                Ok((Some(child), child))
            })
        })
        .unwrap();
    let mount = desk.model()[Library].live_mounts.get(&child).unwrap();
    assert_eq!(mount.agent, None);
    let digest = mount.delivery_digest;
    assert!(desk.tries(|cx| note_loaded(cx, agent, child, digest)).is_err());
}

#[test]
fn discovery_distinguishes_native_defaults_named_profiles_and_protected_profiles() {
    use deckhand_protocol::command::{
        desk::{FolderKind, FolderSet},
        library::{InstructionWarning, LibraryInstructions},
    };
    let mut desk = Desk::with_adapters();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.folder(main_folder("instructions"));
    disk.put(format!("{HOME}/.claude/CLAUDE.md"), "default");
    disk.put(format!("{HOME}/.claude/commands/personal.md"), "personal");
    disk.put(format!("{HOME}/.claude-work/commands/office.md"), "work");
    disk.put(format!("{HOME}/.claude-work/CLAUDE.md"), "named");
    disk.folder(format!("{HOME}/.claude-work/.credentials.json"));
    let main = format!("{HOME}/Deckhand");
    let set = FolderSet { folder: FolderKind::Main, path: Some(main.parse().unwrap()), create: None, also: None, finish: None };
    run_cmd(&mut desk, &mut user, set).unwrap();
    desk.does(|cx| {
        launch::users_environment(cx, [("PATH".into(), "/bin".into())].into());
        crate::harness::looks_anew(cx);
    });
    rests(&mut desk);
    let mut agy = req_for("antigravity", None, None);
    agy.account = data_dir(&desk).inside("antigravity/profiles/default");
    agy.shared_profile = true;
    run_give_plan(&desk, &agy).unwrap();
    let instructions = run_cmd(&mut desk, &mut user, LibraryInstructions {}).unwrap();
    assert_eq!(instructions.native.iter().filter(|it| it.harness == harness("claude")).count(), 2);
    assert!(instructions.files.iter().any(|row| row.target == InstructionTarget::Harness(ForOneHarness { harness: harness("claude") }) && row.warnings.contains(&InstructionWarning::SaidTwice)));
    let tools = run_cmd(&mut desk, &mut user, LibraryTools { place: None, harness: Some(harness("claude")), model: None, kind: None, trace: None, compare: None }).unwrap();
    assert!(tools.tools.iter().any(|it| it.tool == line("prompt:claude:personal")));
    assert!(!tools.tools.iter().any(|it| it.tool == line("prompt:claude:office")));
}

#[test]
fn unknown_writer_or_unreadable_mount_retires_only_the_pin_when_gone() {
    for unknown in [true, false] {
        let (mut desk, [site, ..]) = a_full_desk();
        let disk = files(&desk);
        disk.put(skill_file("common"), a_skill("common", ""));
        let (child, delivery) = run_full_launch(&mut desk, AgentId::here(1), &req_for("pi", Some(site), Some(SITE)), Wall::at(0)).unwrap();
        let path = delivery.stage_dir.inside("skills/common/SKILL.md").unwrap();
        let row = ("library_mounts".into(), child.get().to_string());
        {
            let store = &mut desk.there.0.borrow_mut().store;
            if unknown {
                store.remove(&row);
                store.insert(("starts".into(), child.get().to_string()), r#"{"newer":true}"#.into());
            } else {
                store.insert(row.clone(), r#"{"newer":true}"#.into());
            }
        }
        desk.restart(testing::Ends::Killed);
        desk.does(|cx| reads_from(cx, all_five_folders()));
        let (_, gc) = run_give_plan(&desk, &req_for("pi", None, None)).unwrap();
        run_stage(&mut desk, &gc, Wall::at(10 * 86_400_000)).unwrap();
        assert!(disk.get(path.path()).is_some(), "unknown writer: {unknown}");
        desk.attaches();
        desk.holder(|holder| vec![holder.ends(child, Some(0))]);
        assert_eq!(launch::may_run(desk.model(), child), launch::MayRun::No);
        assert!(!desk.there.0.borrow().store.contains_key(&row));
        run_stage(&mut desk, &gc, Wall::at(20 * 86_400_000)).unwrap();
        assert!(disk.get(path.path()).is_some());
        // The holder's evidence about an unreadable start is live only. A missing start is definitely gone.
        let orphan = ("library_mounts".into(), "42".to_string());
        desk.there.0.borrow_mut().store.insert(orphan.clone(), r#"{"newer":true}"#.into());
        desk.restart(testing::Ends::Killed);
        assert_eq!(launch::may_run(desk.model(), ChildKey::new(42).unwrap()), launch::MayRun::No);
        assert!(!desk.there.0.borrow().store.contains_key(&orphan));
    }
}

#[test]
fn reserved_verification_is_visible_and_can_be_ended_without_waiting_for_io() {
    use crate::engine::{Step, Unasked, on};
    use deckhand_protocol::command::desk::Done;
    #[derive(Debug, Clone, PartialEq)]
    struct Finish(u64);
    impl Unasked for Finish {}
    impl Step for Finish {
        type Came = VerifiedDelivery;
        type Reply = Done;
        fn go_on(self, _: &mut Cx<'_>, came: Result<VerifiedDelivery, Refusal>) -> crate::engine::Outcome<Done> {
            came?;
            panic!("a closed tab must not receive its verification")
        }
    }
    let (mut desk, [site, ..]) = a_full_desk();
    let req = req_for("pi", Some(site), Some(SITE));
    let (_, plan) = run_give_plan(&desk, &req).unwrap();
    let staged = run_stage(&mut desk, &plan, Wall::at(0)).unwrap();
    let verify = verify_for_handoff(desk.model(), &req, &staged, &plan).unwrap();
    desk.tries(|cx| staged.reservation_id().begin(cx, on::work(verify), Finish(7))).unwrap();
    desk.does(|cx| {
        let mine = |it: &Reserved<Finish>| it.step().0 == 7;
        assert!(cx.waiting().any(mine));
        assert!(cx.is_at_work(mine));
        cx.end_with(&Refusal::new(ErrorCode::Cancelled, "Tab closed."), mine);
    });
    assert!(desk.model()[Library].pending_mounts.is_empty());
    desk.works("VerifyDelivery");
}

#[test]
fn unavailable_mcp_facts_are_required_only_for_managed_isolation() {
    let (mut desk, [site, ..]) = a_full_desk();
    let mut user = desk.window();
    for (policy, required) in [(Inherited::Off, false), (Inherited::On, true)] {
        run_cmd(&mut desk, &mut user, LibraryToolPolicy { place: Where::Default(Yes), managed_only: policy }).unwrap();
        for name in ["claude", "codex", "copilot"] {
            let mut req = req_for(name, Some(site), Some(SITE));
            req.mcp_problem = Some(ErrorCode::Unsupported);
            let result = run_give_plan(&desk, &req);
            assert_eq!(result.err().map(|why| why.code()), required.then_some(ErrorCode::Unsupported), "{name}");
        }
    }
}

#[test]
fn restored_without_start_or_pin_never_collects_on_an_unproven_holder() {
    for replace in [false, true] {
        let (mut desk, [site, ..]) = a_full_desk();
        let disk = files(&desk);
        disk.put(skill_file("kept"), a_skill("kept", ""));
        let (child, delivery) = run_full_launch(&mut desk, AgentId::here(1), &req_for("pi", Some(site), Some(SITE)), Wall::at(0)).unwrap();
        let path = delivery.stage_dir.inside("skills/kept/SKILL.md").unwrap();
        for table in ["starts", "library_mounts"] {
            assert!(desk.there.0.borrow_mut().store.remove(&(table.into(), child.get().to_string())).is_some());
        }
        desk.restart(testing::Ends::Killed);
        desk.does(|cx| reads_from(cx, all_five_folders()));
        let (_, plan) = run_give_plan(&desk, &req_for("pi", None, None)).unwrap();
        let check = |desk: &mut Desk| {
            let staged = run_stage(desk, &plan, Wall::at(12 * 86_400_000)).unwrap();
            assert!(disk.get(path.path()).is_some(), "lost a possible live mount");
            desk.does(|cx| release_stage(cx, staged.reservation_id()));
        };
        check(&mut desk);
        if replace {
            desk.there.0.borrow_mut().holder.dies();
        }
        desk.attaches();
        check(&mut desk);
        if replace {
            // The replacement can prove it spans the next restart, but knows nothing of the lost child.
            desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/bin".into())].into()));
            run_full_launch(&mut desk, AgentId::here(2), &req_for("pi", None, None), Wall::at(1)).unwrap();
            desk.restart(testing::Ends::Killed);
            desk.does(|cx| reads_from(cx, all_five_folders()));
            desk.attaches();
            check(&mut desk);
        }
    }
}

#[test]
fn pi_native_shadowing_follows_discovery_for_delivery_and_catalogue() {
    let (mut desk, [site, ..]) = a_full_desk();
    let mut user = desk.window();
    let mut atlas = an_agent(&mut desk, 12, None, &Is { role: AgentRole::Atlas, ..PI });
    let disk = files(&desk);
    let mut folders = all_five_folders();
    folders.own[0].shared_skills = home().inside(".agents/skills");
    desk.does(|cx| reads_from(cx, folders));
    for (name, base) in [("shared", ".agents"), ("local", ".pi/agent")] {
        disk.put(skill_file(name), a_skill(name, ""));
        disk.put(format!("{HOME}/{base}/skills/{name}/SKILL.md"), a_skill(name, ""));
    }
    let tools = LibraryTools { place: Some(ToolPlace::Project(site)), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None };
    for (policy, is_atlas, delivered) in [(Inherited::On, false, true), (Inherited::On, true, false), (Inherited::Off, false, false)] {
        run_cmd(&mut desk, &mut user, LibraryToolPolicy { place: Where::Default(Yes), managed_only: policy }).unwrap();
        let mut req = req_for("pi", Some(site), Some(SITE));
        req.is_atlas = is_atlas;
        let (_, plan) = run_give_plan(&desk, &req).unwrap();
        assert_eq!(plan.args.iter().any(|a| a == "--no-skills"), delivered);
        let rows = run_cmd(&mut desk, if is_atlas { &mut atlas } else { &mut user }, tools.clone()).unwrap().tools;
        for name in ["shared", "local"] {
            assert_eq!(plan.files.iter().any(|f| f.rel == format!("skills/{name}/SKILL.md")), delivered);
            assert_eq!(rows.iter().find(|row| row.tool == line(&format!("skill:{name}"))).unwrap().on, delivered);
        }
    }
}

#[test]
fn native_instructions_follow_the_folder_not_a_renamed_account_label() {
    use deckhand_protocol::{
        command::{
            desk::PolicySet,
            library::{Delivery, LibraryInstructionPlan, LibraryInstructions},
        },
        policy::{Control, PolicyChange, PolicyControl, PolicyReach},
    };
    let (mut desk, _) = a_desk();
    let mut user = desk.window();
    // Allow global previews without granting visibility of other accounts.
    let role = AgentRole::TabAgent;
    for change in [PolicyChange::Control(PolicyControl { role, control: Control::Deckhand }), PolicyChange::Reach(PolicyReach { role, reach: Reach::AllLocal })] {
        run_cmd(&mut desk, &mut user, PolicySet { change, place: Where::Default(Yes) }).unwrap();
    }
    let mut agent = an_agent(&mut desk, 1, None, &Is { harness: "claude", account: Some("work"), ..PI });
    let disk = files(&desk);
    disk.put(format!("{HOME}/accounts/work/CLAUDE.md"), "named");
    disk.put(format!("{HOME}/.claude/CLAUDE.md"), "unrelated");
    let mut folders = the_folders();
    folders.own[1].account.as_mut().unwrap().name = line("renamed");
    desk.does(|cx| reads_from(cx, folders));
    let inventory = run_cmd(&mut desk, &mut agent, LibraryInstructions {}).unwrap();
    assert_eq!(inventory.native.len(), 1);
    assert_eq!(inventory.native[0].account, Some(line("renamed")));
    let plan = run_cmd(&mut desk, &mut agent, LibraryInstructionPlan { project: None, harness: Some(harness("claude")) }).unwrap();
    assert!(plan.plans[0].layers.iter().any(|it| it.delivery == Delivery::Native));
}

#[test]
fn pi_home_override_changes_the_published_roots_and_invalidates_old_delivery() {
    use deckhand_protocol::command::{
        desk::{FolderKind, FolderSet},
        library::LibraryInstructions,
    };
    let mut desk = Desk::with_adapters();
    let mut user = desk.window();
    let disk = files(&desk);
    disk.put(main_folder("instructions/AGENTS.md"), "same as override");
    for (name, base) in [("old", format!("{HOME}/.pi/agent")), ("new", "/custom/pi".into()), ("shared", format!("{HOME}/.agents"))] {
        disk.put(skill_file(name), a_skill(name, ""));
        disk.put(format!("{base}/skills/{name}/SKILL.md"), a_skill(name, ""));
        disk.put(format!("{base}/AGENTS.md"), if name == "old" { "inactive" } else { "same as override" });
    }
    disk.put(format!("{HOME}/.agents/prompts/here.md"), "read me");
    let set = FolderSet { folder: FolderKind::Main, path: Some(format!("{HOME}/Deckhand").parse().unwrap()), create: None, also: None, finish: None };
    run_cmd(&mut desk, &mut user, set).unwrap();
    let req = req_for("pi", None, None);
    let before = run_gather(&desk, &req).unwrap();
    for (raw, expected) in [("/custom/pi", Some("/custom/pi".to_owned())), ("~/.agents", Some(format!("{HOME}/.agents"))), ("relative/pi", None)] {
        desk.does(|cx| {
            launch::users_environment(cx, [("PATH".into(), "/bin".into()), ("PI_CODING_AGENT_DIR".into(), raw.into())].into());
            crate::harness::looks_anew(cx);
        });
        rests(&mut desk);
        let native = run_cmd(&mut desk, &mut user, LibraryInstructions {}).unwrap().native;
        let pi = native.iter().find(|it| it.harness == harness("pi"));
        assert_eq!(pi.and_then(|it| it.path.as_ref()).map(|p| p.as_str().to_owned()), expected.as_ref().map(|dir| format!("{dir}/AGENTS.md")));
        assert_eq!(resolve_given(desk.model(), &req, &before).unwrap_err().code(), ErrorCode::Stale);
        let tools = run_cmd(&mut desk, &mut user, LibraryTools { place: None, harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None }).unwrap().tools;
        assert!(tools.iter().any(|it| it.tool == line("skill:old") && it.on));
        assert!(tools.iter().any(|it| it.tool == line("skill:shared") && !it.on));
        assert_eq!(tools.iter().any(|it| it.tool == line("prompt:pi:here")), raw == "~/.agents");
        if let Some(dir) = expected {
            let interactive = GiveRequest { pi_home: Some(place(&dir)), ..req.clone() };
            let (given, _) = run_give_plan(&desk, &interactive).unwrap();
            assert!(given.skills.iter().any(|it| it.name == "old"));
            assert_eq!(given.skills.iter().any(|it| it.name == "new"), raw != "/custom/pi");
            assert!(given.instructions.text.is_empty(), "native instructions already say it");
            let (job, _) = run_give_plan(&desk, &req).unwrap();
            assert!(!job.skills.iter().any(|it| it.name == "old"));
            assert!(job.skills.iter().any(|it| it.name == "new"));
            assert_eq!(job.instructions.text, "same as override");
        }
    }
}

#[test]
fn pi_launch_uses_only_the_home_its_child_inherits() {
    use crate::harness::{self, Chosen, Program, Saw, Sought, Talk, Wish};
    use deckhand_holder_wire::launch::Size;
    use deckhand_protocol::{caller::Placement, id::TabId};
    let mut desk = Desk::with_adapters();
    desk.attaches();
    let disk = files(&desk);
    disk.put("/bin/stand-in", "");
    let program = Program { at: place("/bin/stand-in"), is: disk.thing("/bin/stand-in").unwrap().id, version: Some(Release::parse("2.0.0").unwrap()) };
    let set = |desk: &mut Desk, raw: &str| {
        desk.does(|cx| {
            launch::users_environment(cx, [("PATH".into(), "/bin".into()), ("HOME".into(), HOME.into()), ("PI_CODING_AGENT_DIR".into(), raw.into())].into());
            harness::looks_anew(cx);
        })
    };
    let wish = |n, role| Wish {
        agent: AgentId::here(n),
        owner: launch::Owner::Tab(TabId::here(n)),
        session: None,
        harness: harness("pi"),
        by: StartedBy::User { role, asked: None },
        by_hand: false,
        gives_flags: false,
        unwatched: false,
        use_default_for_now: false,
        warned: vec![],
        project: None,
        folder: home(),
        placement: Placement::Host,
        title: None,
        talk: Talk::New,
        atlas: None,
        anew: false,
        chosen: Chosen::default(),
        picked: None,
        prompt: None,
        tools: vec![],
        size: Some(Size { columns: 80, rows: 24, width: 0, height: 0 }),
    };
    for raw in ["relative/pi", "~/../bad", "  "] {
        set(&mut desk, raw);
        let err = desk.tries(|cx| harness::looks(cx, &wish(3, AgentRole::TabAgent))).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments);
        assert!(err.message().contains("PI_CODING_AGENT_DIR"));
    }
    set(&mut desk, "~/chosen");
    for (n, role, expected) in [(1, AgentRole::TabAgent, "chosen"), (2, AgentRole::Job, ".pi/agent")] {
        let wish = wish(n, role);
        let looked = desk.tries(|cx| harness::looks(cx, &wish)).unwrap();
        assert_eq!(looked.home(), &home().inside(expected).unwrap());
        let saw = Saw { looked, prepared: None, resolved_home: None, program: Sought::There(program.clone()), conversation: None, works_in: workspace::WorksIn::named(&wish.folder) };
        let facts = desk.tries(|cx| harness::effective_launch(cx, &wish, &saw)).unwrap();
        assert_eq!(facts.pi_home.as_ref(), Some(saw.looked.home()));
        let child = desk.tries(|cx| harness::start(cx, &wish, &saw)).unwrap().child;
        desk.holder(|holder| holder.reads_all());
        let env = desk.there.0.borrow().holder.launch(child).env;
        assert_eq!(env.iter().find_map(|s| s.strip_prefix("PI_CODING_AGENT_DIR=")), (role == AgentRole::TabAgent).then_some("~/chosen"));
    }
}

#[test]
fn codex_distinct_scopes_gc_protection_and_crash_grace() {
    check_staged_expiry("codex");
}

#[test]
fn copilot_distinct_scopes_gc_protection_and_crash_grace() {
    check_staged_expiry("copilot");
}

fn check_staged_expiry(name: &str) {
    let (mut desk, _) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("common"), a_skill("common", ""));
    let day = |d| Wall::at(d * 86_400_000i64);
    let req = req_for(name, None, None);
    let plan = |desk: &Desk, model: &str| run_give_plan(desk, &GiveRequest { model: Some(line(model)), ..req.clone() }).unwrap().1;
    let (_, old) = run_give_plan(&desk, &req).unwrap();
    let copy = desk.there.0.borrow().store.clone();
    desk.there.0.borrow_mut().copy = Some(copy);
    let (_, active) = run_full_launch(&mut desk, AgentId::here(1), &req, day(0)).unwrap();
    assert_eq!(active.stage_dir, old.stage_dir);
    let collision = plan(&desk, "collision");
    disk.put(collision.stage_dir.inside("other").unwrap().path(), "not ours");
    let fallback = run_stage(&mut desk, &collision, day(0)).unwrap();
    assert_ne!(fallback.stage_dir, collision.stage_dir);
    assert_eq!(fallback.stage_name.len(), 82);
    assert!(!fallback.stage_name.contains(desk.model().engine.boot()));
    let leased = plan(&desk, "leased");
    run_stage(&mut desk, &leased, day(0)).unwrap();
    run_stage(&mut desk, &leased, day(9)).unwrap();
    let young = plan(&desk, "young");
    run_stage(&mut desk, &young, day(9)).unwrap();
    let survives = |p: &Place| disk.thing(p.path()).is_some();
    for how in [testing::Ends::Killed, testing::Ends::PutBack] {
        desk.restart(how);
        desk.does(|cx| reads_from(cx, all_five_folders()));
        if how == testing::Ends::PutBack {
            desk.there.0.borrow_mut().holder.dies();
        }
        let other = plan(&desk, "other");
        assert_eq!(run_stage(&mut desk, &other, day(10)).unwrap().gc_removed, 0);
        desk.attaches();
        assert_eq!(run_stage(&mut desk, &other, day(10)).unwrap().gc_removed, 0);
        assert!(survives(&active.stage_dir) && survives(&fallback.stage_dir));
        assert_eq!(run_give_plan(&desk, &req).unwrap().1.stage_dir, old.stage_dir);
    }
    desk.restart(testing::Ends::PowerCut);
    desk.does(|cx| reads_from(cx, all_five_folders()));
    let (_, current) = run_give_plan(&desk, &req).unwrap();
    assert_eq!(current.delivery_digest, old.delivery_digest);
    assert_ne!(current.stage_dir, old.stage_dir);
    assert_eq!(run_stage(&mut desk, &old, day(10)).unwrap_err().code(), ErrorCode::Stale);
    assert!(desk.model()[Library].pending_mounts.is_empty());
    let staged = run_stage(&mut desk, &current, day(10)).unwrap();
    assert_eq!(staged.gc_removed, 2);
    assert!(!survives(&active.stage_dir) && !survives(&fallback.stage_dir));
    assert!(survives(&staged.stage_dir) && survives(&leased.stage_dir) && survives(&young.stage_dir));
    let other = plan(&desk, "different");
    assert_eq!(run_stage(&mut desk, &other, day(16)).unwrap().gc_removed, 2);
    assert!(!survives(&leased.stage_dir) && !survives(&young.stage_dir));
    for expired in [&old.stage_key, &fallback.stage_name, &leased.stage_key, &young.stage_key] {
        assert!(!disk.all().iter().any(|(at, ..)| at.to_str().unwrap().contains(expired)), "left a receipt or lease for {expired}");
    }
    assert!(survives(&staged.stage_dir));
    assert_eq!(disk.get(collision.stage_dir.inside("other").unwrap().path()).unwrap(), b"not ours");
}

#[test]
fn boot_gc_requires_unique_unchanged_publication_evidence() {
    for name in ["codex", "copilot"] {
        let (mut desk, _) = a_full_desk();
        let disk = files(&desk);
        disk.put(skill_file("sample"), a_skill("sample", ""));
        let req = req_for(name, None, None);
        let root = data_dir(&desk).inside(&format!("v2/library-give/{name}")).unwrap();
        let mut checked = Vec::new();
        for issue in ["modified", "replaced", "unsafe", "partial", "no-receipt", "nonempty", "aliased", "wrong-scope", "linked-lease", "malformed-lease", "duplicate"] {
            let (_, plan) = run_give_plan(&desk, &GiveRequest { model: Some(line(issue)), ..req.clone() }).unwrap();
            let staged = run_stage(&mut desk, &plan, Wall::at(0)).unwrap();
            let dir = &staged.stage_dir;
            let at = dir.inside("skills/sample/SKILL.md").unwrap();
            let lease = root.inside(&format!(".lease-{}", staged.stage_name)).unwrap();
            let prefix = format!(".receipt-{}.", staged.stage_name);
            let marker = disk.all().into_iter().map(|(path, ..)| path).find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix))).unwrap();
            match issue {
                "modified" => disk.put(at.path(), "someone's edit"),
                "replaced" => disk.put_anew(at.path(), disk.get(at.path()).unwrap()),
                "unsafe" => disk.link(dir.inside("extra").unwrap().path(), "/w/outside"),
                "partial" => disk.rename(&marker, root.inside(&format!("{prefix}0")).unwrap().path()),
                "no-receipt" => {
                    disk.delete(&marker);
                    run_stage(&mut desk, &plan, Wall::at(1_000)).unwrap();
                    assert!(disk.thing(&marker).is_none(), "reuse cannot confer ownership");
                }
                "nonempty" => disk.put(marker.join("keep"), "not disposable"),
                "aliased" => {
                    disk.delete(&marker);
                    disk.folder("/w/outside");
                    disk.link(&marker, "/w/outside");
                }
                "wrong-scope" => {
                    let leaf = marker.file_name().unwrap().to_str().unwrap();
                    let mut fields: Vec<_> = leaf.split('.').collect();
                    let other = "a".repeat(64);
                    fields[3] = &other;
                    disk.rename(&marker, root.inside(&fields.join(".")).unwrap().path());
                }
                "linked-lease" => disk.link(lease.path(), "/w/outside"),
                "malformed-lease" => disk.put(lease.path(), " 0\n"),
                "duplicate" => {
                    disk.folder(root.inside(&format!("{prefix}second")).unwrap().path());
                }
                _ => unreachable!(),
            }
            checked.push(staged.stage_name);
        }
        let snapshot = || disk.all().into_iter().filter(|(at, ..)| checked.iter().any(|id| at.to_str().unwrap().contains(id)) || at.starts_with("/w/outside")).collect::<Vec<_>>();
        let protected = snapshot();
        let (_, good) = run_give_plan(&desk, &req).unwrap();
        run_stage(&mut desk, &good, Wall::at(0)).unwrap();
        desk.restart(testing::Ends::PowerCut);
        desk.does(|cx| reads_from(cx, all_five_folders()));
        let (_, new) = run_give_plan(&desk, &req).unwrap();
        let stage = run_stage(&mut desk, &new, Wall::at(10 * 86_400_000)).unwrap();
        assert_eq!(stage.gc_removed, 1, "{name}");
        assert!(disk.thing(good.stage_dir.path()).is_none());
        assert_eq!(snapshot(), protected, "{name} damaged an uncertain tree or its sidecars");
    }
}

#[test]
fn a_second_receipt_arriving_during_gc_stops_removal() {
    let (mut desk, _) = a_full_desk();
    let disk = files(&desk);
    disk.put(skill_file("sample"), a_skill("sample", ""));
    let req = req_for("codex", None, None);
    let (_, old) = run_give_plan(&desk, &req).unwrap();
    let published = run_stage(&mut desk, &old, Wall::at(0)).unwrap();
    desk.restart(testing::Ends::PowerCut);
    desk.does(|cx| reads_from(cx, all_five_folders()));
    let (_, new) = run_give_plan(&desk, &req).unwrap();
    let job = desk.tries(|cx| stage_for_launch(cx, &new, Wall::at(10 * 86_400_000))).unwrap();
    let second = old.stage_dir.folder().unwrap().inside(&format!(".receipt-{}.second", published.stage_name)).unwrap();
    let raced = disk.clone();
    let added = second.clone();
    let mut raw = disk.files();
    let mut during =
        LeaseRaceFiles { inner: &mut raw, lease_path: old.stage_dir.inside("skills/sample/SKILL.md").unwrap(), on_read: Some(Box::new(move || raced.folder(added.path()))), on_save: None };
    let stage = job.work(&mut TestOutside(&mut during)).unwrap();
    assert!(disk.thing(second.path()).is_some());
    assert_eq!(stage.gc_removed, 0);
    assert!(disk.thing(old.stage_dir.path()).is_some());
}

#[test]
fn an_unknown_boot_refuses_staging_without_reserving_or_mutating() {
    let (mut desk, _) = a_full_desk();
    let req = req_for("copilot", None, None);
    let (_, plan) = run_give_plan(&desk, &req).unwrap();
    run_stage(&mut desk, &plan, Wall::at(0)).unwrap();
    desk.setup.boot.clear();
    desk.restart(testing::Ends::Killed);
    desk.does(|cx| reads_from(cx, all_five_folders()));
    let before = files(&desk).all();
    assert_eq!(run_give_plan(&desk, &req).unwrap_err().code(), ErrorCode::NotNow);
    assert_eq!(run_stage(&mut desk, &plan, Wall::at(10 * 86_400_000)).unwrap_err().code(), ErrorCode::NotNow);
    assert!(desk.model()[Library].pending_mounts.is_empty());
    assert_eq!(files(&desk).all(), before);
}

#[test]
fn agy_alias_launch_stages_under_antigravity_and_rejects_mismatched_plan() {
    let (mut desk, _) = a_full_desk();
    let req = req_for("agy", None, None);
    let (_, plan) = run_give_plan(&desk, &req).unwrap();
    assert_eq!(plan.harness.as_str(), "antigravity");
    let staged = run_stage(&mut desk, &plan, Wall::at(0)).unwrap();
    assert_eq!(staged.stage_dir, plan.stage_dir);

    let mut wrong = plan;
    wrong.harness = HarnessId::new("codex").unwrap();
    assert_eq!(run_stage(&mut desk, &wrong, Wall::at(1000)).unwrap_err().code(), ErrorCode::Stale);
}

fn live_pi() -> (Desk, Someone, deckhand_protocol::command::agents::AgentStart) {
    let (mut desk, window, start) = crate::pi::proofs::pi_before_load();
    files(&desk).folder("/home/ada/chats");
    files(&desk).put(skill_file("alpha"), a_skill("alpha", ""));
    rests(&mut desk);
    desk.does(|cx| reads_from(cx, all_five_folders()));
    (desk, window, start)
}

#[test]
fn live_delivery_session_and_atlas_require_the_reporting_child_and_retire_on_exit() {
    use deckhand_protocol::{
        agent::{Integration, NowFact},
        command::{agents::AgentReport, desk::AtlasStart},
        hello::{Client, IntegrationHello},
        text::Secret,
    };
    for atlas in [false, true] {
        let (mut desk, mut window, start) = live_pi();
        if atlas {
            desk.asks(&mut window, AtlasStart {});
        } else {
            desk.asks(&mut window, start);
        }
        rests(&mut desk);
        desk.holder(|h| h.reads_all());
        let child = desk.there.0.borrow().holder.starting()[0];
        let mount = desk.model()[Library].live_mounts.get(&child).expect("live launch pins its own delivery").clone();
        let agent = mount.agent.unwrap();
        let dir = mount.stage_dir.inside("skills").unwrap();
        let launch = desk.there.0.borrow().holder.launch(child);
        assert!(launch.argv.windows(2).any(|w| w == ["--skill", dir.told().as_str()]));
        assert!(files(&desk).get(format!("{}/alpha/SKILL.md", dir.told().as_str())).is_some());
        desk.holder(|h| vec![h.starts(child)]);
        assert!(crate::harness::started(desk.model(), agent).unwrap().chosen.flags.is_empty());
        let state = |desk: &mut Desk, window: &mut Someone| {
            let tools = LibraryTools { place: Some(mount.tool_place.clone()), harness: Some(harness("pi")), model: None, kind: None, trace: None, compare: None };
            run_cmd(desk, window, tools).unwrap().tools.into_iter().find(|r| r.tool.as_str() == "skill:alpha").unwrap().state
        };
        assert_eq!(state(&mut desk, &mut window), ToolState::Configured);
        let report = |digest: Sha256| -> AgentReport {
            let now = Fact::Now(NowFact { turn: false, dialogs: vec![], running: vec![] });
            serde_json::from_value(serde_json::json!({"facts": [now], "delivery_digest": digest})).unwrap()
        };
        assert!(run_cmd(&mut desk, &mut window, report(mount.delivery_digest)).is_err());
        // Knowing the right agent id and digest is not proof of this launch.
        let role = if atlas { AgentRole::Atlas } else { AgentRole::TabAgent };
        let mut unbound = desk.program(Token { caller: Caller::Agent { agent, role }, ..testing::for_agent(1) });
        assert_eq!(run_cmd(&mut desk, &mut unbound, report(mount.delivery_digest)).unwrap_err().code(), ErrorCode::Stale);
        let pid = desk.there.0.borrow().holder.ran.last().unwrap().id();
        let token = launch.env.iter().find_map(|v| v.strip_prefix("DECKHAND_TOKEN=")).unwrap();
        let integration = Integration { harness: harness("pi"), version: line("1.4.0"), tools: vec![], abilities: vec![], failed: None };
        let mut bridge =
            desk.opens(crate::engine::io::Peer::Program { line: vec![pid], ours: None }, Client::Integration(IntegrationHello { token: Secret::new(token.to_owned()), integration })).unwrap();
        assert_eq!(run_cmd(&mut desk, &mut bridge, report(Sha256([0; 32]))).unwrap_err().code(), ErrorCode::Stale);
        assert_eq!(state(&mut desk, &mut window), ToolState::Configured);
        run_cmd(&mut desk, &mut bridge, report(mount.delivery_digest)).unwrap();
        assert_eq!(state(&mut desk, &mut window), ToolState::Loaded);
        let child = if atlas {
            child
        } else {
            use deckhand_protocol::{
                agent::AgentRef,
                command::agents::{AgentRestart, AgentSet, OneAgent},
            };
            let restart = AgentRestart { which: AgentSet::One(OneAgent { agent: AgentRef::Agent(agent) }), losing_work: Some(true) };
            run_cmd(&mut desk, &mut window, restart).unwrap();
            assert!(desk.model()[Library].pending_mounts.is_empty());
            assert_eq!(desk.model()[Library].live_mounts.len(), 1, "preflight must not pin a replacement");
            desk.holder(|h| h.over().into_iter().map(|key| h.says(key)).collect());
            rests(&mut desk);
            desk.holder(|h| h.reads_all());
            let replacement = desk.there.0.borrow().holder.starting()[0];
            assert_ne!(replacement, child);
            assert!(desk.model()[Library].live_mounts.get(&child).is_none());
            assert_eq!(desk.model()[Library].live_mounts.get(&replacement).unwrap().agent, Some(agent));
            assert!(desk.model()[Library].loaded_reports.is_empty());
            desk.holder(|h| vec![h.starts(replacement)]);
            assert_eq!(state(&mut desk, &mut window), ToolState::Configured);
            replacement
        };
        desk.holder(|h| vec![h.ends(child, Some(0))]);
        assert!(desk.model()[Library].live_mounts.is_empty());
        assert!(desk.model()[Library].loaded_reports.is_empty());
        assert_eq!(state(&mut desk, &mut window), ToolState::Configured);
    }
}

#[test]
fn live_delivery_cancel_and_stale_verification_release_before_spawn() {
    for cancel in [true, false] {
        let (mut desk, mut window, start) = live_pi();
        let request = desk.asks(&mut window, start);
        desk.works("Looks { harness");
        desk.works("GatherGive");
        assert_eq!(desk.model()[Library].pending_mounts.len(), 1);
        if cancel {
            desk.asks(&mut window, deckhand_protocol::command::desk::RequestCancel { request });
        } else {
            desk.works("StageGive");
            desk.does(|cx| changed(cx, &[]));
        }
        rests(&mut desk);
        desk.holder(|h| h.reads_all());
        assert!(desk.there.0.borrow().holder.starting().is_empty(), "cancel={cancel}");
        assert!(desk.model()[Library].pending_mounts.is_empty());
        assert!(desk.model()[Library].live_mounts.is_empty());
    }
}

#[test]
fn live_delivery_without_main_stages_project_profiles_but_not_builtins_alone() {
    use deckhand_protocol::command::agents::{AgentPlace, AsSession};
    for custom in [false, true] {
        let (mut desk, _, mut start) = crate::pi::proofs::pi_before_load();
        rests(&mut desk);
        let [site] = projects(&mut desk, [SITE]);
        let mut window = desk.window();
        if custom {
            files(&desk).put(format!("{SITE}/.deckhand/agents/reader.md"), "---\ndescription: Project reader\nmode: read-only\n---\nOnly this project.\n");
        }
        desk.does(|cx| reads_from(cx, Folders::default()));
        start.place = AgentPlace::Session(AsSession { project: Some(site) });
        desk.asks(&mut window, start);
        rests(&mut desk);
        desk.holder(|h| h.reads_all());
        let starting = desk.there.0.borrow().holder.starting();
        assert_eq!(starting.len(), 1, "{:?}", desk.hears(&mut window));
        let child = starting[0];
        let mount = desk.model()[Library].live_mounts.get(&child);
        assert_eq!(mount.is_some(), custom);
        if let Some(mount) = mount {
            assert_eq!(mount.project, Some(site));
            let path = mount.stage_dir.inside("agents/reader.md").unwrap();
            assert!(String::from_utf8(files(&desk).get(String::from(path)).unwrap()).unwrap().contains("Only this project."));
        }
    }
}

#[test]
fn live_delivery_tab_close_ends_each_wait_with_its_own_refusal() {
    use deckhand_protocol::command::{
        agents::{AgentPlace, AgentStart, AsTab},
        desk::TabClose,
    };
    for phase in ["GatherGive", "VerifyDelivery", "StageGive"] {
        let (mut desk, mut window, mut start) = live_pi();
        desk.does(|cx| {
            let session = crate::sessions::begin(cx, false);
            crate::sessions::works_in(cx, session, crate::workspace::OpenIn { folder: place("/home/ada/chats"), project: None, alone: true });
            start.place = AgentPlace::Tab(AsTab { session: Some(session), reason: None });
        });
        desk.watch(&mut window, &[ViewName::Tabs]);
        let request = desk.asks(&mut window, start);
        desk.works("Looks { harness");
        if phase != "GatherGive" {
            desk.works("GatherGive");
        }
        if phase == "VerifyDelivery" {
            desk.works("StageGive");
        }
        assert!(desk.is_at_work(phase));
        desk.hears(&mut window);
        let tab = *window.views.views().tabs.as_ref().unwrap().0.keys().next().unwrap();
        desk.asks(&mut window, TabClose { tab, comments: None, unsaved: None });
        assert!(desk.model()[crate::sessions::Sessions].tab(tab).is_err(), "tab must close");
        if phase == "StageGive" {
            // The writer must stop before its pin is released, even on tab close.
            assert_eq!(desk.model()[Library].pending_mounts.len(), 1);
            desk.works(phase);
        }
        let why = desk
            .hears(&mut window)
            .into_iter()
            .find_map(|m| match m {
                CoreMessage::Finished(f) if f.id == request => Some(f.answer.read::<AgentStart>().unwrap_err()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{phase}: the caller is still waiting"));
        assert_eq!((why.code(), why.message()), (ErrorCode::Cancelled, "Its tab was closed."), "{phase}");
        assert!(desk.model()[Library].pending_mounts.is_empty());
        assert!(!desk.is_at_work("VerifyDelivery") || phase == "VerifyDelivery");
        rests(&mut desk);
        if phase == "GatherGive" {
            assert!(desk.model()[Library].give_reservation_seq.get(&()).is_none());
        }
        desk.holder(|h| h.reads_all());
        assert!(desk.there.0.borrow().holder.starting().is_empty());
    }
}

#[test]
fn live_delivery_claude_never_reinjects_withheld_builtins() {
    for count in [0, 1, 4] {
        let (mut desk, mut window, mut start) = crate::pi::proofs::pi_before_load();
        let disk = files(&desk);
        disk.folder("/home/ada/chats");
        disk.put("/usr/bin/claude", "");
        disk.mode("/usr/bin/claude", 0o755);
        let version = desk.model().engine.setup().installed.as_ref().unwrap();
        let plugin = if cfg!(target_os = "macos") { "Deckhand Core.app/Contents/Resources/integrations/claude-code" } else { "claude-code" };
        let root = format!("{}/v2/core/{}/{plugin}", data_dir(&desk).told().as_str(), version.as_str());
        disk.put(format!("{root}/.claude-plugin/plugin.json"), "{}");
        for (i, name) in ["reviewer", "worker", "researcher", "simplifier"].iter().enumerate() {
            disk.put(format!("{root}/agents/{name}.md"), "---\ndescription: Shipped\n---\nShipped body");
            if i < count {
                disk.put(profile_file(&format!(".archived/{name}")), "archived");
            }
        }
        rests(&mut desk);
        desk.does(|cx| reads_from(cx, all_five_folders()));
        start.harness = harness("claude");
        desk.asks(&mut window, start);
        rests(&mut desk);
        desk.holder(|h| h.reads_all());
        let children = desk.there.0.borrow().holder.starting();
        assert_eq!(children.len(), 1, "{:?}", desk.hears(&mut window));
        let child = children[0];
        let argv = desk.there.0.borrow().holder.launch(child).argv;
        assert_eq!(argv.windows(2).any(|pair| pair[0] == "--agents" && pair[1].contains("reviewer")), count == 0, "{count} archived");
        let mount = desk.model()[Library].live_mounts.get(&child);
        assert_eq!(mount.is_some(), count > 0);
        if let Some(mount) = mount {
            assert_eq!(mount.delivered_tools.len(), 4 - count);
            assert!(!mount.delivered_tools.contains(&line("subagent:reviewer")));
        }
    }
}

#[test]
fn live_delivery_busy_again_before_lookup_finishes_defers_without_preparing() {
    use deckhand_protocol::{
        agent::{AgentRef, NowFact},
        command::agents::{AgentRestart, AgentSet, OneAgent},
    };
    let (mut desk, mut window, start) = live_pi();
    desk.asks(&mut window, start);
    rests(&mut desk);
    desk.holder(|h| h.reads_all());
    let child = desk.there.0.borrow().holder.starting()[0];
    desk.holder(|h| vec![h.starts(child)]);
    let agent = desk.model()[Library].live_mounts.get(&child).unwrap().agent.unwrap();
    let turn = |desk: &mut Desk, turn| {
        let facts = vec![Fact::Now(NowFact { turn, running: vec![], dialogs: vec![] })];
        desk.does(|cx| drop(activity::saw(cx, agent, child, Seen { began: None, conversation: None, facts }).unwrap()));
    };
    let id = &crate::harness::started(desk.model(), agent).unwrap().conversation.as_ref().unwrap().local;
    files(&desk).put(format!("{HOME}/.pi/agent/sessions/--chats--/2026-01-02T03-04-05-000Z_{id}.jsonl"), format!("{{\"type\":\"session\",\"id\":\"{id}\",\"cwd\":\"/home/ada/chats\"}}\n"));
    turn(&mut desk, true);
    turn(&mut desk, false);
    desk.hears(&mut window);
    desk.asks(&mut window, AgentRestart { which: AgentSet::One(OneAgent { agent: AgentRef::Agent(agent) }), losing_work: None });
    assert_eq!(desk.reply::<AgentRestart>(&mut window).now, [agent]);
    turn(&mut desk, true);
    desk.works("Looks { harness");
    assert!(!desk.is_at_work("GatherGive"), "a new turn wins before any library preparation");
    turn(&mut desk, false);
    desk.later(Duration::ZERO);
    desk.works("Looks { harness");
    assert!(desk.is_at_work("GatherGive"), "the same restart proceeds once idle");
    // A second turn wins during gather, even if its snapshot is now stale.
    turn(&mut desk, true);
    desk.does(|cx| changed(cx, &[]));
    desk.works("GatherGive");
    assert!(!desk.is_at_work("StageGive"));
    turn(&mut desk, false);
    desk.later(Duration::ZERO);
    desk.works("Looks { harness");
    desk.works("GatherGive");
    assert!(desk.is_at_work("StageGive"));
}
