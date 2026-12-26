//! What a profile makes of a start, against two rules that are written from the plan (§3.12, §3.14) and share nothing with the code:
//! **never more than any one of its mode, its tools, its exclusions, its servers and its starter allows,** and **a provider that is paid
//! for by use only where the user wrote it down.** Both over all combinations, so there is no chance in it.

use std::{collections::BTreeSet, sync::LazyLock};

use deckhand_protocol::{
    activity::NonEmpty,
    command::library::ProfileFields,
    policy::{AgentRights, Level, Policies, Policy, Starting},
    which::{Everything, OrAll, TheseTools, Yes},
};

use super::*;

const WORDS: &[(&str, &[&str])] = &[("read", &["read", "ls"]), ("search", &["grep", "find"]), ("edit", &["edit", "write"]), ("execute", &["bash"]), ("web", &WEB)];
const WEB: [&str; 4] = ["web_search", "source_check", "fetch_content", "get_search_content"];
const READS: [&str; 5] = ["read", "ls", "grep", "find", "bash"];
const ASKS: [&str; 2] = ["agent_send", "wait"];
/// All that this harness has. (`painter` is somebody's extension: nobody knows what it does.)
const ALL: [&str; 16] = [
    "read", "ls", "grep", "find", "bash", "edit", "write", "web_search", "source_check", "fetch_content", "get_search_content", "bg_shell", "bg_control", "agent_send", "wait", "painter",
];

fn lines(of: &[&str]) -> Vec<Line> {
    of.iter().map(|it| line(it)).collect()
}
fn some(of: &[&str]) -> Option<Vec<Line>> {
    Some(lines(of))
}
fn these(of: &[&str]) -> Option<OrAll<TheseTools>> {
    Some(NonEmpty::new(lines(of)).map_or(OrAll::All(Everything { all: Yes }), |tools| OrAll::This(TheseTools { tools })))
}
fn starter(confinement: Confinement, shell: bool) -> (Policies, AgentRights) {
    let policies = Policies::new(Policy::preset(Level::Free));
    let rights = policies.rights(None, AgentRole::TabAgent, confinement, shell).unwrap();
    (policies, rights)
}
/// `policy`'s own answer for a child of this one.
fn child((policies, rights): &(Policies, AgentRights), asked: &Bounds) -> AgentRights {
    let starting =
        Starting { place: Reach::OwnSession, beside: false, for_job: false, policies, project: None, confinement: Confinement::None, shell: true, asked: Some(asked) };
    rights.child(&starting).unwrap()
}
/// Started by one that may everything, on a model that `starter` names.
fn picks(role: &str, builtin: bool, fields: &ProfileFields, asked: &Wants<'_>, starter: &str, tools: Option<&[&str]>, models: Models<'_>) -> Result<Picked, Refusal> {
    static BY: LazyLock<(Policies, AgentRights)> = LazyLock::new(|| super::picks::starter(Confinement::None, true));
    let role = line(role);
    let (tools, starter) = (tools.map(|tools| tools.iter().copied().collect()), (!starter.is_empty()).then(|| line(starter)));
    let has = Has { words: WORDS, tools: tools.as_ref(), models };
    pick(&Profile { role: &role, builtin, fields }, asked, starter.as_ref(), &has, |bounds| Ok(child(&BY, bounds)))
}
fn plainly(role: &str, builtin: bool, fields: &ProfileFields, tools: &[&str]) -> Result<Picked, Refusal> {
    picks(role, builtin, fields, &Wants::default(), "", Some(tools), Models::Any)
}
fn only(picked: &Picked) -> BTreeSet<&str> {
    picked.tools.only.iter().flatten().map(String::as_str).collect()
}
fn is_given(tools: &Tools, name: &str) -> bool {
    !tools.without.contains(name) && tools.only.as_ref().is_none_or(|only| only.contains(name))
}
fn says(picked: &Picked, words: &str) -> bool {
    picked.warnings.iter().any(|it| it.as_str().contains(words))
}

