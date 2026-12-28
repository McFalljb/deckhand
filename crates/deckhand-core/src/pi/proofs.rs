//! Deterministic proofs for Pi's adapter, integration, models, prompt runtime, rename, and
//! handoff copy identity.

use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Duration,
};

use deckhand_holder_wire::{ChildKey, launch::Size};
use deckhand_protocol::{
    activity::{ActivityState, Exit, Reporter},
    agent::{
        Confinement, ConversationFact, DialogClosedFact, DialogOpenedFact, Fact, Integration, IntegrationAbility, NewsItem, NowFact, TaskBeganFact, TaskEndedFact, TaskKind, TurnBeganFact, TurnEnd,
        TurnEndedFact, WaitsFor,
    },
    caller::{AgentRole, Caller, Placement},
    command::{
        agents::{AgentExtension, AgentPlace, AgentReport, AgentRestart, AgentSet, AgentStart, AgentStarted, AsSession, OfferKind, OneAgent},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    hello::{Client as HelloClient, IntegrationHello},
    id::{AgentId, ConversationId, SessionId, TabId},
    message::{Call, CallWhat, CoreMessage, Final, GivePrompt, Said, SetTitle},
    number::Count,
    policy::Reach,
    text::{HarnessId, Line, Text},
    version::Release,
    view::ViewName,
};
use serde_json::json;

use super::{
    ATLAS_SKILL, BOOT_WAIT, MODELS_WIRE_MAX, ModelEntry, Origin, PI, PI_MIN_VERSION, PI_NAME_MAX, Pi, PromptOutcome, START_WAIT, Started, adopt_needs, catalog, core_key_build, discover_integration,
    handoff_copy_id, handoff_copy_uuid, is_plain_name, is_rename_offered, is_valid_model_id, is_valid_thinking, is_version_too_old, join_model, load_integration, load_list, merge_models, park_prompt,
    parse_list_models, parse_settings_models, prompt_state, read_settings_models, record_start, resolve_link, set_integration, split_model, validate_rename,
};
use crate::{
    activity::{self, Known, New, Title},
    engine::{
        Cx, Event, Outcome, Step, Unasked,
        io::{Peer, Where, files::Id as FileId},
        testing::{Desk, Ends, Heard, Someone, always, program},
        tokens::{self, Gets, Token},
    },
    harness::{self, Applied, Chosen, Do, From as ChoiceFrom, Harness, Own, Program, Ready, Talk, Tools, Wish},
    launch::{self, Looked, Owner},
    model::place::{Place, Words},
    policy::{self, Origin as PolicyOrigin, StartedBy},
    workspace,
};

// ---- model parsing & thinking levels (pi_models_test.odin)

#[test]
fn split_and_join_model_preserve_colon_tags_and_provider_colons() {
    assert_eq!(split_model("ollama/llama3:8b"), ("ollama/llama3:8b".into(), None));
    assert_eq!(split_model("ollama/llama3:8b:high"), ("ollama/llama3:8b".into(), Some("high".into())));
    assert_eq!(split_model("custom:provider/model"), ("custom:provider/model".into(), None));
    assert_eq!(split_model("custom:provider/model:XHIGH"), ("custom:provider/model".into(), Some("xhigh".into())));
    assert_eq!(split_model("anthropic/claude-opus-4-6:Minimal"), ("anthropic/claude-opus-4-6".into(), Some("minimal".into())));
    assert_eq!(split_model("anthropic/claude-opus-4-6:notalevel"), ("anthropic/claude-opus-4-6:notalevel".into(), None));
    assert_eq!(split_model("just-a-name:high"), ("just-a-name:high".into(), None));
    assert_eq!(split_model("   "), (String::new(), None));

    assert_eq!(join_model("ollama/llama3:8b", Some("high")), "ollama/llama3:8b:high");
    assert_eq!(join_model("ollama/llama3:8b", None), "ollama/llama3:8b");
    assert_eq!(join_model("ollama/llama3:8b", Some("  ")), "ollama/llama3:8b");
    assert_eq!(join_model("", Some("high")), "");
    assert_eq!(join_model("   ", Some("low")), "");

    assert!(is_valid_thinking("off"));
    assert!(is_valid_thinking("XHIGH"));
    assert!(!is_valid_thinking("turbo"));

    assert!(is_valid_model_id("anthropic/claude-sonnet-4-5"));
    assert!(is_valid_model_id("ollama/llama3:8b"));
    assert!(!is_valid_model_id("noslash"));
    assert!(!is_valid_model_id("/leading"));
    assert!(!is_valid_model_id("trailing/"));
    assert!(!is_valid_model_id("a/b c"));
    assert!(!is_valid_model_id(&format!("a/{}", "x".repeat(260))));
}

#[test]
fn parse_list_models_skips_banner_deduplicates_and_upgrades_thinking() {
    let output = "\
Warning: using experimental provider
some random banner line with six words yes yes
provider        model                       context  max-out  thinking  images
--------------  --------------------------  -------  -------  --------  ------
anthropic       claude-opus-4-6             200k     32k      no        yes
anthropic       claude-opus-4-6             200k     32k      yes       yes
ollama          llama3:8b                   128k     8k       no        no
bad             row                         only     four
openai          gpt-5                       128k     16k      maybe     yes
openai          o3                          200k     100k     YES       NO
";
    let parsed = parse_list_models(output);
    assert_eq!(
        parsed,
        vec![
            ModelEntry { id: "anthropic/claude-opus-4-6".into(), thinking: true },
            ModelEntry { id: "ollama/llama3:8b".into(), thinking: false },
            ModelEntry { id: "openai/o3".into(), thinking: true },
        ]
    );
}

#[test]
fn merge_models_prioritizes_default_then_enabled_then_sorted_cli_extras() {
    let priority = vec![ModelEntry { id: "anthropic/claude-opus-4-6".into(), thinking: false }, ModelEntry { id: "ollama/llama3:8b".into(), thinking: false }];
    let cli = vec![
        ModelEntry { id: "z-provider/z-model".into(), thinking: false },
        ModelEntry { id: "a-provider/a-model".into(), thinking: true },
        ModelEntry { id: "anthropic/claude-opus-4-6".into(), thinking: true },
    ];
    let merged = merge_models(&priority, &cli);
    let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["anthropic/claude-opus-4-6", "ollama/llama3:8b", "a-provider/a-model", "z-provider/z-model"]);
    // Thinking upgraded from CLI entry while preserving priority order.
    assert!(merged[0].thinking);
    assert!(!merged[1].thinking);
    assert!(merged[2].thinking);
    assert!(merged.len() <= MODELS_WIRE_MAX);
}