// ---- rights

#[derive(Debug, Clone, Copy)]
struct Case {
    role: &'static str,
    mode: Option<&'static str>,
    tools: Option<&'static [&'static str]>,
    without: &'static [&'static str],
    servers: &'static [&'static str],
    starter: (Confinement, bool),
    asked: (Confinement, bool),
}
/// The rule, tool by tool.
impl Case {
    fn reads(&self) -> bool {
        self.mode.map_or(self.role == "researcher", |mode| mode != "writer")
    }
    fn starter_reads(&self) -> bool {
        [self.starter.0, self.asked.0].contains(&Confinement::ReadOnly)
    }
    fn excludes(&self, name: &str) -> bool {
        self.without.iter().any(|word| Self::means(word).contains(&name))
    }
    fn means(word: &'static str) -> Vec<&'static str> {
        WORDS.iter().find(|(it, _)| *it == word).map_or(vec![word], |(_, names)| names.to_vec())
    }
    fn names(&self, name: &str) -> bool {
        self.tools.is_some_and(|tools| tools.iter().any(|word| Self::means(word).contains(&name)))
    }
    fn shell(&self) -> bool {
        self.starter.1 && self.asked.1 && !self.excludes("bash") && (self.tools.is_none() || self.names("bash"))
    }
    fn may(&self, name: &str) -> bool {
        let is_deckhands_own = self.role != "painters" && ASKS.contains(&name);
        let by_list = match self.tools {
            Some(_) => self.names(name) || is_deckhands_own,
            None if self.reads() || self.starter_reads() => READS.contains(&name) || ASKS.contains(&name) || self.role == "researcher" && WEB.contains(&name),
            None => true,
        };
        let by_bounds = match name {
            "bash" => self.shell(),
            "bg_shell" | "bg_control" => self.shell() && !self.reads() && !self.starter_reads(),
            "edit" | "write" => !self.reads() && !self.starter_reads(),
            "painter" => !self.starter_reads(),
            _ => true,
        };
        by_list && by_bounds && !self.excludes(name)
    }
    fn all_servers(&self) -> bool {
        let named = self.servers == ["*"] || self.servers.is_empty() && self.names("mcp");
        named && !self.starter_reads() && !self.excludes("mcp")
    }
    fn server(&self, name: &str) -> bool {
        self.servers.iter().any(|it| it.trim_start_matches("mcp:") == name) && !self.starter_reads() && !self.excludes(name) && !self.excludes(&format!("mcp:{name}"))
    }
}
const BY: [(Confinement, bool); 4] = [(Confinement::None, true), (Confinement::None, false), (Confinement::ReadOnly, true), (Confinement::ReadOnly, false)];
fn all_cases() -> impl Iterator<Item = Case> {
    const TOOLS: [Option<&[&str]>; 7] =
        [None, Some(&["read"]), Some(&["read", "edit", "execute"]), Some(&["read", "painter", "mcp"]), Some(&["web", "write"]), Some(&["bg_shell", "bg_control", "bash"]), Some(&["bg_shell"])];
    const WITHOUT: [&[&str]; 8] = [&[], &["edit"], &["write"], &["execute", "web"], &["mcp"], &["painter", "wait"], &["mcp:blender"], &["blender"]];
    const SERVERS: [&[&str]; 3] = [&[], &["mcp:blender", "github"], &["*"]];
    let who = ["worker", "researcher", "painters"].into_iter().flat_map(|role| [None, Some("writer"), Some("Read-Only"), Some("writr")].map(|mode| (role, mode)));
    let what = move |(role, mode)| TOOLS.into_iter().flat_map(move |tools| WITHOUT.into_iter().flat_map(move |without| SERVERS.map(|servers| (role, mode, tools, without, servers))));
    who.flat_map(what).flat_map(|(role, mode, tools, without, servers)| {
        BY.into_iter().flat_map(move |starter| BY.map(|asked| Case { role, mode, tools, without, servers, starter, asked }))
    })
}
#[test]
fn nobody_has_more_than_any_one_of_mode_tools_exclusions_servers_and_starter_allows() {
    let (all, mut seen) = (ALL.into_iter().collect::<BTreeSet<_>>(), [0; 4]);
    // (what `policy` says to the few bounds that there are: asked each time, that alone would take twenty seconds)
    let bounds = |(confinement, shell)| Bounds { confinement, shell, ..Bounds::none() };
    let says_policy = BY.map(|by| (by, starter(by.0, by.1))).map(|(by, whose)| (by, BY.map(|asks| child(&whose, &bounds(asks))), whose.1));
    for case in all_cases() {
        let (mode, tools) = (case.mode.map(line), case.tools.map(|it| these(it).unwrap()));
        let fields = ProfileFields { mode, tools, without_tools: some(case.without), mcp_servers: some(case.servers), ..ProfileFields::default() };
        let asked = bounds(case.asked);
        let (_, children, whose) = says_policy.iter().find(|(by, ..)| *by == case.starter).unwrap();
        let child = |asks: &Bounds| children[BY.iter().position(|by| *by == (asks.confinement, asks.shell)).unwrap()].clone();
        let (role, has) = (line(case.role), Has { words: WORDS, tools: Some(&all), models: Models::Any });
        let profile = Profile { role: &role, builtin: case.role != "painters", fields: &fields };
        let picked = pick(&profile, &Wants { rights: Some(&asked), ..Wants::default() }, None, &has, |asks| Ok(child(asks))).unwrap_or_else(|why| panic!("{case:?}: {why:?}"));

        assert_eq!(picked.bounds, bounds((picked.bounds.confinement, picked.bounds.shell)), "{case:?}");
        let has = child(&picked.bounds);
        assert!(has.bounds.confinement >= whose.bounds.confinement && has.bounds.shell <= whose.bounds.shell, "{case:?}: more than whoever starts it");
        assert_eq!((has.bounds.confinement == Confinement::ReadOnly, has.bounds.shell), (case.reads() || case.starter_reads(), case.shell()), "{case:?}");
        for name in ALL {
            assert_eq!(is_given(&picked.tools, name), case.may(name), "{name} of {case:?}: {:?}", picked.tools);
        }
        assert_eq!(is_given(&picked.tools, "mcp"), case.all_servers(), "all servers of {case:?}: {:?}", picked.tools);
        for name in ["blender", "github", "*"] {
            assert_eq!(picked.tools.servers.contains(name), name != "*" && case.server(name), "{name} of {case:?}: {:?}", picked.tools);
        }
        assert!(picked.tools.only.iter().flatten().all(|name| !picked.tools.without.contains(name)), "{case:?}: both given and kept from it");
        assert_eq!(says(&picked, "can't be read"), case.mode == Some("writr"), "{case:?}");
        assert_eq!(says(&picked, "only reads this time"), !case.reads() && case.starter_reads(), "{case:?}");
        let happens = [picked.tools.only.is_none(), !picked.tools.servers.is_empty(), case.all_servers(), is_given(&picked.tools, "painter") && case.reads()];
        seen.iter_mut().zip(happens).for_each(|(seen, now)| *seen += usize::from(now));
    }
    assert!(seen.iter().all(|seen| *seen > 0), "something never happened: {seen:?}");
}

/// The whole way: what is picked goes into a wish, and `policy` and the harness hold it.
#[test]
fn what_is_picked_is_what_the_program_is_started_with() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let (role, fields, has) = (line("reviewer"), ProfileFields::default(), Has { words: WORDS, tools: None, models: Models::Any });
    let by = |asked: &Bounds| StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: false, for_job: false, asked: Some(Box::new(asked.clone())) };
    let origin = |asked: &Bounds| policy::Origin::new(by(asked), Some(ProjectId::here(1)), Confinement::None, true);
    let profile = Profile { role: &role, builtin: true, fields: &fields };
    let picked = pick(&profile, &Wants::default(), None, &has, |bounds| policy::would(desk.model(), &agent(2), &origin(bounds))).unwrap();
    runs(&mut desk, &Wish { by: by(&picked.bounds), ..wish(2, Talk::New) });
    let rights = policy::rights_of(desk.model(), &agent(2)).unwrap().all();
    assert_eq!((rights.confinement, rights.shell), (Confinement::ReadOnly, true));
    // Whoever may start none hears `policy`'s own reason.
    let refused = pick(&profile, &Wants::default(), None, &has, |_| Err(Refusal::new(ErrorCode::GivenLess, "Not there.")));
    assert_eq!(refused.unwrap_err().message(), "Not there.");
}