#[test]
fn parse_and_read_settings_models_handles_json5_skips_globs_and_ignores_secret_files() {
    let raw = r#"
    {
        // line comment with https://example.com
        "defaultProvider": "anthropic",
        "defaultModel": "claude-opus-4-6:high",
        /* block comment */
        "enabledModels": [
            "anthropic/*",
            "openai/gpt-?",
            "ollama/llama3:8b",
            "openai/gpt-5:low",
            "https://not-a-model/x",
        ],
    }
    "#;
    let parsed = parse_settings_models(raw.as_bytes()).expect("settings parse");
    assert_eq!(parsed.default_model.as_deref(), Some("anthropic/claude-opus-4-6"));
    let ids: Vec<&str> = parsed.entries.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["anthropic/claude-opus-4-6", "ollama/llama3:8b", "openai/gpt-5"]);
    assert!(parsed.entries[0].thinking);
    assert!(!parsed.entries[1].thinking);
    assert!(parsed.entries[2].thinking);

    let desk = Desk::new();
    let files_arc = desk.there.0.borrow().files.clone();
    files_arc.put("/fake/home/.pi/agent/settings.json", raw);
    // Secret/auth files beside settings.json are never read.
    files_arc.put("/fake/home/.pi/agent/auth.json", concat!(r#"{"api"#, r#"Key":"unused"}"#));
    files_arc.put("/fake/home/.pi/agent/models.json", r#"{"models":[{"id":"secret/model"}]}"#);
    let mut files = desk.there.0.borrow().files.files();
    let got = read_settings_models(&mut files, &Place::new("/fake/home/.pi/agent").unwrap()).expect("reads settings.json");
    assert_eq!(got.default_model.as_deref(), Some("anthropic/claude-opus-4-6"));
    assert_eq!(got.entries.len(), 3);

    for hex in ["0x2a", "-0XAf", "+0x123456789abcdef0123456789abcdef0"] {
        let json = format!("{{other:[{hex}/*comment*/],enabledModels:['local/0x1']}}");
        assert_eq!(parse_settings_models(json.as_bytes()).unwrap().entries[0].id, "local/0x1");
    }
    for bad in ["0x", "-0X", "0x1g", "+0x1.2", "0x1 2", "10x1"] {
        assert!(parse_settings_models(format!("{{other:{bad}}}").as_bytes()).is_none());
    }
    // Real JSON5: unquoted keys and single-quoted strings (matching v1 JSON5 settings).
    let json5_raw = "{defaultProvider:'ollama',defaultModel:'llama3:8b',enabledModels:['openai/gpt-5:high', 'anthropic/claude-sonnet-4-5',],}";
    let json5 = parse_settings_models(json5_raw.as_bytes()).expect("real json5 settings parse");
    assert_eq!(json5.default_model.as_deref(), Some("ollama/llama3:8b"));
    let json5_ids: Vec<&str> = json5.entries.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(json5_ids, vec!["ollama/llama3:8b", "openai/gpt-5", "anthropic/claude-sonnet-4-5"]);
    assert!(!json5.entries[0].thinking);
    assert!(json5.entries[1].thinking);
}

// ---- integration manifest, stamping, link resolution, version gate & needs (pi_integration_test.odin)

#[test]
fn extension_name_version_and_core_origin_rules() {
    assert!(is_plain_name("deckhand"));
    assert!(is_plain_name("prompt-editor_v1.2"));
    assert!(!is_plain_name(""));
    assert!(!is_plain_name(".hidden"));
    assert!(!is_plain_name("../escape"));
    assert!(!is_plain_name("sub/dir"));

    assert!(is_version_too_old(Some(Release { major: 1, minor: 3, patch: 9 })));
    assert!(!is_version_too_old(Some(PI_MIN_VERSION)));
    assert!(!is_version_too_old(Some(Release { major: 2, minor: 0, patch: 0 })));
    assert!(!is_version_too_old(None));

    assert_ne!(core_key_build("1.2.3-abcdef012345"), None);
    assert_eq!(core_key_build("1.2.3-short"), None);
    assert_eq!(core_key_build("1.2.3-000000000000"), None);

    let version_dir = Place::new("/fake/data/v2/core/1.2.3-abcdef012345/integrations/pi").unwrap();
    let (given_v, origin_v, build_v) = resolve_link(&version_dir, None, false);
    assert_eq!(origin_v, Origin::Version);
    assert_eq!(given_v, version_dir);
    assert_ne!(build_v, 0);

    let (given_l, origin_l, build_l) = resolve_link(&version_dir, Some("1.2.3-abcdef012345"), false);
    assert_eq!(origin_l, Origin::Link);
    assert_eq!(String::from(given_l), "/fake/data/v2/core/chosen/current/integrations/pi");
    assert_eq!(build_l, build_v);

    // Trial core MUST stay pinned to its versioned folder (`Origin::Version`), never `chosen/current`.
    let (given_t, origin_t, build_t) = resolve_link(&version_dir, Some("1.2.3-abcdef012345"), true);
    assert_eq!(origin_t, Origin::Version);
    assert_eq!(given_t, version_dir);
    assert_eq!(build_t, build_v);

    let dev_dir = Place::new("/fake/dev/integrations/pi").unwrap();
    let (given_o, origin_o, build_o) = resolve_link(&dev_dir, None, false);
    assert_eq!(origin_o, Origin::Other);
    assert_eq!(given_o, dev_dir);
    assert_eq!(build_o, 0);
}

fn put_fake_integration(desk: &Desk, root: &str) {
    let files = desk.there.0.borrow().files.clone();
    files.put(
        format!("{root}/extensions.json"),
        r#"{
            "extensions": [
                {"name": "deckhand", "required": true, "default": true, "does": "Core bridge"},
                {"name": "../escape", "required": false, "default": true, "does": "Bad path"},
                {"name": "missing-dir", "required": false, "default": true, "does": "Not on disk"},
                {"name": "prompt-editor", "required": false, "default": true, "does": "Editor"},
                {"name": "voice-input", "required": false, "default": false, "does": "Voice"}
            ]
        }"#,
    );
    files.put(format!("{root}/extensions/deckhand/index.ts"), "export default 1;");
    files.put(format!("{root}/extensions/prompt-editor/index.ts"), "export default 2;");
    files.put(format!("{root}/extensions/voice-input/index.ts"), "export default 3;");
    files.put(format!("{root}/lib/bridge.ts"), "export const v = 1;");
    files.put(format!("{root}/skills/{ATLAS_SKILL}/SKILL.md"), "# Atlas skill");
    files.put(format!("{root}/extensions/deckhand/node_modules/pkg/index.js"), "ignored");
    files.put(format!("{root}/extensions/deckhand/test/spec.ts"), "ignored");
}

#[test]
fn integration_manifest_stamp_link_resolution_and_adopt_needs() {
    let mut desk = Desk::new();
    let dir_str = "/fake/data/v2/core/1.5.0-aabbccddeeff/integrations/pi";
    let dir = Place::new(dir_str).unwrap();
    put_fake_integration(&desk, dir_str);

    let integ = {
        let mut files = desk.there.0.borrow().files.files();
        load_integration(&mut files, &dir, Some("1.5.0-aabbccddeeff"), false).expect("integration loads")
    };
    assert_eq!(integ.origin, Origin::Link);
    assert_eq!(String::from(integ.given.clone()), "/fake/data/v2/core/chosen/current/integrations/pi");
    let names: Vec<&str> = integ.extensions.iter().map(|e| e.name.as_str()).collect();
    // Skips `../escape` and `missing-dir`; keeps manifest order.
    assert_eq!(names, vec!["deckhand", "prompt-editor", "voice-input"]);
    assert!(integ.has_atlas_skill);
    assert_ne!(integ.stamp, 0);

    // Changing an ignored file (node_modules/test) does NOT change stamp; changing lib/ DOES.
    desk.there.0.borrow().files.put(format!("{dir_str}/extensions/deckhand/test/spec.ts"), "changed test");
    let integ_same = {
        let mut files = desk.there.0.borrow().files.files();
        load_integration(&mut files, &dir, Some("1.5.0-aabbccddeeff"), false).unwrap()
    };
    assert_eq!(integ.stamp, integ_same.stamp);

    desk.there.0.borrow().files.put(format!("{dir_str}/lib/bridge.ts"), "export const v = 2;");
    let integ_changed = {
        let mut files = desk.there.0.borrow().files.files();
        load_integration(&mut files, &dir, Some("1.5.0-aabbccddeeff"), false).unwrap()
    };
    assert_ne!(integ.stamp, integ_changed.stamp);

    // Watch folders cover the integration root (for extensions.json), extensions/, and lib/.
    // Load list respects Pi >= 1.4.0 and omits `-e` for Pi < 1.4.0.
    desk.does(|cx| set_integration(cx, Some(integ.clone())));
    let empty_choices = BTreeMap::new();
    let list_ok = load_list(&integ, &empty_choices, Some(PI_MIN_VERSION));
    assert_eq!(list_ok.args, vec!["-e", "/fake/data/v2/core/chosen/current/integrations/pi/extensions/deckhand", "-e", "/fake/data/v2/core/chosen/current/integrations/pi/extensions/prompt-editor"]);
    let list_old = load_list(&integ, &empty_choices, Some(Release { major: 1, minor: 3, patch: 9 }));
    assert!(list_old.args.is_empty());

    // adopt_needs matrix: returns `(needs_reload, needs_restart)`.
    let link_saved = Started { extras: 1, names: 100, stamp: 1, origin: Origin::Link, build: 10, child: None };
    assert_eq!(adopt_needs(&link_saved, Origin::Link, 10, 2, 100), (true, false));
    assert_eq!(adopt_needs(&link_saved, Origin::Link, 10, 1, 100), (false, false));
    // Extension names changed -> always restart even on Link.
    assert_eq!(adopt_needs(&link_saved, Origin::Link, 10, 1, 200), (false, true));
    // Version + different build -> restart.
    let ver_saved = Started { extras: 1, names: 100, stamp: 1, origin: Origin::Version, build: 10, child: None };
    assert_eq!(adopt_needs(&ver_saved, Origin::Version, 11, 1, 100), (false, true));
    assert_eq!(adopt_needs(&ver_saved, Origin::Version, 10, 1, 100), (false, false));
    // Unknown with installed core -> restart.
    let unk_saved = Started { extras: 0, names: 0, stamp: 0, origin: Origin::Unknown, build: 0, child: None };
    assert_eq!(adopt_needs(&unk_saved, Origin::Link, 10, 1, 100), (false, true));
    // Other with changed stamp -> restart.
    let other_saved = Started { extras: 1, names: 100, stamp: 1, origin: Origin::Other, build: 0, child: None };
    assert_eq!(adopt_needs(&other_saved, Origin::Other, 0, 2, 100), (false, true));
}

#[test]
fn trial_core_pins_version_dir_and_symlinks_are_rejected() {
    let desk = Desk::new();
    let files_arc = desk.there.0.borrow().files.clone();
    let ver = "1.6.0-abcdef123456";
    let real_pi = format!("/fake/data/v2/core/{ver}/pi");
    put_fake_integration(&desk, &real_pi);
    files_arc.link("/fake/data/v2/core/chosen/current", format!("/fake/data/v2/core/{ver}"));

    // Non-trial core discovers via `v2/core/chosen/current`.
    let mut files = desk.there.0.borrow().files.files();
    let normal = discover_integration(&mut files, &Place::new("/fake/data").unwrap(), "linux", Some(ver), None, false).expect("normal discovers");
    assert_eq!(normal.origin, Origin::Link);
    assert_eq!(String::from(normal.given), "/fake/data/v2/core/chosen/current/pi");

    // Trial core stays pinned directly to its versioned folder (`Origin::Version`).
    let trial = discover_integration(&mut files, &Place::new("/fake/data").unwrap(), "linux", Some(ver), None, true).expect("trial discovers");
    assert_eq!(trial.origin, Origin::Version);
    assert_eq!(String::from(trial.given), real_pi);

    // Symlinked integration root is rejected.
    files_arc.link("/fake/sym-root", &real_pi);
    assert!(load_integration(&mut files, &Place::new("/fake/sym-root").unwrap(), None, false).is_none());

    // Symlinked `extensions.json` is rejected.
    let sym_manifest = "/fake/sym-manifest";
    files_arc.put(format!("{sym_manifest}/extensions/deckhand/index.ts"), "x");
    files_arc.put("/fake/ext-manifest.json", r#"{"extensions":[{"name":"deckhand","required":true,"default":true,"does":"Core"}]}"#);
    files_arc.link(format!("{sym_manifest}/extensions.json"), "/fake/ext-manifest.json");
    assert!(load_integration(&mut files, &Place::new(sym_manifest).unwrap(), None, false).is_none());

    // Symlinked `extensions/` directory is rejected.
    let sym_exts_dir = "/fake/sym-exts-dir";
    files_arc.put(format!("{sym_exts_dir}/extensions.json"), r#"{"extensions":[{"name":"deckhand","required":true,"default":true,"does":"Core"}]}"#);
    files_arc.link(format!("{sym_exts_dir}/extensions"), format!("{real_pi}/extensions"));
    assert!(load_integration(&mut files, &Place::new(sym_exts_dir).unwrap(), None, false).is_none());

    // Symlinked individual extension directory is skipped (never accepted as bundled code).
    let sym_one_ext = "/fake/sym-one-ext";
    files_arc.put(
        format!("{sym_one_ext}/extensions.json"),
        r#"{"extensions":[{"name":"deckhand","required":true,"default":true,"does":"Core"},{"name":"sneaky","required":false,"default":true,"does":"Symlink"}]}"#,
    );
    files_arc.put(format!("{sym_one_ext}/extensions/deckhand/index.ts"), "ok");
    files_arc.put("/fake/outside-ext/index.ts", "evil");
    files_arc.link(format!("{sym_one_ext}/extensions/sneaky"), "/fake/outside-ext");
    // Symlinked Atlas skill is also ignored.
    files_arc.put("/fake/outside-skill/SKILL.md", "# fake");
    files_arc.link(format!("{sym_one_ext}/skills/{ATLAS_SKILL}"), "/fake/outside-skill");
    let loaded = load_integration(&mut files, &Place::new(sym_one_ext).unwrap(), None, false).expect("loads real ext only");
    let names: Vec<&str> = loaded.extensions.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, vec!["deckhand"]);
    assert!(!loaded.has_atlas_skill);
}

#[test]
fn agent_extension_command_persists_updates_settings_view_and_marks_restart_need() {
    let mut desk = Desk::with_adapters();
    let dir_str = "/fake/dev/integrations/pi";
    let dir = Place::new(dir_str).unwrap();
    put_fake_integration(&desk, dir_str);
    let integ = {
        let mut files = desk.there.0.borrow().files.files();
        load_integration(&mut files, &dir, None, false).unwrap()
    };
    desk.does(|cx| set_integration(cx, Some(integ.clone())));

    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    desk.does(|cx| record_start(cx, agent, Some(PI_MIN_VERSION)));
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Extensions), None);

    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Settings]);
    let _ = desk.heard(&mut window);

    // Enable optional extension `voice-input`.
    desk.asks(&mut window, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("voice-input").unwrap(), on: true });
    assert_eq!(desk.heard(&mut window), vec![Heard::Done]);

    // Running Pi agent now needs a restart for Extensions (`Some(true)`).
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Extensions), Some(true));

    // Settings view reflects `voice-input` = on and `prompt-editor` = on.
    let settings = window.views.views().settings.as_ref().expect("settings view");
    let rows: Vec<(&str, bool)> = settings.extensions.iter().map(|r| (r.extension.as_str(), r.on)).collect();
    assert_eq!(rows, vec![("prompt-editor", true), ("voice-input", true)]);

    // Required or unknown extensions are refused.
    desk.asks(&mut window, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("deckhand").unwrap(), on: false });
    assert!(matches!(desk.heard(&mut window).as_slice(), [Heard::Refused(ErrorCode::BadArguments)]));

    desk.asks(&mut window, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("nope").unwrap(), on: true });
    assert!(matches!(desk.heard(&mut window).as_slice(), [Heard::Refused(ErrorCode::BadArguments)]));

    // Non-user (agent) caller is refused.
    let mut caller = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    desk.asks(&mut caller, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("voice-input").unwrap(), on: false });
    assert!(matches!(desk.heard(&mut caller).as_slice(), [Heard::Refused(ErrorCode::UserOnly)]));

    // Choice survives restart in `pi_extensions`.
    desk.restart(Ends::PowerCut);
    desk.does(|cx| set_integration(cx, Some(integ)));
    assert_eq!(desk.model()[Pi].extensions.get(&Line::new("voice-input").unwrap()), Some(&true));
    let exts = PI.extensions(desk.model());
    assert!(exts.iter().any(|r| r.extension.as_str() == "voice-input" && r.on));
}

// ---- PiAdapter::plan & Harness::find

#[test]
fn plan_builds_args_for_confinement_model_tags_copy_and_atlas() {
    let mut desk = Desk::new();
    let dir_str = "/fake/dev/integrations/pi";
    let dir = Place::new(dir_str).unwrap();
    put_fake_integration(&desk, dir_str);
    let integ = {
        let mut files = desk.there.0.borrow().files.files();
        load_integration(&mut files, &dir, None, false).unwrap()
    };
    desk.does(|cx| set_integration(cx, Some(integ)));

    let base_wish = |talk: Talk, by: StartedBy| Wish {
        agent: AgentId::here(1),
        owner: Owner::Tab(TabId::here(1)),
        session: Some(SessionId::here(1)),
        harness: HarnessId::new("pi").unwrap(),
        by,
        by_hand: true,
        gives_flags: false,
        unwatched: false,
        use_default_for_now: false,
        warned: vec![],
        project: None,
        folder: Place::new("/fake/work").unwrap(),
        placement: Placement::Host,
        title: None,
        talk,
        atlas: None,
        anew: false,
        chosen: Chosen::default(),
        picked: None,
        prompt: None,
        tools: vec![],
        size: Some(Size { columns: 80, rows: 24, width: 0, height: 0 }),
    };

    let program = Program { at: Place::new("/fake/bin/pi").unwrap(), is: FileId { dev: 1, ino: 1, born: 0 }, version: Some(PI_MIN_VERSION) };
    let way = &PI.facts().ways[0];

    // 1. ReadOnly job: `--tools read,grep,find,ls --exclude-tools mcp__* --no-mcp`, confinement=ReadOnly, shell=false.
    let wish = base_wish(Talk::New, StartedBy::User { role: AgentRole::Job, asked: None });
    let applied = Applied { model: Some((Line::new("ollama/llama3:8b:high").unwrap(), ChoiceFrom::Said)), ..Applied::default() };
    let own: Own = PI
        .plan(&Ready {
            model: desk.model(),
            wish: &wish,
            applied: &applied,
            way,
            program: &program,
            account: None,
            prompt: None,
            conversation_file: None,
            confine: Confinement::ReadOnly,
            shell: false,
            tools: None,
            data: desk.model().engine.data(),
            installed: None,
            fresh: "11111111-1111-4111-8111-111111111111",
        })
        .expect("plan succeeds");
    assert_eq!(own.confinement, Confinement::ReadOnly);
    assert!(!own.shell);
    assert!(own.args.windows(2).any(|w| w == ["--model", "ollama/llama3:8b"]));
    assert!(own.args.windows(2).any(|w| w == ["--thinking", "high"]));
    assert!(own.args.windows(2).any(|w| w == ["--tools", "read,grep,find,ls"]));
    assert!(own.args.windows(2).any(|w| w == ["--exclude-tools", "mcp__*"]));
    assert!(own.args.iter().any(|a| a == "--no-mcp"));
    assert!(own.sets.is_empty());

    // 2. CopyOf + Atlas skill + no-shell without ReadOnly.
    let source = ConversationId::named("22222222-2222-4222-8222-222222222222").unwrap();
    let mut wish_atlas = base_wish(Talk::CopyOf(source), StartedBy::User { role: AgentRole::Atlas, asked: None });
    let source_file = Place::new("/fake/home/session.jsonl").unwrap();
    let fork = "33333333-3333-4333-8333-333333333333";
    wish_atlas.atlas = Some(Box::new(harness::AtlasLaunch {
        session_dir: Place::new("/fake/home").unwrap(),
        source: Some(source_file.clone()),
        fork_id: Some(ConversationId::named(fork).unwrap()),
        extra_args: vec!["--append-system-prompt".into(), "/fake/ATLAS.md".into()],
    }));
    let atlas_ready = Ready {
        model: desk.model(),
        wish: &wish_atlas,
        applied: &Applied::default(),
        way,
        program: &program,
        account: None,
        prompt: None,
        conversation_file: Some(&source_file),
        confine: Confinement::None,
        shell: false,
        tools: None,
        data: desk.model().engine.data(),
        installed: None,
        fresh: fork,
    };
    let own_atlas = PI.plan(&atlas_ready).expect("atlas plan succeeds");
    assert!(!own_atlas.shell);
    assert!(own_atlas.args.windows(2).any(|w| w == ["--session-dir", "/fake/home"]));
    assert!(own_atlas.args.windows(2).any(|w| w == ["--fork", "/fake/home/session.jsonl"]));
    assert!(own_atlas.args.windows(2).any(|w| w == ["--session-id", fork]));
    assert!(own_atlas.args.windows(2).any(|w| w == ["--append-system-prompt", "/fake/ATLAS.md"]));
    assert!(own_atlas.args.windows(2).any(|w| w == ["--tools", "read,grep,find,ls,edit,write"]));
    assert!(own_atlas.args.windows(2).any(|w| w == ["--skill", "/fake/dev/integrations/pi/skills/deckhand-desk"]));

    let stage = Place::new("/stage/fallback 2").unwrap();
    let args = ["--skill", "/stage/fallback 2/skills", "--prompt-template", "/stage/fallback 2/prompts/check.md"].map(String::from);
    let env = [("DECKHAND_PI_SKILL_DIRS".into(), r#"["/stage/fallback 2/skills","/stage/fallback 2/explicit"]"#.into()), ("DECKHAND_TOOLS_OFF".into(), r#"["prompt:pi:check"]"#.into())];
    let library = harness::LaunchInputs { stage_dir: &stage, args: &args, env: &env, codex_skills_catalog: None, delivery_digest: deckhand_protocol::text::Sha256([4; 32]) };
    let staged = PI.plan_with_library(&atlas_ready, &library).unwrap();
    assert_eq!(staged.args, [own_atlas.args.as_slice(), &args].concat());
    assert!(!staged.shell);
    assert!(env.iter().all(|(k, v)| staged.sets[k].as_ref() == Some(v)));
    let mut job = launch::Spec {
        program: program.at.clone(),
        folder: wish.folder.clone(),
        args: ["--no-mcp", "--", "--tools bash"].map(String::from).into(),
        env: launch::Env { is_for: launch::For::Nobody { path: None, passes: vec![] }, sets: [("PI_KIT_READONLY".into(), Some("1".into()))].into() },
    };
    for bad in [["--skill", "/stage/fallback 2/explicit"], ["--tools", "bash"], ["--prompt-template", "/stage/fallback 2/prompts/../other.md"]] {
        assert!(super::give_job(&mut job, &harness::LaunchInputs { args: &bad.map(String::from), ..library }).is_err());
    }
    assert!(super::give_job(&mut job, &harness::LaunchInputs { env: &[("PI_CODING_AGENT_DIR".into(), "/other".into())], ..library }).is_err());
    super::give_job(&mut job, &library).unwrap();
    assert_eq!(job.args, ["--no-mcp", "--skill", "/stage/fallback 2/skills", "--prompt-template", "/stage/fallback 2/prompts/check.md", "--", "--tools bash"]);
    assert!(matches!(&job.env.is_for, launch::For::Nobody { passes, .. } if passes.is_empty()));
    assert_eq!(job.env.sets.len(), env.len() + 1);
    assert_eq!(job.env.sets["PI_KIT_READONLY"].as_deref(), Some("1"));

    // 3. GoesOn with `From::Before` preserves Pi's own model (omits `--model`) and passes `--session <file>`.
    let existing = ConversationId::named("44444444-4444-4444-8444-444444444444").unwrap();
    let transcript = Place::new("/fake/home/.pi/agent/sessions/--work--/2026-01-02_44444444-4444-4444-8444-444444444444.jsonl").unwrap();
    let wish_go = base_wish(Talk::GoesOn { conversation: existing, began: None, or_new: false }, StartedBy::User { role: AgentRole::TabAgent, asked: None });
    let applied_before = Applied { model: Some((Line::new("anthropic/claude-opus-4-6").unwrap(), ChoiceFrom::Before)), ..Applied::default() };
    let own_go = PI
        .plan(&Ready {
            model: desk.model(),
            wish: &wish_go,
            applied: &applied_before,
            way,
            program: &program,
            account: None,
            prompt: None,
            conversation_file: Some(&transcript),
            confine: Confinement::None,
            shell: true,
            tools: Some(&Tools { only: None, without: BTreeSet::new(), servers: None }),
            data: desk.model().engine.data(),
            installed: None,
            fresh: "55555555-5555-4555-8555-555555555555",
        })
        .expect("goes_on plan succeeds");
    assert!(!own_go.args.iter().any(|a| a == "--model"));
    assert!(own_go.args.windows(2).any(|w| w == ["--session", "/fake/home/.pi/agent/sessions/--work--/2026-01-02_44444444-4444-4444-8444-444444444444.jsonl"]));
    assert!(!own_go.args.iter().any(|a| a == "--session-id"));
    assert!(own_go.shell);

    // 4. Pi < 1.4.0 gets no `-e` integration args.
    let old_program = Program { at: Place::new("/fake/bin/pi").unwrap(), is: FileId { dev: 1, ino: 2, born: 0 }, version: Some(Release { major: 1, minor: 3, patch: 9 }) };
    let own_old = PI
        .plan(&Ready {
            model: desk.model(),
            wish: &wish_go,
            applied: &Applied::default(),
            way,
            program: &old_program,
            account: None,
            prompt: None,
            conversation_file: None,
            confine: Confinement::None,
            shell: true,
            tools: None,
            data: desk.model().engine.data(),
            installed: None,
            fresh: "66666666-6666-4666-8666-666666666666",
        })
        .expect("plan succeeds");
    assert!(!own_old.args.iter().any(|a| a == "-e"));
}

#[test]
fn empty_tool_intersection_passes_no_tools_never_default_tools() {
    let desk = Desk::new();
    let wish = Wish {
        agent: AgentId::here(1),
        owner: Owner::Tab(TabId::here(1)),
        session: Some(SessionId::here(1)),
        harness: HarnessId::new("pi").unwrap(),
        by: StartedBy::User { role: AgentRole::Job, asked: None },
        by_hand: true,
        gives_flags: false,
        unwatched: false,
        use_default_for_now: false,
        warned: vec![],
        project: None,
        folder: Place::new("/fake/work").unwrap(),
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
    let program = Program { at: Place::new("/fake/bin/pi").unwrap(), is: FileId { dev: 1, ino: 1, born: 0 }, version: Some(PI_MIN_VERSION) };
    let way = &PI.facts().ways[0];

    let plan_with = |confine: Confinement, shell: bool, tools: &Tools| {
        PI.plan(&Ready {
            model: desk.model(),
            wish: &wish,
            applied: &Applied::default(),
            way,
            program: &program,
            account: None,
            prompt: None,
            conversation_file: None,
            confine,
            shell,
            tools: Some(tools),
            data: desk.model().engine.data(),
            installed: None,
            fresh: "11111111-1111-4111-8111-111111111111",
        })
        .expect("plan succeeds")
    };

    // 1. ReadOnly + profile naming only `edit` -> empty intersection -> `--no-tools`, never default tools.
    let ro_edit_only = plan_with(Confinement::ReadOnly, false, &Tools { only: Some(["edit".into()].into()), without: BTreeSet::new(), servers: None });
    assert_eq!(ro_edit_only.confinement, Confinement::ReadOnly);
    assert!(!ro_edit_only.shell);
    assert!(ro_edit_only.args.iter().any(|a| a == "--no-tools"));
    assert!(!ro_edit_only.args.iter().any(|a| a == "--tools"));

    // 2. ReadOnly + profile excluding all four read tools -> `--no-tools`.
    let ro_all_excluded = plan_with(Confinement::ReadOnly, false, &Tools { only: None, without: ["read".into(), "grep".into(), "find".into(), "ls".into()].into(), servers: None });
    assert_eq!(ro_all_excluded.confinement, Confinement::ReadOnly);
    assert!(!ro_all_excluded.shell);
    assert!(ro_all_excluded.args.iter().any(|a| a == "--no-tools"));
    assert!(!ro_all_excluded.args.iter().any(|a| a == "--tools"));

    // 3. No-shell + profile naming only `bash` -> `--no-tools`, shell=false.
    let no_shell_bash_only = plan_with(Confinement::None, false, &Tools { only: Some(["bash".into()].into()), without: BTreeSet::new(), servers: None });
    assert!(!no_shell_bash_only.shell);
    assert!(no_shell_bash_only.args.iter().any(|a| a == "--no-tools"));
    assert!(!no_shell_bash_only.args.iter().any(|a| a == "--tools"));

    // 4. No-shell + profile excluding all 6 non-shell tools -> `--no-tools`, shell=false.
    let no_shell_all_excluded =
        plan_with(Confinement::None, false, &Tools { only: None, without: ["read".into(), "grep".into(), "find".into(), "ls".into(), "edit".into(), "write".into()].into(), servers: None });
    assert!(!no_shell_all_excluded.shell);
    assert!(no_shell_all_excluded.args.iter().any(|a| a == "--no-tools"));
    assert!(!no_shell_all_excluded.args.iter().any(|a| a == "--tools"));
}

#[test]
fn find_conversations_parses_headers_and_skips_symlinks_and_secrets() {
    let desk = Desk::new();
    let files = desk.there.0.borrow().files.clone();
    files.put(
        "/fake/home/.pi/agent/sessions/--work--/2026-01-02T03-04-05-000Z_abc-123.jsonl",
        "{\"type\":\"session\",\"id\":\"abc-123\",\"timestamp\":\"2026-01-02T03:04:05Z\",\"cwd\":\"/fake/work\"}\n",
    );
    files.put("/fake/home/.pi/agent/sessions/--work--/.secret.jsonl", "{\"type\":\"session\",\"id\":\"hidden-1\"}\n");
    files.put("/fake/outside.jsonl", "{\"type\":\"session\",\"id\":\"sym-1\"}\n");
    files.link("/fake/home/.pi/agent/sessions/--work--/2026-01-02_sym-1.jsonl", "/fake/outside.jsonl");

    let mut files = desk.there.0.borrow().files.files();
    let found = super::report::find_conversations_in(&mut files, &Place::new("/fake/home/.pi/agent").unwrap(), harness::Which::All);
    assert!(found.whole.is_ok());
    assert_eq!(found.them.len(), 1);
    assert_eq!(found.them[0].conversation.local.as_str(), "abc-123");
    assert_eq!(found.them[0].folder.as_ref().map(|p| String::from(p.clone())).as_deref(), Some("/fake/work"));
    assert_eq!(found.them[0].file.as_ref().map(|p| String::from(p.clone())).as_deref(), Some("/fake/home/.pi/agent/sessions/--work--/2026-01-02T03-04-05-000Z_abc-123.jsonl"));
    assert!(found.them[0].began.is_some());

    // Symlinked `sessions` root directory MUST never be followed or enumerated.
    let desk_sym = Desk::new();
    let sym_files = desk_sym.there.0.borrow().files.clone();
    sym_files
        .put("/fake/outside-sessions/--work--/2026-01-02T03-04-05-000Z_abc-123.jsonl", "{\"type\":\"session\",\"id\":\"abc-123\",\"timestamp\":\"2026-01-02T03:04:05Z\",\"cwd\":\"/fake/work\"}\n");
    sym_files.link("/fake/home/.pi/agent/sessions", "/fake/outside-sessions");
    let mut files_sym = desk_sym.there.0.borrow().files.files();
    let found_sym = super::report::find_conversations_in(&mut files_sym, &Place::new("/fake/home/.pi/agent").unwrap(), harness::Which::All);
    assert!(found_sym.whole.is_ok());
    assert!(found_sym.them.is_empty(), "symlinked sessions root must yield no conversations");
}

// ---- Pi prompt runtime, readiness, settlement, slash parking, follow-up races, rename

fn spawn_pi_agent(desk: &mut Desk, role: AgentRole, tab: Option<TabId>) -> AgentId {
    let agent = AgentId::here(1);
    desk.does(|cx| {
        policy::begins(cx, agent, PolicyOrigin::new(StartedBy::User { role, asked: None }, None, Confinement::None, true)).unwrap();
        activity::comes(
            cx,
            agent,
            New {
                role,
                harness: HarnessId::new("pi").unwrap(),
                parent: None,
                reporter: Reporter::Link,
                answers: tab.is_none(),
                known: Known {
                    tab,
                    session: Some(SessionId::here(1)),
                    placement: Placement::Host,
                    account: None,
                    folder: Some(Place::new("/fake/work").unwrap()),
                    title: Some(Title { text: Words::new("Initial"), by_user: false }),
                    result_file: None,
                },
            },
        );
        activity::began(cx, agent, ChildKey::new(1).unwrap());
    });
    agent
}

fn connect_pi_bridge(desk: &mut Desk, agent: AgentId, abilities: Vec<IntegrationAbility>) -> Someone {
    connect_pi_bridge_as(desk, agent, AgentRole::TabAgent, abilities)
}

fn connect_pi_bridge_as(desk: &mut Desk, agent: AgentId, role: AgentRole, abilities: Vec<IntegrationAbility>) -> Someone {
    let mut token = None;
    desk.does(|cx| {
        let secret = tokens::give(cx, Token { caller: Caller::Agent { agent, role }, gets: Gets::Nothing, tab: Some(TabId::here(1)), session: Some(SessionId::here(1)), good: always() });
        token = Some(secret);
    });
    let hello = IntegrationHello {
        token: token.expect("issued"),
        integration: Integration { harness: HarnessId::new("pi").unwrap(), version: Line::new("1.4.0").unwrap(), tools: vec![], abilities, failed: None },
    };
    desk.opens(Peer::Program { line: vec![program(1)], ours: None }, HelloClient::Integration(hello)).expect("bridge connects")
}

fn send_fact_calls(desk: &mut Desk, bridge: &mut Someone, fact: Fact) -> Vec<Call> {
    desk.asks(bridge, AgentReport { facts: vec![fact], conversation: None, began: None, delivery_digest: None, takes_news: None });
    let mut calls = Vec::new();
    let mut saw_ok = false;
    for msg in desk.reads(bridge.link) {
        match msg {
            CoreMessage::Call(call) => calls.push(call),
            CoreMessage::Result(r) => {
                bridge.serial = r.serial;
                assert!(matches!(r.result, Said::Final(ref f) if matches!(f.answer, Final::Ok(_))), "unexpected result: {r:?}");
                saw_ok = true;
            }
            _ => {}
        }
    }
    assert!(saw_ok, "AgentReport did not finish Ok");
    calls
}

fn send_fact(desk: &mut Desk, bridge: &mut Someone, fact: Fact) {
    let calls = send_fact_calls(desk, bridge, fact);
    assert!(calls.is_empty(), "unexpected call(s) during AgentReport: {calls:?}");
}

fn send_conversation(desk: &mut Desk, bridge: &mut Someone, id: &str) {
    desk.asks(
        bridge,
        AgentReport {
            facts: vec![],
            conversation: Some(ConversationFact { conversation: ConversationId::named(id).unwrap(), file: None, folder: None, resumed: None, permission_mode: None, position: None }),
            began: None,
            delivery_digest: None,
            takes_news: None,
        },
    );
    assert_eq!(desk.heard(bridge), vec![Heard::Done]);
}

fn send_now_calls(desk: &mut Desk, bridge: &mut Someone) -> Vec<Call> {
    send_fact_calls(desk, bridge, Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] }))
}