// ---- tools that aren't there

#[test]
fn a_named_tool_that_is_missing_refuses_the_start_and_a_tool_for_the_web_is_a_warning() {
    let without = |gone: &[&str]| ALL.into_iter().filter(|name| !gone.contains(name)).collect::<Vec<_>>();
    // (v1's cases of the researcher: no tool for the web, and two of them)
    let none = plainly("researcher", true, &ProfileFields::default(), &without(&WEB)).unwrap();
    assert_eq!((only(&none), none.warnings.len()), (READS.into_iter().chain(ASKS).collect(), 4));
    let two = plainly("researcher", true, &ProfileFields::default(), &without(&WEB[1..3])).unwrap();
    assert!(only(&two).contains("web_search") && !only(&two).contains("source_check") && says(&two, "source_check") && !says(&two, "web_search"));

    let named = |tools: &[&str]| ProfileFields { tools: these(tools), ..ProfileFields::default() };
    let missing = |role: &str, builtin, fields: &ProfileFields, tools: &[&str], needs: &[&str], gone: &[&str]| {
        let needs = lines(needs);
        let refused = picks(role, builtin, fields, &Wants { tools: &needs, ..Wants::default() }, "", Some(tools), Models::Any);
        let why = refused.expect_err("it starts without a tool that it needs");
        assert_eq!(why.code(), ErrorCode::MissingTools);
        assert!(gone.iter().all(|it| why.message().contains(it)), "{gone:?}: {}", why.message());
    };
    // A changed profile that can't be started never becomes the built-in one of its name.
    missing("worker", true, &named(&["read", "painter"]), &without(&["painter"]), &[], &["worker", "painter"]);
    missing("painters", false, &named(&["read", "edit"]), &without(&["write"]), &[], &["edit"]);
    // What was asked for: not there, not in the profile, excluded, or more than it may.
    missing("worker", true, &named(&[]), &without(&WEB), &["web"], &["web"]);
    missing("worker", true, &named(&["read"]), &ALL, &["read", "bash"], &["bash"]);
    missing("worker", true, &ProfileFields { without_tools: some(&["painter"]), ..ProfileFields::default() }, &ALL, &["painter"], &["painter"]);
    missing("reviewer", true, &ProfileFields::default(), &ALL, &["edit"], &["edit"]);
    let needs = lines(&["read", "web", "painter"]);
    assert!(picks("worker", true, &ProfileFields::default(), &Wants { tools: &needs, ..Wants::default() }, "", Some(&ALL), Models::Any).is_ok());
    // Nobody can tell which there are: that isn't none.
    assert!(picks("worker", true, &named(&["read", "painter"]), &Wants { tools: &needs[..1], ..Wants::default() }, "", None, Models::Any).is_ok());
}

// ---- the model

/// v1's cases (`integrations/pi/test/agents.test.ts:436–453`, `:483–500`), in its order. Where v2 does something else, the line says so.
#[test]
fn v1s_cases_choose_the_same_model() {
    const ALL: [&str; 5] = ["antigravity/default", "antigravity/gemini-4-neon", "anthropic/claude-opus-5-5", "claude-bridge/claude-opus-5-5", "openai-codex/gpt-5.4"];
    const GEMINI: &str = "antigravity/gemini-4-neon";
    const PAID: &str = "openai/gpt-4o-mini";
    const TWO: [&str; 2] = ["claude-bridge/claude-opus-5-5", PAID];
    type Row = (&'static str, &'static str, Option<bool>, &'static [&'static str], &'static str, &'static [&'static str], Option<&'static str>, &'static str);
    let cases: [Row; 12] = [
        ("reviewer", "", None, &[], GEMINI, &ALL, Some(ALL[3]), ""),
        ("reviewer", GEMINI, Some(false), &[], GEMINI, &ALL, Some(GEMINI), ""),
        ("reviewer", GEMINI, None, &[ALL[4]], "google/gemini-3-pro", &ALL, Some(ALL[4]), ""),
        ("worker", "missing/model-x", None, &[ALL[4], ALL[3]], GEMINI, &ALL, Some(ALL[4]), ""),
        ("worker", "inherit", None, &[], GEMINI, &ALL, None, ""),
        // (v2 says so besides, in the next and in the last three)
        ("reviewer", "", None, &[], TWO[0], &TWO, None, "there is no other one"),
        ("reviewer", "", None, &[PAID], TWO[0], &TWO, Some(PAID), ""),
        // The rest of v1's rule, that its own test leaves out.
        ("reviewer", "", None, &[], ALL[3], &["antigravity/default"], Some("antigravity/default"), ""),
        ("worker", "OPUS", None, &[], GEMINI, &ALL, Some(ALL[3]), ""),
        ("reviewer", GEMINI, None, &[], GEMINI, &[GEMINI, "google/gemini-3-pro"], Some(GEMINI), "there is no other one"),
        ("worker", "missing/model-x", None, &[], GEMINI, &ALL, None, "There is no model missing/model-x"),
        // (v1 took the paid one here, though the user never wrote its provider)
        ("worker", "gpt-4o-mini", None, &[], TWO[0], &TWO, None, "may be paid for by use"),
    ];
    for (role, model, other_provider, fallbacks, starter, all, wants, says_so) in cases {
        let fields = ProfileFields { model: (!model.is_empty()).then(|| line(model)), other_provider, fallback_models: some(fallbacks), ..ProfileFields::default() };
        let picked = picks(role, true, &fields, &Wants::default(), starter, None, Models::These(&lines(all))).unwrap();
        assert_eq!(picked.model.as_ref().map(Line::as_str), wants, "{role} {model} {fallbacks:?} for {starter}");
        assert_eq!((picked.warnings.len(), says(&picked, says_so)), (usize::from(!says_so.is_empty()), !says_so.is_empty()), "{role} {model}: {:?}", picked.warnings);
    }
}

/// Every list of models that there is, that is empty or that couldn't be read, with every starter, profile and wish.
#[test]
fn a_provider_paid_for_by_use_is_only_taken_where_the_user_wrote_it() {
    const MODELS: [&str; 5] = ["anthropic/opus", "claude-bridge/opus", "antigravity/default", "antigravity/gemini", "acme/gpt"];
    const BY_USE: [&str; 2] = ["anthropic/", "acme/"];
    const NAMES: [&str; 6] = ["", "opus", "anthropic/opus", "antigravity/gemini", "acme/gpt", "gone/away"];
    const SECOND: [&str; 4] = ["", "anthropic/opus", "antigravity/gemini", "acme/gpt"];
    let maker = |model: &str| ["opus", "sonnet", "acme"].iter().find(|it| model.contains(**it)).map_or("google", |it| if *it == "acme" { "acme" } else { "anthropic" });
    let name = |it: &str| (!it.is_empty()).then(|| line(it));
    let mut seen = [0; 5];
    for (list, starter, own) in (0..34_usize).flat_map(|list| ["", "claude-bridge/opus", "anthropic/sonnet"].into_iter().flat_map(move |by| NAMES.map(|own| (list, by, own)))) {
        let all: Vec<_> = MODELS.into_iter().enumerate().filter(|(n, _)| list & 1 << n != 0).map(|(_, it)| it).collect();
        let as_lines = lines(&all);
        let models = [Models::These(&as_lines), Models::Unread, Models::Any][list.saturating_sub(31).min(2)];
        // (whoever asks for one gets that one or none, whatever else the profile wants)
        let asks = NAMES.into_iter().flat_map(|asks| [false, true].map(|it| if asks.is_empty() { (asks, false, it) } else { (asks, it, true) }));
        for (second, (asks, by_user, other)) in SECOND.into_iter().flat_map(|second| asks.clone().map(move |asks| (second, asks))) {
            let fields = ProfileFields { model: name(own), fallback_models: name(second).map(|it| vec![it]), other_provider: Some(other), ..ProfileFields::default() };
            let wants = name(asks);
            let case = format!("{own} {second} {asks} (by the user: {by_user}, another: {other}) for {starter} of {all:?} {}", list.saturating_sub(31));
            let picked = match picks("mine", false, &fields, &Wants { by_user, model: wants.as_ref(), ..Wants::default() }, starter, None, models) {
                Ok(picked) => picked,
                Err(why) => {
                    assert!(!asks.is_empty() && [ErrorCode::NotFound, ErrorCode::NotNow, ErrorCode::UserOnly].contains(&why.code()), "{case}: {why:?}");
                    // What couldn't be looked at isn't said to be missing.
                    assert!(why.code() != ErrorCode::NotFound || matches!(models, Models::These(_)), "{case}: {why:?}");
                    seen[0] += usize::from(why.code() == ErrorCode::UserOnly);
                    seen[1] += usize::from(why.code() == ErrorCode::NotNow);
                    continue;
                }
            };
            let Some(model) = picked.model.as_ref().map(Line::as_str) else {
                assert!(asks.is_empty(), "{case}: it isn't the one that was asked for, and nobody says so");
                assert!(own.is_empty() && second.is_empty() || !picked.warnings.is_empty(), "{case}: nobody says that it runs on another one");
                continue;
            };
            let is_starters = starter.split_once('/').is_some_and(|(provider, _)| model.starts_with(&format!("{provider}/")));
            let is_written = [own, second].contains(&model) || by_user && asks == model;
            assert!(!BY_USE.iter().any(|by_use| model.starts_with(by_use)) || is_starters || is_written, "{case}: {model} costs money, and nobody wrote it down");
            seen[2] += usize::from(is_written && model.starts_with("acme/"));
            if let Models::These(_) = models {
                assert!(all.contains(&model), "{case}: there is no {model}");
            } else {
                assert!(matches!(models, Models::Any) || model.contains('/'), "{case}: nobody can tell whose {model} is");
            }
            // Another provider is only given up if there is none that could be taken.
            if other && asks.is_empty() && !starter.is_empty() && maker(model) == maker(starter) {
                assert!(says(&picked, "runs on the provider of whoever starts it"), "{case}");
                assert!(!all.iter().any(|it| it.starts_with("antigravity/")), "{case}: {model} instead of a subscription of another provider");
                seen[3] += 1;
            }
            seen[4] += usize::from(model == "antigravity/default");
        }
    }
    assert!(seen.iter().all(|seen| *seen > 0), "something never happened: {seen:?}");
}

// ---- the rest

/// A changed researcher of v1's (`agents.test.ts:457–500`), and the servers of `:571–607`.
#[test]
fn v1s_changed_profiles_come_to_the_same() {
    let fields = ProfileFields {
        mode: name_of("writer"),
        model: name_of("claude-bridge/claude-sonnet-4-6"),
        thinking: name_of("medium"),
        tools: these(&["read", "search", "edit", "web"]),
        without_tools: some(&["write"]),
        mcp_servers: some(&["blender"]),
        timeout_ms: 45_000.try_into().ok(),
        ..ProfileFields::default()
    };
    let has: Vec<_> = ALL.into_iter().filter(|name| !WEB[1..].contains(name)).collect();
    let picked = plainly("researcher", true, &fields, &has).unwrap();
    assert_eq!(only(&picked), ["read", "ls", "grep", "find", "edit", "web_search"].into_iter().chain(ASKS).collect());
    assert_eq!((picked.tools.servers, picked.tools.without.contains("write")), (["blender".to_string()].into(), true));
    assert_eq!((picked.model, picked.thinking, picked.at_most), (fields.model.clone(), fields.thinking.clone(), Some(Duration::from_secs(45))));
    // (v1 gave it no shell either, and v2 has a word for that)
    assert_eq!((picked.bounds.confinement, picked.bounds.shell), (Confinement::None, false));

    let servers = |of: &[&str]| plainly("blender-artist", false, &ProfileFields { mcp_servers: some(of), ..ProfileFields::default() }, &ALL).unwrap().tools;
    assert_eq!((servers(&["mcp:blender", "github"]).servers.len(), is_given(&servers(&["mcp:blender", "github"]), "mcp")), (2, false));
    assert_eq!((servers(&["*"]).servers.len(), is_given(&servers(&["*"]), "mcp")), (0, true));
}
fn name_of(it: &str) -> Option<Line> {
    Some(line(it))
}

#[test]
fn deckhands_own_four_are_as_their_templates_say_and_what_was_asked_for_comes_first() {
    macro_rules! template {
        ($role:literal) => {
            ($role, include_str!(concat!("../../../../deckhand-protocol/templates/roles/", $role, ".md")))
        };
    }
    let given = |role: &str, builtin, fields: &ProfileFields, asked: &Wants<'_>| picks(role, builtin, fields, asked, "claude-bridge/opus", None, Models::Unread).unwrap();
    for (role, text) in [template!("worker"), template!("reviewer"), template!("researcher"), template!("simplifier")] {
        let says_it = |key: &str| text.lines().find_map(|line| line.strip_prefix(&format!("pi {key}: ")));
        let picked = given(role, true, &ProfileFields::default(), &Wants::default());
        assert_eq!(picked.thinking.as_ref().map(Line::as_str), says_it("thinking"), "{role}");
        assert_eq!(picked.bounds.confinement == Confinement::None, says_it("mode") == Some("writer"), "{role}");
        assert_eq!(says(&picked, "couldn't read which models"), says_it("crossProvider") == Some("true"), "{role}");
        assert_eq!((picked.at_most, picked.model), (None, None), "{role}");
        // One of the user's own that has its name isn't one of the four.
        let mine = given(role, false, &ProfileFields::default(), &Wants::default());
        assert_eq!((mine.thinking, mine.bounds, mine.tools.only), (None, Bounds::none(), None), "{role}");
    }
    let fields = ProfileFields { thinking: name_of("low"), model: name_of("antigravity/gemini"), timeout_ms: 2_147_483_647.try_into().ok(), ..ProfileFields::default() };
    let (thinking, model) = (line("max"), line("openai-codex/gpt"));
    let asked = Wants { thinking: Some(&thinking), model: Some(&model), ..Wants::default() };
    let (its, others) = (given("worker", true, &fields, &Wants::default()), given("worker", true, &fields, &asked));
    assert_eq!((its.thinking, its.model, its.at_most), (fields.thinking.clone(), fields.model.clone(), None), "v1's largest number is no limit");
    assert_eq!((others.thinking, others.model), (Some(thinking.clone()), Some(model.clone())));
}