fn send_now(desk: &mut Desk, bridge: &mut Someone) {
    let calls = send_now_calls(desk, bridge);
    assert!(calls.is_empty(), "unexpected call(s) during Fact::Now: {calls:?}");
}

fn take_call(desk: &mut Desk, bridge: &mut Someone) -> Call {
    desk.reads(bridge.link)
        .into_iter()
        .find_map(|msg| match msg {
            CoreMessage::Call(call) => Some(call),
            _ => None,
        })
        .expect("expected CoreMessage::Call on bridge")
}

fn answer_call(desk: &mut Desk, bridge: &mut Someone, call: Count, result: Result<(), Refusal>) {
    let final_answer = match result {
        Ok(()) => Final::ok::<AgentExtension>(&Done {}),
        Err(why) => Final::from(why),
    };
    desk.answers(bridge, call, final_answer);
}

#[test]
fn link_is_not_readiness_and_first_prompt_goes_before_later_ones() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt, IntegrationAbility::Interrupt, IntegrationAbility::Reload, IntegrationAbility::Rename]);

    // Link is open, but `Fact::Now` has NOT been sent yet: link != readiness.
    let mut first = None;
    desk.does(|cx| first = Some(park_prompt(cx, agent, Text::new("first prompt").unwrap()).unwrap().1));
    let first = first.unwrap();
    assert_eq!(prompt_state(desk.model(), agent).parked, Some(first));
    assert_eq!(prompt_state(desk.model(), agent).in_flight, None);
    assert!(desk.reads(bridge.link).is_empty(), "no prompt may leave before Fact::Now");

    // Second prompt while first is parked is refused with Busy (doesn't overtake first).
    let mut second = None;
    desk.does(|cx| second = Some(park_prompt(cx, agent, Text::new("second prompt").unwrap())));
    assert!(matches!(second, Some(Err(ref r)) if r.code() == ErrorCode::Busy));

    // Integration reports `Fact::Now` -> readiness achieved, first prompt leaves immediately.
    let mut calls = send_now_calls(&mut desk, &mut bridge);
    assert_eq!(calls.len(), 1);
    let call = calls.pop().unwrap();
    match call.what {
        CallWhat::Prompt(GivePrompt { delivery, ref text, .. }) => {
            assert_eq!(delivery, first);
            assert_eq!(text.as_str(), "first prompt");
        }
        other => panic!("expected Prompt call, got {other:?}"),
    }
    assert_eq!(prompt_state(desk.model(), agent).in_flight, Some(first));

    // Bridge accepts prompt -> transitions to awaiting_start.
    answer_call(&mut desk, &mut bridge, call.call, Ok(()));
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, Some(first));

    // Turn begins via `agent.report` -> settles as Ran.
    send_fact(&mut desk, &mut bridge, Fact::TurnBegan(TurnBeganFact { prompt: None }));
    let st = prompt_state(desk.model(), agent);
    assert_eq!(st.awaiting_start, None);
    assert_eq!(st.last_outcome, Some((first, PromptOutcome::Ran)));
}

#[test]
fn slash_command_that_starts_no_turn_ends_waiting_cleanly() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge);

    let mut d = None;
    desk.does(|cx| d = Some(park_prompt(cx, agent, Text::new("/compact").unwrap()).unwrap().1));
    let d = d.unwrap();
    let call = take_call(&mut desk, &mut bridge);
    answer_call(&mut desk, &mut bridge, call.call, Ok(()));
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, Some(d));

    // No `TurnBegan` arrives; 14s is too early, 15s (the literal contract) settles as `NeverBegan`.
    assert_eq!(START_WAIT, Duration::from_secs(15));
    desk.later(Duration::from_secs(14));
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, Some(d));
    desk.later(Duration::from_secs(1) + Duration::from_millis(10));
    let st = prompt_state(desk.model(), agent);
    assert_eq!(st.awaiting_start, None);
    assert_eq!(st.last_outcome, Some((d, PromptOutcome::NeverBegan)));

    // Subsequent prompt can now run immediately.
    let mut d2 = None;
    desk.does(|cx| d2 = Some(park_prompt(cx, agent, Text::new("after slash").unwrap()).unwrap().1));
    let d2 = d2.unwrap();
    assert!(d2.get() > d.get());
    let call2 = take_call(&mut desk, &mut bridge);
    assert!(matches!(call2.what, CallWhat::Prompt(GivePrompt { delivery, .. }) if delivery == d2));
}

#[test]
fn parked_slash_waits_out_background_work_and_refusal_reconsiders_next_parked() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge);

    // Start a background task so agent enters `WaitingOnBackground`.
    send_fact(
        &mut desk,
        &mut bridge,
        Fact::TaskBegan(TaskBeganFact {
            task: Line::new("bg1").unwrap(),
            kind: TaskKind::Command,
            title: Line::new("build").unwrap(),
            command: None,
            agent_type: None,
            model: None,
            conversation: None,
            timeout_ms: None,
            schedule: None,
            recurring: None,
            elsewhere: None,
            pid: None,
        }),
    );
    assert!(matches!(activity::does(desk.model(), agent), Some((ActivityState::WaitingOnBackground(_), _))));

    // A slash command parks instead of firing while background work is active.
    let mut slash_d = None;
    desk.does(|cx| slash_d = Some(park_prompt(cx, agent, Text::new("/reload-stuff").unwrap()).unwrap().1));
    let slash_d = slash_d.unwrap();
    assert_eq!(prompt_state(desk.model(), agent).parked, Some(slash_d));
    assert!(desk.reads(bridge.link).is_empty());

    // Background task finishes -> agent becomes Idle -> parked slash flushes automatically!
    let mut calls = send_fact_calls(
        &mut desk,
        &mut bridge,
        Fact::TaskEnded(TaskEndedFact { task: Line::new("bg1").unwrap(), exit: None, failed: None, stopped: None, message: None, result: None, output: None, warnings: None, file: None }),
    );
    assert!(matches!(activity::does(desk.model(), agent), Some((ActivityState::Idle(_), _))));
    assert_eq!(calls.len(), 1);
    let call = calls.pop().unwrap();
    assert!(matches!(call.what, CallWhat::Prompt(GivePrompt { delivery, .. }) if delivery == slash_d));

    // Park a second prompt while the first is in-flight, then refuse the first:
    // the second must be reconsidered and dispatched immediately on refusal without another status report!
    let mut next_d = None;
    desk.does(|cx| next_d = Some(park_prompt(cx, agent, Text::new("follow me").unwrap()).unwrap().1));
    let next_d = next_d.unwrap();
    assert_eq!(prompt_state(desk.model(), agent).parked, Some(next_d));

    answer_call(&mut desk, &mut bridge, call.call, Err(Refusal::new(ErrorCode::NotNow, "busy")));
    let st = prompt_state(desk.model(), agent);
    assert_eq!(st.in_flight, Some(next_d));
    assert_eq!(st.parked, None);
    let call2 = take_call(&mut desk, &mut bridge);
    assert!(matches!(call2.what, CallWhat::Prompt(GivePrompt { delivery, .. }) if delivery == next_d));
}

#[test]
fn followup_when_old_turn_ends_in_flight_handles_both_ok_and_refusal() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge);
    send_fact(&mut desk, &mut bridge, Fact::TurnBegan(TurnBeganFact { prompt: None }));
    assert!(matches!(activity::does(desk.model(), agent), Some((ActivityState::Working(_), _))));

    // Case A: follow-up dispatched while working; old turn ends while call is in flight; bridge replies Ok.
    let mut d1 = None;
    desk.does(|cx| d1 = Some(park_prompt(cx, agent, Text::new("queued followup").unwrap()).unwrap().1));
    let d1 = d1.unwrap();
    let call1 = take_call(&mut desk, &mut bridge);
    send_fact(&mut desk, &mut bridge, Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None }));
    answer_call(&mut desk, &mut bridge, call1.call, Ok(()));
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, Some(d1));
    send_fact(&mut desk, &mut bridge, Fact::TurnBegan(TurnBeganFact { prompt: None }));
    assert_eq!(prompt_state(desk.model(), agent).outcomes, vec![(1, d1, PromptOutcome::Ran)]);

    // Case B: follow-up dispatched while working; old turn ends while call is in flight; bridge replies Err.
    let mut d2 = None;
    desk.does(|cx| d2 = Some(park_prompt(cx, agent, Text::new("refused followup").unwrap()).unwrap().1));
    let d2 = d2.unwrap();
    let call2 = take_call(&mut desk, &mut bridge);
    send_fact(&mut desk, &mut bridge, Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None }));
    answer_call(&mut desk, &mut bridge, call2.call, Err(Refusal::new(ErrorCode::NotNow, "rejected")));
    let st = prompt_state(desk.model(), agent);
    assert_eq!(st.in_flight, None);
    assert_eq!(st.awaiting_start, None);
    assert_eq!(st.followup, None);
    assert!(matches!(st.last_outcome, Some((d, PromptOutcome::Refused(_))) if d == d2));
}

#[test]
fn monotonic_delivery_survives_restart_and_boot_wait_times_out_cleanly() {
    let mut desk = Desk::new();
    let agent = AgentId::here(1);
    // Spawn without binding a phantom holder child so the agent remains alive across restart.
    desk.does(|cx| {
        policy::begins(cx, agent, PolicyOrigin::new(StartedBy::User { role: AgentRole::TabAgent, asked: None }, None, Confinement::None, true)).unwrap();
        activity::comes(
            cx,
            agent,
            New {
                role: AgentRole::TabAgent,
                harness: HarnessId::new("pi").unwrap(),
                parent: None,
                reporter: Reporter::Link,
                answers: false,
                known: Known {
                    tab: Some(TabId::here(1)),
                    session: Some(SessionId::here(1)),
                    placement: Placement::Host,
                    account: None,
                    folder: Some(Place::new("/fake/work").unwrap()),
                    title: Some(Title { text: Words::new("Restartable"), by_user: false }),
                    result_file: None,
                },
            },
        );
    });
    let mut d1 = None;
    desk.does(|cx| d1 = Some(park_prompt(cx, agent, Text::new("never ready").unwrap()).unwrap().1));
    let d1 = d1.unwrap();
    assert_eq!(d1.get(), 1);

    desk.later(BOOT_WAIT - Duration::from_secs(1));
    desk.restart(Ends::Killed);
    desk.restart(Ends::PowerCut);
    assert_eq!(prompt_state(desk.model(), agent).parked, Some(d1));
    desk.later(Duration::from_secs(1));
    let st = prompt_state(desk.model(), agent);
    assert_eq!(st.parked, None);
    assert!(matches!(st.last_outcome, Some((d, PromptOutcome::Refused(ref r))) if d == d1 && r.code() == ErrorCode::Timeout));

    // Restart core: `pi_deliveries` persists across power cut so next delivery is strictly > 1.
    desk.restart(Ends::PowerCut);
    let mut d2 = None;
    desk.does(|cx| d2 = Some(park_prompt(cx, agent, Text::new("after restart").unwrap()).unwrap().1));
    assert_eq!(d2.unwrap().get(), 2);
    desk.later(BOOT_WAIT);
    let key = ("pi_deliveries".to_owned(), json!(agent).to_string());
    desk.there.0.borrow_mut().store.insert(key.clone(), u32::MAX.to_string());
    desk.restart(Ends::Killed);
    desk.does(|cx| assert!(park_prompt(cx, agent, Text::new("exhausted").unwrap()).is_err()));
    assert_eq!(desk.there.0.borrow().store[&key], u32::MAX.to_string());
}

#[test]
fn older_link_is_refused_and_conversation_switch_settles_pending() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut old_bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut old_bridge);
    send_conversation(&mut desk, &mut old_bridge, "conv-a");

    // Newer link takes over.
    let mut new_bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut new_bridge);

    // Older link reporting is rejected with `not_now`.
    desk.asks(&mut old_bridge, AgentReport { facts: vec![Fact::TurnBegan(TurnBeganFact { prompt: None })], conversation: None, began: None, delivery_digest: None, takes_news: None });
    assert!(matches!(desk.heard(&mut old_bridge).as_slice(), [Heard::Refused(ErrorCode::NotNow)]));

    // Switching conversation settles an awaiting prompt as Refused.
    let mut d = None;
    desk.does(|cx| d = Some(park_prompt(cx, agent, Text::new("before switch").unwrap()).unwrap().1));
    let d = d.unwrap();
    let call = take_call(&mut desk, &mut new_bridge);
    answer_call(&mut desk, &mut new_bridge, call.call, Ok(()));
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, Some(d));

    send_conversation(&mut desk, &mut new_bridge, "conv-b");
    let st = prompt_state(desk.model(), agent);
    assert_eq!(st.awaiting_start, None);
    assert!(matches!(st.last_outcome, Some((id, PromptOutcome::Refused(_))) if id == d));
}

// ---- Pi conversation rename & handoff deterministic copy ID

#[test]
fn validate_rename_enforces_trim_single_line_controls_and_max_len() {
    assert_eq!(validate_rename("  My chat  ").unwrap().as_str(), "My chat");
    assert!(validate_rename("   ").is_err());
    assert!(validate_rename("line1\nline2").is_err());
    assert!(validate_rename("tab\there").is_err());
    assert!(validate_rename("sep\u{2028}here").is_err());
    assert!(validate_rename("sep\u{2029}here").is_err());
    assert!(validate_rename(&"é".repeat(PI_NAME_MAX)).is_ok());
    assert!(validate_rename(&"é".repeat(PI_NAME_MAX + 1)).is_err());
}

#[test]
fn pi_rename_updates_listing_only_on_bridge_ok_and_refuses_atlas_or_busy() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    // Not linked yet -> rename not offered.
    assert!(!is_rename_offered(desk.model(), agent));

    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt, IntegrationAbility::Rename]);
    send_now(&mut desk, &mut bridge);
    assert!(is_rename_offered(desk.model(), agent));

    // Busy (working) -> refused without calling bridge.
    send_fact(&mut desk, &mut bridge, Fact::TurnBegan(TurnBeganFact { prompt: None }));
    let mut busy = None;
    desk.does(|cx| busy = Some(PI.act(cx, agent, Do::Rename(Line::new("New Name").unwrap()))));
    assert!(matches!(busy, Some(Err(ref r)) if r.code() == ErrorCode::NotNow));
    assert!(desk.reads(bridge.link).is_empty());

    // Open dialog -> refused without calling bridge.
    send_fact(&mut desk, &mut bridge, Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None }));
    send_fact(&mut desk, &mut bridge, Fact::DialogOpened(DialogOpenedFact { dialog: Line::new("dlg").unwrap(), question: Line::new("ok?").unwrap(), waits_for: Some(WaitsFor::Question) }));
    let mut dlg = None;
    desk.does(|cx| dlg = Some(PI.act(cx, agent, Do::Rename(Line::new("New Name").unwrap()))));
    assert!(matches!(dlg, Some(Err(ref r)) if r.code() == ErrorCode::NotNow));
    send_fact(&mut desk, &mut bridge, Fact::DialogClosed(DialogClosedFact { dialog: Line::new("dlg").unwrap() }));

    // Refused by bridge -> title stays `"Initial"`.
    desk.does(|cx| {
        let _ = PI.act(cx, agent, Do::Rename(Line::new("Rejected Title").unwrap())).unwrap();
    });
    let call_refuse = take_call(&mut desk, &mut bridge);
    assert!(matches!(call_refuse.what, CallWhat::SetTitle(SetTitle { ref title }) if title.as_str() == "Rejected Title"));
    answer_call(&mut desk, &mut bridge, call_refuse.call, Err(Refusal::new(ErrorCode::NotNow, "cannot rename")));
    let mut title_after_err = None;
    desk.does(|cx| activity::known(cx, agent, |k| title_after_err = k.title.clone()));
    assert_eq!(title_after_err.as_ref().map(|t| &t.text), Some(&Words::new("Initial")));

    // Accepted by bridge -> title updates to `"Accepted Title"`.
    desk.does(|cx| {
        let _ = PI.act(cx, agent, Do::Rename(Line::new("  Accepted Title  ").unwrap())).unwrap();
    });
    let call_ok = take_call(&mut desk, &mut bridge);
    assert!(matches!(call_ok.what, CallWhat::SetTitle(SetTitle { ref title }) if title.as_str() == "Accepted Title"));
    answer_call(&mut desk, &mut bridge, call_ok.call, Ok(()));
    let mut title_after_ok = None;
    desk.does(|cx| activity::known(cx, agent, |k| title_after_ok = k.title.clone()));
    assert_eq!(title_after_ok.as_ref().map(|t| &t.text), Some(&Words::new("Accepted Title")));
    assert_eq!(title_after_ok.as_ref().map(|t| t.by_user), Some(true));

    // Atlas is never offered rename.
    let mut desk_atlas = Desk::new();
    let atlas = spawn_pi_agent(&mut desk_atlas, AgentRole::Atlas, Some(TabId::here(1)));
    let mut atlas_bridge = connect_pi_bridge_as(&mut desk_atlas, atlas, AgentRole::Atlas, vec![IntegrationAbility::Rename]);
    send_now(&mut desk_atlas, &mut atlas_bridge);
    assert!(!is_rename_offered(desk_atlas.model(), atlas));
    let mut res = None;
    desk_atlas.does(|cx| res = Some(PI.act(cx, atlas, Do::Rename(Line::new("Nope").unwrap()))));
    assert!(matches!(res, Some(Err(ref r)) if r.code() == ErrorCode::Unsupported));
}

#[test]
fn handoff_copy_id_is_deterministic_uuidv8_and_tracks_source_cwd_and_digest() {
    let header_id = "28c7d410-9a3b-4c5d-8e6f-112233445566";
    let cwd = "/fake/project";
    let digest_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let digest_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    let a1 = handoff_copy_uuid(header_id, cwd, digest_a);
    let a2 = handoff_copy_uuid(header_id, cwd, digest_a);
    let b = handoff_copy_uuid(header_id, cwd, digest_b);
    let other_cwd = handoff_copy_uuid(header_id, "/fake/other", digest_a);

    assert_eq!(a1, a2, "same header/cwd/digest must produce identical copy ID");
    assert_ne!(a1, header_id, "copy ID must differ from original header ID");
    assert_ne!(a1, b, "growing transcript (new digest) must produce a distinct copy ID");
    assert_ne!(a1, other_cwd, "different target cwd must produce a distinct copy ID");

    // Verify RFC 9562 UUIDv8 formatting: xxxxxxxx-xxxx-8xxx-[89ab]xxx-xxxxxxxxxxxx
    let parts: Vec<&str> = a1.split('-').collect();
    assert_eq!(parts.len(), 5);
    assert_eq!(parts[0].len(), 8);
    assert_eq!(parts[1].len(), 4);
    assert_eq!(parts[2].len(), 4);
    assert_eq!(parts[3].len(), 4);
    assert_eq!(parts[4].len(), 12);
    assert!(parts[2].starts_with('8'), "version nibble must be 8: {a1}");
    assert!(matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'), "variant nibble must be 8/9/a/b: {a1}");

    let conv_id = handoff_copy_id(header_id, cwd, digest_a);
    assert_eq!(conv_id.local.as_str(), a1);
}

// ---- R1 regression proofs (#2, #3, #4, #5, #6, #7, #10, #11, #13)

#[derive(Debug, Clone, PartialEq)]
struct CaptureWaiter {
    key: String,
}
impl Step for CaptureWaiter {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        let tag = match &came {
            Ok(()) => "ok".to_owned(),
            Err(why) => format!("err:{:?}", why.code()),
        };
        cx.model[crate::probe::Probe].set_live(&self.key, &tag);
        Ok(Done {}.into())
    }
}
impl Unasked for CaptureWaiter {
    fn still(&self, _cx: &Cx<'_>) -> bool {
        true
    }
}

fn spawn_pi_agent_with_id(desk: &mut Desk, agent: AgentId, role: AgentRole, parent: Option<AgentId>, tab: Option<TabId>) {
    let by = match parent {
        Some(by) => StartedBy::Agent { agent: by, place: Reach::OwnSession, beside: false, for_job: false, asked: None },
        None => StartedBy::User { role, asked: None },
    };
    desk.does(|cx| {
        policy::begins(cx, agent, PolicyOrigin::new(by, None, Confinement::None, true)).unwrap();
        activity::comes(
            cx,
            agent,
            New {
                role,
                harness: HarnessId::new("pi").unwrap(),
                parent,
                reporter: Reporter::Link,
                answers: tab.is_none(),
                known: Known {
                    tab,
                    session: Some(SessionId::here(1)),
                    placement: Placement::Host,
                    account: None,
                    folder: Some(Place::new("/fake/work").unwrap()),
                    title: Some(Title { text: Words::new("Child Pi"), by_user: false }),
                    result_file: None,
                },
            },
        );
        activity::began(cx, agent, ChildKey::new(agent.local.get()).unwrap());
    });
}

fn start_real_pi(desk: &mut Desk, window: &mut Someone, cmd: AgentStart) -> AgentStarted {
    desk.asks(window, cmd);
    assert_eq!(desk.heard(window), vec![Heard::Pending]);
    drain_pi_jobs(desk);
    desk.holder(|holder| holder.reads_all());
    let starting = desk.there.0.borrow().holder.starting();
    assert_eq!(starting.len(), 1, "expected 1 starting child, got {starting:?}, heard: {:?}, pending: {:?}", desk.hears(window), desk.there.0.borrow().jobs);
    desk.holder(|holder| vec![holder.starts(starting[0])]);
    match desk.hears(window).as_slice() {
        [CoreMessage::Finished(f)] => f.answer.clone().read::<AgentStart>().expect("AgentStart finished ok"),
        other => panic!("expected Finished(AgentStarted), got {other:?}"),
    }
}

fn drain_pi_jobs(desk: &mut Desk) {
    for _ in 0..32 {
        let mut did = false;
        for name in ["LoadPi", "LooksIn {", "Looks { folders", "Looks { harness", "Scans(", "Discover(", "OnDisk", "ListModels"] {
            if desk.is_at_work(name) {
                desk.works(name);
                did = true;
            }
        }
        if !did {
            break;
        }
    }
}

#[test]
fn production_boot_loads_bundled_integration_models_watches_and_plans_e_args() {
    let mut desk = Desk::with_adapters();
    let home = String::from(desk.model().engine.home().unwrap().clone());
    let data = String::from(desk.model().engine.data().clone());

    // Seed bundled integration on disk, JSON5 settings.json, and managed `~/.pi/agent/bin/pi` (no PATH, no PI_CODING_AGENT_DIR).
    let integ_dir = format!("{data}/v2/integrations/pi");
    put_fake_integration(&desk, &integ_dir);
    {
        let world = desk.there.0.borrow();
        world.files.put(format!("{home}/.pi/agent/settings.json"), "{defaultProvider:'ollama',defaultModel:'llama3:8b',enabledModels:['openai/gpt-5:high']}");
        let pi_bin = format!("{home}/.pi/agent/bin/pi");
        world.files.put(&pi_bin, "#!/bin/sh\n");
        world.files.mode(&pi_bin, 0o755);
        world.files.put(format!("{home}/.pi/agent/bin/package.json"), r#"{"name":"@earendil-works/pi-coding-agent","version":"1.4.0"}"#);
    }
    desk.there.0.borrow_mut().looks = Some(Rc::new(|look: &launch::Look| {
        let argv = &look.launch().argv;
        let out = if argv.iter().any(|a| a == "--list-models") { "provider model context max-out thinking images\nanthropic claude-opus-4-6 200k 32k yes yes\n".into() } else { "pi 1.4.0\n".into() };
        Ok(Looked { exit: Exit::Code(0), out, err: vec![], cut: false })
    }));

    // Production restart boots Pi::start -> LoadPi WITHOUT calling set_integration or load_integration!
    desk.restart(Ends::PowerCut);
    desk.attaches();
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".into(), home.clone()), ("PATH".into(), "/usr/bin".into())].into());
        workspace::holds(cx, [(workspace::Held::Chats, Place::new("/home/ada/chats").unwrap())]);
    });
    drain_pi_jobs(&mut desk);

    // 1. Settings view surfaces bundled optional extensions, and AgentExtension validates against manifest.
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Settings]);
    let _ = desk.heard(&mut window);
    let settings = window.views.views().settings.as_ref().expect("settings view");
    let ext_names: Vec<&str> = settings.extensions.iter().map(|r| r.extension.as_str()).collect();
    assert_eq!(ext_names, vec!["prompt-editor", "voice-input"]);

    desk.asks(&mut window, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("unknown-ext").unwrap(), on: true });
    assert!(matches!(desk.heard(&mut window).as_slice(), [Heard::Refused(ErrorCode::BadArguments)]));

    // 2. Model catalog populated from settings.json + `pi --list-models` once discovery completes.
    desk.does(harness::looks_anew);
    drain_pi_jobs(&mut desk);
    desk.later(Duration::from_millis(1));
    drain_pi_jobs(&mut desk);
    let cat_ids: Vec<String> = catalog(desk.model()).into_iter().map(|m| m.id).collect();
    assert!(cat_ids.contains(&"ollama/llama3:8b".to_owned()), "missing local settings model in {cat_ids:?}");
    assert!(cat_ids.contains(&"anthropic/claude-opus-4-6".to_owned()), "missing CLI model in {cat_ids:?}");

    // 3. Normal production AgentStart launches Pi with `-e` bundled extensions and delivers its first prompt.
    let start_cmd: AgentStart = serde_json::from_value(json!({
        "harness": "pi",
        "place": AgentPlace::Session(AsSession { project: None }),
        "prompt": "Ship the fix."
    }))
    .unwrap();
    let started = start_real_pi(&mut desk, &mut window, start_cmd);
    let argv = desk.there.0.borrow().holder.ran.last().expect("holder started pi").launch.argv.clone();
    assert_eq!(argv[0], format!("{home}/.pi/agent/bin/pi"));
    assert!(argv.windows(2).any(|w| w == ["-e", &format!("{integ_dir}/extensions/deckhand")]), "missing required -e in {argv:?}");
    assert!(argv.windows(2).any(|w| w == ["-e", &format!("{integ_dir}/extensions/prompt-editor")]), "missing default-on -e in {argv:?}");

    // First prompt waits until bridge sends `Fact::Now`, then leaves automatically via `sessions::again::due`.
    let mut bridge = connect_pi_bridge(&mut desk, started.agent, vec![IntegrationAbility::Prompt, IntegrationAbility::Reload]);
    assert!(desk.reads(bridge.link).is_empty(), "first prompt must not leave before Fact::Now");
    send_now(&mut desk, &mut bridge);
    desk.later(Duration::ZERO);
    let call = take_call(&mut desk, &mut bridge);
    assert!(matches!(call.what, CallWhat::Prompt(GivePrompt { ref text, .. }) if text.as_str() == "Ship the fix."));

    // 4. Integration watcher is registered on `workspace`; editing integration triggers LoadPi reload.
    let old_stamp = desk.model()[Pi].integration.get(&()).unwrap().stamp;
    let folder = Place::new(&format!("{integ_dir}/extensions/deckhand")).unwrap();
    let disabled = Place::new(&format!("{integ_dir}/extensions/voice-input")).unwrap();
    for name in [&folder, &disabled] {
        assert!(desk.there.0.borrow().watched.contains(name));
    }
    desk.there.0.borrow().files.put(format!("{integ_dir}/extensions/deckhand/index.ts"), "export default 99;");
    desk.turn(Event::OnDisk(Where::In([folder.clone()].into())));
    drain_pi_jobs(&mut desk);
    assert_ne!(old_stamp, desk.model()[Pi].integration.get(&()).unwrap().stamp);
    assert_eq!(PI.needs(desk.model(), started.agent, OfferKind::Files), Some(false));
    desk.there.0.borrow().files.put(format!("{integ_dir}/extensions.json"), r#"{"extensions":[{"name":"deckhand","required":true,"default":true,"does":"Core bridge"}]}"#);
    desk.turn(Event::OnDisk(Where::In([Place::new(&integ_dir).unwrap()].into())));
    drain_pi_jobs(&mut desk);
    assert!(!desk.there.0.borrow().watched.contains(&disabled));
    assert!(desk.there.0.borrow().watched.contains(&folder));

    let settings = Place::new(&format!("{home}/.pi/agent")).unwrap();
    assert!(desk.there.0.borrow().watched.contains(&settings));
    desk.there.0.borrow().files.delete(format!("{home}/.pi/agent/settings.json"));
    desk.turn(Event::OnDisk(Where::In([settings].into())));
    drain_pi_jobs(&mut desk);
    assert_eq!(catalog(desk.model()).into_iter().map(|m| m.id).collect::<Vec<_>>(), ["anthropic/claude-opus-4-6"]);
}

#[test]
fn default_managed_pi_install_discovered_and_old_version_gated() {
    let mut desk = Desk::with_adapters();
    let home = String::from(desk.model().engine.home().unwrap().clone());
    let pi_bin = format!("{home}/.pi/agent/bin/pi");
    {
        let world = desk.there.0.borrow();
        world.files.put(&pi_bin, "#!/bin/sh\n");
        world.files.mode(&pi_bin, 0o755);
        world.files.put(format!("{home}/.pi/agent/bin/package.json"), r#"{"name":"@earendil-works/pi-coding-agent","version":"1.3.9"}"#);
    }
    // Simulate older Pi 1.3.9 at default managed path `~/.pi/agent/bin/pi` (no PATH, no PI_CODING_AGENT_DIR).
    desk.there.0.borrow_mut().looks = Some(Rc::new(|_: &launch::Look| Ok(Looked { exit: Exit::Code(0), out: b"pi 1.3.9\n".to_vec(), err: vec![], cut: false })));
    desk.does(|cx| launch::users_environment(cx, [("HOME".into(), home.clone()), ("PATH".into(), "/usr/bin".into())].into()));
    desk.does(harness::looks_anew);
    drain_pi_jobs(&mut desk);

    let pi_id = HarnessId::new("pi").unwrap();
    let found = harness::installed(desk.model(), &pi_id).and_then(|i| i.program).expect("default managed ~/.pi/agent/bin/pi must be discovered");
    assert_eq!(String::from(found.at.clone()), pi_bin);
    assert_eq!(found.version, Some(Release { major: 1, minor: 3, patch: 9 }));
    assert!(is_version_too_old(found.version), "pi 1.3.9 must be gated as too old before the probe");
}

pub(crate) fn pi_before_load() -> (Desk, Someone, AgentStart) {
    let mut desk = Desk::with_adapters();
    let home = String::from(desk.model().engine.home().unwrap().clone());
    let pi_bin = format!("{home}/.pi/agent/bin/pi");
    {
        let world = desk.there.0.borrow();
        world.files.put(&pi_bin, "#!/bin/sh\n");
        world.files.mode(&pi_bin, 0o755);
        world.files.put(format!("{home}/.pi/agent/bin/package.json"), r#"{"name":"@earendil-works/pi-coding-agent","version":"1.4.0"}"#);
    }
    desk.attaches();
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".into(), home.clone()), ("PATH".into(), "/usr/bin".into())].into());
        workspace::holds(cx, [(workspace::Held::Chats, Place::new("/home/ada/chats").unwrap())]);
    });
    put_fake_integration(&desk, &format!("{}/v2/integrations/pi", String::from(desk.model().engine.data().clone())));

    let window = desk.window();
    let start_cmd: AgentStart = serde_json::from_value(json!({
        "harness": "pi",
        "place": AgentPlace::Session(AsSession { project: None })
    }))
    .unwrap();
    (desk, window, start_cmd)
}

fn pick_model(agent: AgentId) -> deckhand_protocol::command::agents::AgentResume {
    use deckhand_protocol::command::agents::{AgentResume, Ended};
    let what = Ended::Agent(OneAgent { agent: deckhand_protocol::agent::AgentRef::Agent(agent) });
    AgentResume { what, pick_model: Some(true), model: None, size: None, prompt: None, anew: None }
}

#[test]
fn restart_picker_is_unavailable_for_a_missing_pi() {
    use deckhand_protocol::activity::{Exited, Failed, Outcome};
    let (mut desk, mut window, start) = pi_before_load();
    let agent = start_real_pi(&mut desk, &mut window, start).agent;
    let child = harness::started(desk.model(), agent).unwrap().child;
    desk.holder(|h| vec![h.ends(child, Some(127))]);
    desk.hears(&mut window);
    desk.asks(&mut window, pick_model(agent));
    assert_eq!(desk.heard(&mut window), [Heard::Refused(ErrorCode::Unsupported)]);
    assert_eq!(activity::does(desk.model(), agent).unwrap().0, ActivityState::Exited(Exited { outcome: Outcome::Failed(Failed { code: ErrorCode::NotInstalled, message: None }) }));
}

#[test]
fn restart_pickers_belong_to_each_pi_tab_and_wait_for_input() {
    let (mut desk, mut window, start) = pi_before_load();
    let mut pending = vec![];
    for code in [1, 2] {
        let agent = start_real_pi(&mut desk, &mut window, start.clone()).agent;
        let child = harness::started(desk.model(), agent).unwrap().child;
        desk.holder(|h| vec![h.ends(child, Some(code))]);
        desk.hears(&mut window); // the exit notification
        desk.asks(&mut window, pick_model(agent));
        assert_eq!(desk.heard(&mut window), [Heard::Pending]);
        drain_pi_jobs(&mut desk);
        desk.holder(|h| h.reads_all());
        let next = desk.there.0.borrow().holder.starting()[0];
        desk.holder(|h| vec![h.starts(next)]);
        assert_eq!(desk.answer(&mut window), crate::engine::testing::finished(Heard::Done));
        pending.push((next, connect_pi_bridge(&mut desk, agent, vec![])));
    }
    // A ready status can arrive while the program hasn't read an earlier key.
    let blocked = pending[1].0;
    desk.does(|cx| assert!(crate::terminal::types(cx, blocked, "a")));
    desk.holder(|h| h.reads_all());
    for n in [1, 0] {
        send_now(&mut desk, &mut pending[n].1);
        send_now(&mut desk, &mut pending[n].1);
        desk.later(Duration::ZERO);
        if n == 1 {
            desk.holder(|h| h.reads_all());
            assert_eq!(desk.there.0.borrow().holder.got(blocked).0, b"a");
            desk.holder(|h| h.reads_input(blocked, 1));
            desk.later(Duration::ZERO);
        }
        for (i, (child, _)) in pending.iter().enumerate() {
            desk.holder(|h| {
                let mut news = h.reads_all();
                news.extend(h.reads_input(*child, usize::MAX));
                news
            });
            let expected: &[u8] = if *child == blocked {
                b"a\x0c"
            } else if i >= n {
                b"\x0c"
            } else {
                b""
            };
            assert_eq!(desk.there.0.borrow().holder.got(*child).0, expected);
        }
    }
}

#[test]
fn starts_wait_for_initial_integration_or_fail_closed() {
    for failure in [None, Some(ErrorCode::Timeout), Some(ErrorCode::NotNow)] {
        let (mut desk, mut window, start) = pi_before_load();
        desk.asks(&mut window, start);
        assert_eq!(desk.heard(&mut window), vec![Heard::Pending]);
        assert!(desk.is_at_work("LoadPi"));
        assert!(!desk.is_at_work("Looks { harness"));
        desk.holder(|holder| holder.reads_all());
        assert!(desk.there.0.borrow().holder.starting().is_empty());
        if let Some(why) = failure {
            if why == ErrorCode::Timeout {
                desk.later(super::LOAD_PI_WAIT + Duration::from_millis(1));
                // The request already made a tab: the engine reports a partial operation on timeout.
                assert_eq!(desk.heard(&mut window), vec![Heard::Finished(Box::new(Heard::Refused(ErrorCode::Interrupted)))]);
            } else {
                let slot = desk.there.0.borrow().jobs.iter().find_map(|(slot, job)| format!("{job:?}").contains("LoadPi").then_some(*slot)).unwrap();
                desk.there.0.borrow_mut().jobs.remove(&slot);
                desk.turn(Event::Done { slot, made: Err(Refusal::new(why, "load failed")) });
                assert_eq!(desk.heard(&mut window), vec![Heard::Finished(Box::new(Heard::Refused(why)))]);
            }
            drain_pi_jobs(&mut desk);
            desk.holder(|holder| holder.reads_all());
            assert!(desk.there.0.borrow().holder.starting().is_empty());
        } else {
            drain_pi_jobs(&mut desk);
            desk.holder(|holder| holder.reads_all());
            let child = desk.there.0.borrow().holder.starting()[0];
            desk.holder(|holder| vec![holder.starts(child)]);
            let world = desk.there.0.borrow();
            assert_eq!(world.holder.ran.len(), 1);
            assert!(world.holder.ran[0].launch.argv.windows(2).any(|w| w[0] == "-e" && w[1].ends_with("/extensions/deckhand")));
        }
    }
}

#[test]
fn autonomous_restart_waits_for_load_and_failed_spawn_keeps_the_previous_baseline() {
    let (mut desk, mut window, start) = pi_before_load();
    let agent = start_real_pi(&mut desk, &mut window, start).agent;
    let before = desk.model()[Pi].started.get(&agent).unwrap().clone();
    desk.asks(&mut window, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("voice-input").unwrap(), on: true });
    assert_eq!(desk.heard(&mut window), vec![Heard::Done]);
    desk.asks(&mut window, AgentRestart { which: AgentSet::One(OneAgent { agent: deckhand_protocol::agent::AgentRef::Agent(agent) }), losing_work: Some(true) });
    assert_eq!(desk.heard(&mut window), vec![Heard::Done]);
    drain_pi_jobs(&mut desk);
    desk.later(Duration::ZERO);
    desk.works("End(");
    desk.holder(|holder| holder.over().into_iter().map(|child| holder.says(child)).collect());
    desk.restart(Ends::Killed);
    desk.attaches();
    desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/usr/bin".into())].into()));
    desk.later(Duration::ZERO);
    assert!(desk.is_at_work("LoadPi"));
    assert!(!desk.is_at_work("Looks { harness"));
    drain_pi_jobs(&mut desk);
    desk.holder(|holder| holder.reads_all());
    let child = desk.there.0.borrow().holder.starting()[0];
    assert!(desk.model()[Pi].starting.get(&child).is_some());
    desk.holder(|holder| vec![holder.fails(child, deckhand_holder_wire::record::Step::Program, 2)]);
    assert!(desk.model()[Pi].starting.get(&child).is_none());
    assert_eq!(desk.model()[Pi].started.get(&agent), Some(&before));
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Extensions), Some(true));
}

#[test]
fn comments_and_pi_share_one_durable_delivery_sequence() {
    use deckhand_protocol::command::Command;
    let (mut desk, mut window, mut start) = pi_before_load();
    start.prompt = Some(Text::new("first").unwrap());
    let started = start_real_pi(&mut desk, &mut window, start);
    let agent = started.agent;
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge);
    desk.later(Duration::ZERO);
    let first = take_call(&mut desk, &mut bridge);
    let CallWhat::Prompt(p) = first.what else { panic!() };
    assert_eq!(p.delivery.get(), 1);
    answer_call(&mut desk, &mut bridge, first.call, Err(Refusal::new(ErrorCode::AlreadyDone, "typed")));
    let session = started.session.unwrap();
    desk.asks(&mut window, serde_json::from_value::<Command>(json!({"type":"comment.add","session": session,"on":{"kind":"window","component":"panel"},"text":"fix"})).unwrap());
    assert_eq!(desk.heard(&mut window), vec![Heard::Done]);
    desk.asks(&mut window, serde_json::from_value::<Command>(json!({"type":"comment.send","session":session,"which":{"all":true}})).unwrap());
    let comments = take_call(&mut desk, &mut bridge);
    let CallWhat::Prompt(p) = comments.what else { panic!() };
    assert_eq!(p.delivery.get(), 2);
    answer_call(&mut desk, &mut bridge, comments.call, Ok(()));
    desk.restart(Ends::Killed);
    desk.attaches();
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge);
    desk.does(|cx| {
        let _ = park_prompt(cx, agent, Text::new("more").unwrap()).unwrap();
    });
    let CallWhat::Prompt(p) = take_call(&mut desk, &mut bridge).what else { panic!() };
    assert_eq!(p.delivery.get(), 3);
    let other = AgentId::here(77);
    spawn_pi_agent_with_id(&mut desk, other, AgentRole::TabAgent, None, Some(TabId::here(77)));
    desk.does(|cx| assert_eq!(park_prompt(cx, other, Text::new("other").unwrap()).unwrap().1.get(), 1));
}

#[test]
fn crash_after_dispatch_or_while_parked_retries_same_delivery_id_after_restart() {
    let (mut desk, mut window, start_cmd) = pi_before_load();
    let agent = start_real_pi(&mut desk, &mut window, start_cmd).agent;

    // Case A: kill core AFTER dispatch commits, BEFORE bridge answers.
    let mut bridge1 = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge1);
    let mut d1 = None;
    desk.does(|cx| d1 = Some(park_prompt(cx, agent, Text::new("durable prompt").unwrap()).unwrap().1));
    let d1 = d1.unwrap();
    let call1 = take_call(&mut desk, &mut bridge1);
    assert!(matches!(call1.what, CallWhat::Prompt(GivePrompt { delivery, .. }) if delivery == d1));
    assert_eq!(prompt_state(desk.model(), agent).in_flight, Some(d1));

    // Kill the core before bridge answers -> holder keeps Pi child running; obligation survives in `pi_prompts` as `retrying`.
    desk.restart(Ends::Killed);
    desk.attaches();
    drain_pi_jobs(&mut desk);
    assert_eq!(prompt_state(desk.model(), agent).retrying, Some(d1));

    // Reconnect bridge and report Fact::Now -> core retries with the EXACT SAME delivery ID!
    let mut bridge2 = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    let mut retry_calls = send_now_calls(&mut desk, &mut bridge2);
    assert_eq!(retry_calls.len(), 1);
    let retry_call = retry_calls.pop().unwrap();
    assert!(matches!(retry_call.what, CallWhat::Prompt(GivePrompt { delivery, ref text, .. }) if delivery == d1 && text.as_str() == "durable prompt"));

    desk.leaves(&bridge2);
    assert_eq!(prompt_state(desk.model(), agent).retrying, Some(d1));
    let mut bridge2 = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    let retry_calls = send_now_calls(&mut desk, &mut bridge2);
    let [retry_call] = retry_calls.as_slice() else { panic!("one retry") };
    assert_eq!(retry_call.what, call1.what);
    // Bridge replies `AlreadyDone` (it had already received delivery #1 before crash) -> settles as `Ran`.
    answer_call(&mut desk, &mut bridge2, retry_call.call, Err(Refusal::new(ErrorCode::AlreadyDone, "already typed")));
    assert_eq!(prompt_state(desk.model(), agent).outcomes, vec![(1, d1, PromptOutcome::Ran)]);

    // Case B: kill core while a prompt is parked before readiness -> obligation survives and delivers same ID.
    desk.restart(Ends::Killed);
    desk.attaches();
    drain_pi_jobs(&mut desk);
    let mut d2 = None;
    desk.does(|cx| d2 = Some(park_prompt(cx, agent, Text::new("parked across crash").unwrap()).unwrap().1));
    let d2 = d2.unwrap();
    assert_eq!(d2.get(), d1.get() + 1);
    assert_eq!(prompt_state(desk.model(), agent).parked, Some(d2));

    desk.restart(Ends::Killed);
    desk.attaches();
    drain_pi_jobs(&mut desk);
    assert_eq!(prompt_state(desk.model(), agent).parked, Some(d2));

    let mut bridge3 = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    let mut parked_calls = send_now_calls(&mut desk, &mut bridge3);
    assert_eq!(parked_calls.len(), 1);
    let parked = parked_calls.pop().unwrap();
    assert!(matches!(parked.what, CallWhat::Prompt(GivePrompt { delivery, ref text, .. }) if delivery == d2 && text.as_str() == "parked across crash"));
    answer_call(&mut desk, &mut bridge3, parked.call, Ok(()));
    desk.later(START_WAIT - Duration::from_secs(1));
    for _ in 0..2 {
        desk.restart(Ends::Killed);
        desk.attaches();
        drain_pi_jobs(&mut desk);
    }
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge);
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, Some(d2));
    desk.later(Duration::from_secs(1));
    assert_eq!(prompt_state(desk.model(), agent).last_outcome, Some((d2, PromptOutcome::NeverBegan)));
}

#[test]
fn prompt_refusal_and_never_began_fail_waiter_and_notify_parent_owner() {
    let mut desk = Desk::new();
    let parent = AgentId::here(10);
    let child = AgentId::here(11);
    spawn_pi_agent_with_id(&mut desk, parent, AgentRole::TabAgent, None, Some(TabId::here(10)));
    spawn_pi_agent_with_id(&mut desk, child, AgentRole::TabAgent, Some(parent), None);

    // Connect parent bridge with takes_news=true so parent receives `NewsItem::Agent` notifications.
    let mut parent_bridge = connect_pi_bridge(&mut desk, parent, vec![IntegrationAbility::Prompt]);
    desk.asks(
        &mut parent_bridge,
        AgentReport { facts: vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] })], conversation: None, began: None, delivery_digest: None, takes_news: Some(true) },
    );
    assert_eq!(desk.heard(&mut parent_bridge), vec![Heard::Done]);

    let mut child_bridge = connect_pi_bridge_as(&mut desk, child, AgentRole::TabAgent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut child_bridge);

    // 1. Bridge refusal fails the `On<()>` waiter AND notifies parent owner.
    let mut on_refuse = None;
    desk.does(|cx| {
        let on = PI.act(cx, child, Do::Prompt(Text::new("do work").unwrap())).unwrap();
        on_refuse = Some(on);
    });
    // Activity MUST NOT be marked prompted/working before acceptance.
    assert!(matches!(activity::does(desk.model(), child), Some((ActivityState::Idle(_), _))));
    desk.does(|cx| {
        let on = on_refuse.take().unwrap();
        cx.begin(on, CaptureWaiter { key: "w1".into() }).unwrap();
    });
    let call1 = take_call(&mut desk, &mut child_bridge);
    answer_call(&mut desk, &mut child_bridge, call1.call, Err(Refusal::new(ErrorCode::NotNow, concat!("private diagnostic: password", "=sample"))));
    // Verify On<()> failed with NotNow, outcome recorded, AND parent received refusal news.
    assert_eq!(desk.model()[crate::probe::Probe].live("w1"), Some("err:NotNow"));
    let st = prompt_state(desk.model(), child);
    assert!(matches!(st.last_outcome, Some((_, PromptOutcome::Refused(ref r))) if r.code() == ErrorCode::NotNow));
    let stored: Vec<_> = desk.there.0.borrow().store.iter().filter(|((table, _), _)| table == "agent_news").map(|(_, row)| row.clone()).collect();
    assert!(stored.iter().any(|row| row.contains("prompt was refused")));
    assert!(stored.iter().all(|row| !row.contains("private diagnostic")));
    let mut parent_news = Vec::new();
    desk.does(|cx| {
        parent_news.extend(activity::takes(cx, parent));
    });
    assert!(
        parent_news.iter().any(|item| matches!(&item.news, NewsItem::Agent(n) if n.agent == child && n.result.as_ref().is_some_and(|r| r.as_str() == "The prompt was refused."))),
        "parent must receive refusal news, got {parent_news:?}"
    );

    // 2. Slash command that never begins a turn fails waiter as Timeout AND notifies parent owner.
    desk.does(|cx| {
        let on = PI.act(cx, child, Do::Prompt(Text::new("/compact").unwrap())).unwrap();
        cx.begin(on, CaptureWaiter { key: "w2".into() }).unwrap();
    });
    let call2 = take_call(&mut desk, &mut child_bridge);
    answer_call(&mut desk, &mut child_bridge, call2.call, Ok(()));
    desk.later(Duration::from_secs(15) + Duration::from_millis(10));

    assert_eq!(desk.model()[crate::probe::Probe].live("w2"), Some("err:Timeout"));
    let st2 = prompt_state(desk.model(), child);
    assert!(matches!(st2.last_outcome, Some((_, PromptOutcome::NeverBegan))));
    let mut parent_news2 = Vec::new();
    desk.does(|cx| parent_news2.extend(activity::takes(cx, parent)));
    assert!(
        parent_news2.iter().any(|item| matches!(&item.news, NewsItem::Agent(n) if n.agent == child && n.result.as_ref().is_some_and(|r| r.as_str().contains("did not start a turn")))),
        "parent must receive NeverBegan news, got {parent_news2:?}"
    );
    desk.does(|cx| {
        activity::known(cx, child, |k| k.account = Some(activity::Account { name: Line::new("other").unwrap(), folder: Place::new("/other").unwrap() }));
        let _ = PI.act(cx, child, Do::Prompt(Text::new("again").unwrap())).unwrap();
    });
    let call = take_call(&mut desk, &mut child_bridge);
    answer_call(&mut desk, &mut child_bridge, call.call, Err(Refusal::new(ErrorCode::NotNow, "busy")));
    desk.does(|cx| assert!(activity::takes(cx, parent).is_empty()));
}

#[test]
fn turn_began_before_bridge_ok_settles_ran_for_idle_and_followup() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge);

    // Case A: idle -> dispatch -> TurnBegan arrives BEFORE bridge Ok -> Ok arrives -> settles Ran immediately!
    let mut d1 = None;
    desk.does(|cx| d1 = Some(park_prompt(cx, agent, Text::new("fast turn").unwrap()).unwrap().1));
    let d1 = d1.unwrap();
    let call1 = take_call(&mut desk, &mut bridge);
    send_fact(&mut desk, &mut bridge, Fact::TurnBegan(TurnBeganFact { prompt: None }));
    answer_call(&mut desk, &mut bridge, call1.call, Ok(()));
    let st1 = prompt_state(desk.model(), agent);
    assert_eq!(st1.awaiting_start, None, "must not enter awaiting_start when TurnBegan already arrived");
    assert_eq!(st1.last_outcome, Some((d1, PromptOutcome::Ran)));

    // Advancing past 15s must NOT overwrite Ran with NeverBegan.
    desk.later(Duration::from_secs(20));
    assert_eq!(prompt_state(desk.model(), agent).outcomes, vec![(1, d1, PromptOutcome::Ran)]);

    // Case B: working -> dispatch follow-up -> old TurnEnded -> new TurnBegan BEFORE bridge Ok -> Ok arrives -> settles Ran!
    let mut d2 = None;
    desk.does(|cx| d2 = Some(park_prompt(cx, agent, Text::new("fast followup").unwrap()).unwrap().1));
    let d2 = d2.unwrap();
    let call2 = take_call(&mut desk, &mut bridge);
    send_fact(&mut desk, &mut bridge, Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None }));
    send_fact(&mut desk, &mut bridge, Fact::TurnBegan(TurnBeganFact { prompt: None }));
    answer_call(&mut desk, &mut bridge, call2.call, Ok(()));
    let st2 = prompt_state(desk.model(), agent);
    assert_eq!(st2.awaiting_start, None);
    assert_eq!(st2.followup, None);
    assert_eq!(st2.last_outcome, Some((d2, PromptOutcome::Ran)));
}

#[test]
fn never_began_timeout_is_fifteen_seconds_and_waits_for_blockers() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);
    send_now(&mut desk, &mut bridge);

    // 1. Background task started after accepted slash command blocks NeverBegan past 15s (and 20s).
    let mut d1 = None;
    desk.does(|cx| d1 = Some(park_prompt(cx, agent, Text::new("/bg-job").unwrap()).unwrap().1));
    let d1 = d1.unwrap();
    let call1 = take_call(&mut desk, &mut bridge);
    answer_call(&mut desk, &mut bridge, call1.call, Ok(()));
    send_fact(
        &mut desk,
        &mut bridge,
        Fact::TaskBegan(TaskBeganFact {
            task: Line::new("bg-block").unwrap(),
            kind: TaskKind::Command,
            title: Line::new("running").unwrap(),
            command: None,
            agent_type: None,
            model: None,
            conversation: None,
            timeout_ms: None,
            schedule: None,
            recurring: None,
            elsewhere: None,
            pid: None,
        }),
    );
    desk.later(Duration::from_secs(20));
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, Some(d1), "background task must block NeverBegan settlement");
    send_fact(
        &mut desk,
        &mut bridge,
        Fact::TaskEnded(TaskEndedFact { task: Line::new("bg-block").unwrap(), exit: None, failed: None, stopped: None, message: None, result: None, output: None, warnings: None, file: None }),
    );
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, None);
    assert_eq!(prompt_state(desk.model(), agent).last_outcome, Some((d1, PromptOutcome::NeverBegan)));

    // 2. Open dialog blocks NeverBegan past 15s (and 20s) until DialogClosed.
    let mut d2 = None;
    desk.does(|cx| d2 = Some(park_prompt(cx, agent, Text::new("/ask-user").unwrap()).unwrap().1));
    let d2 = d2.unwrap();
    let call2 = take_call(&mut desk, &mut bridge);
    answer_call(&mut desk, &mut bridge, call2.call, Ok(()));
    send_fact(&mut desk, &mut bridge, Fact::DialogOpened(DialogOpenedFact { dialog: Line::new("dlg1").unwrap(), question: Line::new("confirm?").unwrap(), waits_for: Some(WaitsFor::Question) }));
    desk.later(Duration::from_secs(20));
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, Some(d2), "open dialog must block NeverBegan settlement");
    let facts = vec![
        Fact::DialogClosed(DialogClosedFact { dialog: Line::new("dlg1").unwrap() }),
        Fact::TurnBegan(TurnBeganFact { prompt: None }),
        Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None }),
    ];
    desk.asks(&mut bridge, AgentReport { facts, conversation: None, began: None, delivery_digest: None, takes_news: None });
    assert_eq!(desk.heard(&mut bridge), vec![Heard::Done]);
    assert_eq!(prompt_state(desk.model(), agent).awaiting_start, None);
    assert_eq!(prompt_state(desk.model(), agent).outcomes, vec![(1, d1, PromptOutcome::NeverBegan), (2, d2, PromptOutcome::Ran)]);
}

#[test]
fn first_prompt_precedes_parked_and_expired_parked_never_dispatches() {
    // Part A: `sessions.first` (`first_pending`) prevents a parked prompt from overtaking the startup prompt.
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt]);

    desk.does(|cx| harness::set_first_pending(cx, agent, true));
    let mut later_d = None;
    desk.does(|cx| later_d = Some(park_prompt(cx, agent, Text::new("later prompt").unwrap()).unwrap().1));
    let later_d = later_d.unwrap();

    // Even after Fact::Now, `later prompt` MUST wait for the pending startup prompt.
    send_now(&mut desk, &mut bridge);
    assert_eq!(prompt_state(desk.model(), agent).parked, Some(later_d));
    assert_eq!(prompt_state(desk.model(), agent).in_flight, None);

    // Startup prompt delivered via `first_prompt` leaves BEFORE `later prompt`.
    desk.does(|cx| {
        let _ = PI.first_prompt(cx, agent, Text::new("startup first").unwrap()).unwrap();
        harness::set_first_pending(cx, agent, false);
    });
    let call_first = take_call(&mut desk, &mut bridge);
    assert!(matches!(call_first.what, CallWhat::Prompt(GivePrompt { ref text, .. }) if text.as_str() == "startup first"));
    answer_call(&mut desk, &mut bridge, call_first.call, Ok(()));
    let mut flush_calls = send_fact_calls(&mut desk, &mut bridge, Fact::TurnBegan(TurnBeganFact { prompt: None }));
    // Once first prompt settles as Ran, `later prompt` flushes!
    assert_eq!(flush_calls.len(), 1);
    let call_later = flush_calls.pop().unwrap();
    assert!(matches!(call_later.what, CallWhat::Prompt(GivePrompt { delivery, ref text, .. }) if delivery == later_d && text.as_str() == "later prompt"));

    // Part B: An expired parked prompt is removed and settled as Timeout BEFORE any flush can dispatch it.
    let mut desk2 = Desk::new();
    let agent2 = spawn_pi_agent(&mut desk2, AgentRole::TabAgent, Some(TabId::here(2)));
    let mut bridge2 = connect_pi_bridge(&mut desk2, agent2, vec![IntegrationAbility::Prompt]);
    let mut expired_d = None;
    desk2.does(|cx| expired_d = Some(park_prompt(cx, agent2, Text::new("too late").unwrap()).unwrap().1));
    let expired_d = expired_d.unwrap();

    // Advance past BOOT_WAIT -> deadline expires; even if Fact::Now arrives right after, ZERO calls leave.
    desk2.later(BOOT_WAIT + Duration::from_millis(1));
    let calls = send_now_calls(&mut desk2, &mut bridge2);
    assert!(calls.is_empty(), "expired parked prompt must never be dispatched: {calls:?}");
    assert!(matches!(prompt_state(desk2.model(), agent2).last_outcome, Some((d, PromptOutcome::Refused(ref r))) if d == expired_d && r.code() == ErrorCode::Timeout));
}

#[test]
fn restart_and_reload_refresh_saved_integration_baseline() {
    let mut desk = Desk::with_adapters();
    let home = String::from(desk.model().engine.home().unwrap().clone());
    let data = String::from(desk.model().engine.data().clone());
    let ver = "1.5.0-aabbccddeeff";
    let integ_dir = format!("{data}/v2/core/{ver}/pi");
    put_fake_integration(&desk, &integ_dir);
    {
        let world = desk.there.0.borrow();
        world.files.link(format!("{data}/v2/core/chosen/current"), format!("{data}/v2/core/{ver}"));
        let pi_bin = format!("{home}/.pi/agent/bin/pi");
        world.files.put(&pi_bin, "#!/bin/sh\n");
        world.files.mode(&pi_bin, 0o755);
        world.files.put(format!("{home}/.pi/agent/bin/package.json"), r#"{"name":"@earendil-works/pi-coding-agent","version":"1.4.0"}"#);
    }
    desk.there.0.borrow_mut().looks = Some(Rc::new(|_: &launch::Look| Ok(Looked { exit: Exit::Code(0), out: b"pi 1.4.0\n".to_vec(), err: vec![], cut: false })));

    // Boot cleanly with Link integration (drain initial LoadPi first so it doesn't overwrite).
    drain_pi_jobs(&mut desk);
    let mut integ = {
        let mut files = desk.there.0.borrow().files.files();
        load_integration(&mut files, &Place::new(&integ_dir).unwrap(), Some(ver), false).unwrap()
    };
    assert_eq!(integ.origin, Origin::Link);
    desk.attaches();
    desk.does(|cx| {
        launch::users_environment(cx, [("HOME".into(), home.clone()), ("PATH".into(), "/usr/bin".into())].into());
        workspace::holds(cx, [(workspace::Held::Chats, Place::new("/home/ada/chats").unwrap())]);
        set_integration(cx, Some(integ.clone()));
    });

    // Start a real Pi tab agent.
    let mut window = desk.window();
    let start_cmd: AgentStart = serde_json::from_value(json!({
        "harness": "pi",
        "place": AgentPlace::Session(AsSession { project: None })
    }))
    .unwrap();
    desk.asks(&mut window, start_cmd);
    assert_eq!(desk.heard(&mut window), vec![Heard::Pending]);
    drain_pi_jobs(&mut desk);
    desk.holder(|holder| holder.reads_all());
    let child = desk.there.0.borrow().holder.starting()[0];
    desk.asks(&mut window, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: Line::new("voice-input").unwrap(), on: true });
    assert_eq!(desk.heard(&mut window), vec![Heard::Done]);
    desk.holder(|holder| vec![holder.starts(child)]);
    let [CoreMessage::Finished(f)] = &desk.hears(&mut window)[..] else { panic!() };
    let agent = f.answer.clone().read::<AgentStart>().unwrap().agent;
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Extensions), Some(true));

    // Restart the same agent -> `pi_started` refreshes with new child & extension mask -> offer clears!
    desk.asks(&mut window, AgentRestart { which: AgentSet::One(OneAgent { agent: deckhand_protocol::agent::AgentRef::Agent(agent) }), losing_work: Some(true) });
    assert_eq!(desk.heard(&mut window), vec![Heard::Done]);
    drain_pi_jobs(&mut desk);
    desk.later(Duration::ZERO);
    desk.works("End(");
    desk.holder(|holder| holder.over().into_iter().map(|child| holder.says(child)).collect());
    desk.later(Duration::ZERO);
    drain_pi_jobs(&mut desk);
    desk.holder(|holder| holder.reads_all());
    let starting = desk.there.0.borrow().holder.starting();
    assert_eq!(starting.len(), 1, "expected restarted child to start");
    desk.holder(|holder| vec![holder.starts(starting[0])]);
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Extensions), None, "restarting agent must refresh pi_started baseline");

    // 2. Integration content changes on Link -> needs `/reload` (`OfferKind::Integration == Some(false)`).
    desk.there.0.borrow().files.put(format!("{integ_dir}/lib/bridge.ts"), "export const v = 42;");
    integ = {
        let mut files = desk.there.0.borrow().files.files();
        load_integration(&mut files, &Place::new(&integ_dir).unwrap(), Some(ver), false).unwrap()
    };
    desk.does(|cx| set_integration(cx, Some(integ.clone())));
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Integration), Some(false));
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Files), Some(false));

    // Complete `/reload` over bridge -> `pi_started` stamp refreshes -> reload offers clear!
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt, IntegrationAbility::Reload]);
    send_now(&mut desk, &mut bridge);
    desk.does(|cx| {
        let _ = PI.act(cx, agent, Do::Reload).unwrap();
    });
    let reload_call = take_call(&mut desk, &mut bridge);
    assert!(matches!(reload_call.what, CallWhat::Reload(_)));
    let sent = integ.stamp;
    integ.stamp += 1;
    desk.does(|cx| set_integration(cx, Some(integ.clone())));
    answer_call(&mut desk, &mut bridge, reload_call.call, Ok(()));
    assert_eq!(desk.model()[Pi].started.get(&agent).unwrap().stamp, sent);
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Files), Some(false));
    desk.does(|cx| {
        let _ = PI.act(cx, agent, Do::Reload).unwrap();
    });
    let stale = take_call(&mut desk, &mut bridge);
    integ.stamp += 1;
    desk.does(|cx| {
        set_integration(cx, Some(integ.clone()));
        let _ = PI.act(cx, agent, Do::Reload).unwrap();
    });
    let reload_call = take_call(&mut desk, &mut bridge);
    answer_call(&mut desk, &mut bridge, reload_call.call, Ok(()));
    answer_call(&mut desk, &mut bridge, stale.call, Ok(()));
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Integration), None, "successful reload must refresh pi_started stamp");
    assert_eq!(PI.needs(desk.model(), agent, OfferKind::Files), None);
}

#[test]
fn late_rename_answer_for_previous_conversation_never_renames_new_conversation() {
    let mut desk = Desk::new();
    let agent = spawn_pi_agent(&mut desk, AgentRole::TabAgent, Some(TabId::here(1)));
    let mut bridge = connect_pi_bridge(&mut desk, agent, vec![IntegrationAbility::Prompt, IntegrationAbility::Rename]);
    send_now(&mut desk, &mut bridge);
    send_conversation(&mut desk, &mut bridge, "conv-a");

    // Start rename for conversation A.
    desk.does(|cx| {
        let _ = PI.act(cx, agent, Do::Rename(Line::new("Title For A").unwrap())).unwrap();
    });
    let rename_call = take_call(&mut desk, &mut bridge);
    assert!(matches!(rename_call.what, CallWhat::SetTitle(SetTitle { ref title }) if title.as_str() == "Title For A"));

    // Agent switches to conversation B before A's SetTitle answer arrives.
    send_conversation(&mut desk, &mut bridge, "conv-b");
    desk.does(|cx| activity::known(cx, agent, |k| k.title = Some(Title { text: Words::new("Title For B"), by_user: false })));

    // Late Ok answer for conversation A MUST NOT overwrite conversation B's title!
    answer_call(&mut desk, &mut bridge, rename_call.call, Ok(()));
    let mut title_now = None;
    desk.does(|cx| activity::known(cx, agent, |k| title_now = k.title.clone()));
    assert_eq!(title_now.as_ref().map(|t| t.text.told()), Some("Title For B"), "late rename answer for conv-a must never rename conv-b");
}
