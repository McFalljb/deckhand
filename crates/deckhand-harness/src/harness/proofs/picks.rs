//! What a profile makes of a start, against two rules that are written from the plan (§3.12, §3.14) and share nothing with the code:
//! **never more than any one of its mode, its tools, its exclusions, its servers and its starter allows,** and **a provider that is paid
//! for by use only where somebody wrote it down,** which is told if an agent did. Both over all combinations, so there is no chance in it.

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
const ALL: [&str; 16] =
    ["read", "ls", "grep", "find", "bash", "edit", "write", "web_search", "source_check", "fetch_content", "get_search_content", "bg_shell", "bg_control", "agent_send", "wait", "painter"];
const PAIR: [&str; 2] = ["bg_shell", "bg_control"];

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
    let starting = Starting { place: Reach::OwnSession, beside: false, for_job: false, policies, project: None, confinement: Confinement::None, shell: true, asked: Some(asked) };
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
    servers: Option<&'static [&'static str]>,
    starter: (Confinement, bool),
    asked: (Confinement, bool),
}
/// The rule, tool by tool.
impl Case {
    fn reads(&self) -> bool {
        self.mode.is_some_and(|mode| mode != "writer")
    }
    fn starter_reads(&self) -> bool {
        [self.starter.0, self.asked.0].contains(&Confinement::ReadOnly)
    }
    fn excludes(&self, name: &str) -> bool {
        self.without.iter().any(|word| Self::means(word).contains(&name) || PAIR.contains(word) && PAIR.contains(&name))
    }
    fn means(word: &'static str) -> Vec<&'static str> {
        WORDS.iter().find(|(it, _)| *it == word).map_or(vec![word], |(_, names)| names.to_vec())
    }
    fn names(&self, name: &str) -> bool {
        self.tools.is_some_and(|tools| tools.iter().any(|word| Self::means(word).contains(&name) || PAIR.contains(word) && PAIR.contains(&name)))
    }
    fn shell(&self) -> bool {
        self.starter.1 && self.asked.1 && !self.excludes("bash") && (self.tools.is_none() || self.names("bash"))
    }
    fn may(&self, name: &str) -> bool {
        let by_list = match self.tools {
            Some(_) => self.names(name),
            None if self.reads() || self.starter_reads() => READS.contains(&name) || ASKS.contains(&name),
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
    /// `None`: nobody says anything about them.
    fn servers(&self) -> Option<Vec<&'static str>> {
        match self.servers {
            None if !self.reads() && !self.starter_reads() => None,
            Some(named) if !self.starter_reads() => Some(named.iter().copied().filter(|name| !self.excludes(name)).collect()),
            _ => Some(vec![]),
        }
    }
    /// A ban that nobody could hold.
    fn bans_what_isnt_there(&self) -> bool {
        self.excludes("blender") && !self.servers.is_some_and(|named| named.contains(&"blender"))
    }
}
const BY: [(Confinement, bool); 4] = [(Confinement::None, true), (Confinement::None, false), (Confinement::ReadOnly, true), (Confinement::ReadOnly, false)];
fn all_cases() -> impl Iterator<Item = Case> {
    const TOOLS: [Option<&[&str]>; 7] =
        [None, Some(&["read"]), Some(&["read", "edit", "execute"]), Some(&["read", "painter"]), Some(&["web", "write"]), Some(&["bg_shell", "bg_control", "bash"]), Some(&["bg_shell"])];
    const WITHOUT: [&[&str]; 7] = [&[], &["edit"], &["write"], &["execute", "web"], &["bg_control"], &["painter", "wait"], &["blender"]];
    const SERVERS: [Option<&[&str]>; 4] = [None, Some(&[]), Some(&["blender", "github"]), Some(&["*"])];
    let who = ["worker", "researcher", "painters"].into_iter().flat_map(|role| [None, Some("writer"), Some("Read-Only"), Some("writr")].map(|mode| (role, mode)));
    let what = move |(role, mode)| TOOLS.into_iter().flat_map(move |tools| WITHOUT.into_iter().flat_map(move |without| SERVERS.map(|servers| (role, mode, tools, without, servers))));
    who.flat_map(what).flat_map(|(role, mode, tools, without, servers)| BY.into_iter().flat_map(move |starter| BY.map(|asked| Case { role, mode, tools, without, servers, starter, asked })))
}
#[test]
fn nobody_has_more_than_any_one_of_mode_tools_exclusions_servers_and_starter_allows() {
    // (none of the lists of a case has five, so each two of their entries come together)
    nobody_has_more(5);
}
#[test]
#[ignore = "the same for long: each case, and not only every fifth"]
fn nobody_has_more_than_any_one_allows_in_any_case() {
    nobody_has_more(1);
}
fn nobody_has_more(every: usize) {
    let (all, mut seen) = (ALL.into_iter().collect::<BTreeSet<_>>(), [0; 5]);
    // (what `policy` says to the few bounds that there are: asked each time, that alone would take twenty seconds)
    let bounds = |(confinement, shell)| Bounds { confinement, shell, ..Bounds::none() };
    let says_policy = BY.map(|by| (by, starter(by.0, by.1))).map(|(by, whose)| (by, BY.map(|asks| child(&whose, &bounds(asks))), whose.1));
    for case in all_cases().step_by(every) {
        let (mode, tools) = (case.mode.map(line), case.tools.map(|it| these(it).unwrap()));
        let fields = ProfileFields { mode, tools, without_tools: some(case.without), mcp_servers: case.servers.map(lines), ..ProfileFields::default() };
        let asked = bounds(case.asked);
        let (_, children, whose) = says_policy.iter().find(|(by, ..)| *by == case.starter).unwrap();
        let child = |asks: &Bounds| children[BY.iter().position(|by| *by == (asks.confinement, asks.shell)).unwrap()].clone();
        let (role, has) = (line(case.role), Has { words: WORDS, tools: Some(&all), models: Models::Any });
        let profile = Profile { role: &role, builtin: case.role != "painters", fields: &fields };
        let picked = pick(&profile, &Wants { rights: Some(&asked), ..Wants::default() }, None, &has, |asks| Ok(child(asks)));
        if case.bans_what_isnt_there() {
            assert_eq!(picked.expect_err("a ban that nobody holds").code(), ErrorCode::BadArguments, "{case:?}");
            seen[4] += 1;
            continue;
        }
        let picked = picked.unwrap_or_else(|why| panic!("{case:?}: {why:?}"));

        assert_eq!(picked.bounds, bounds((picked.bounds.confinement, picked.bounds.shell)), "{case:?}");
        let has = child(&picked.bounds);
        assert!(has.bounds.confinement >= whose.bounds.confinement && has.bounds.shell <= whose.bounds.shell, "{case:?}: more than whoever starts it");
        assert_eq!((has.bounds.confinement == Confinement::ReadOnly, has.bounds.shell), (case.reads() || case.starter_reads(), case.shell()), "{case:?}");
        for name in ALL {
            assert_eq!(is_given(&picked.tools, name), case.may(name), "{name} of {case:?}: {:?}", picked.tools);
        }
        let servers = picked.tools.servers.as_ref().map(|servers| match servers {
            OrAll::All(_) => vec!["*"],
            OrAll::This(these) => these.iter().map(String::as_str).collect(),
        });
        assert_eq!(servers, case.servers(), "servers of {case:?}");
        assert!(picked.tools.only.iter().flatten().all(|name| !picked.tools.without.contains(name)), "{case:?}: both given and kept from it");
        assert_eq!(says(&picked, "can't be read"), case.mode == Some("writr"), "{case:?}");
        assert_eq!(says(&picked, "only reads this time"), !case.reads() && case.starter_reads(), "{case:?}");
        let happens = [picked.tools.only.is_none(), servers.is_none(), servers == Some(vec!["*"]), is_given(&picked.tools, "painter") && case.reads()];
        seen.iter_mut().zip(happens).for_each(|(seen, now)| *seen += usize::from(now));
    }
    assert!(seen.iter().all(|seen| *seen > 0), "something never happened: {seen:?}");
}

/// The whole way: what is picked goes into a wish, and `policy` and the harness hold it.
#[test]
fn what_is_picked_is_what_the_program_is_started_with() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let (role, fields, has) = (line("reviewer"), ProfileFields { mode: name_of("read-only"), ..ProfileFields::default() }, Has { words: WORDS, tools: None, models: Models::Any });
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
    let reads = ProfileFields { mode: name_of("read-only"), ..ProfileFields::default() };
    let research = ProfileFields { tools: these(&["read", "search", "execute", "web", "agent_send", "wait"]), ..reads.clone() };
    let none = plainly("researcher", true, &research, &without(&WEB)).unwrap();
    assert_eq!((only(&none), none.warnings.len()), (READS.into_iter().chain(ASKS).collect(), 4));
    let two = plainly("researcher", true, &research, &without(&WEB[1..3])).unwrap();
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
    missing("reviewer", true, &reads, &ALL, &["edit"], &["edit"]);
    let needs = lines(&["read", "web", "painter"]);
    assert!(picks("worker", true, &ProfileFields::default(), &Wants { tools: &needs, ..Wants::default() }, "", Some(&ALL), Models::Any).is_ok());
    // Nobody can tell which there are: that isn't none.
    assert!(picks("worker", true, &named(&["read", "painter"]), &Wants { tools: &needs[..1], ..Wants::default() }, "", None, Models::Any).is_ok());
}

// ---- the model

/// v1's cases (`integrations/pi/test/agents.test.ts:436–453`, `:483–500`), in its order. Where it is something else here, the line says so.
#[test]
fn v1s_cases_choose_the_same_model() {
    const ALL: [&str; 5] = ["antigravity/default", "antigravity/gemini-4-neon", "anthropic/claude-opus-5-5", "claude-bridge/claude-opus-5-5", "openai-codex/gpt-5.4"];
    const GEMINI: &str = "antigravity/gemini-4-neon";
    const PAID: &str = "openai/gpt-4o-mini";
    const TWO: [&str; 2] = ["claude-bridge/claude-opus-5-5", PAID];
    type Row = (&'static str, &'static str, Option<bool>, &'static [&'static str], &'static str, &'static [&'static str], Option<&'static str>, &'static str);
    let cases: [Row; 12] = [
        ("reviewer", "", Some(true), &[], GEMINI, &ALL, Some(ALL[3]), ""),
        ("reviewer", GEMINI, Some(false), &[], GEMINI, &ALL, Some(GEMINI), ""),
        ("reviewer", GEMINI, Some(true), &[ALL[4]], "google/gemini-3-pro", &ALL, Some(ALL[4]), ""),
        ("worker", "missing/model-x", None, &[ALL[4], ALL[3]], GEMINI, &ALL, Some(ALL[4]), ""),
        ("worker", "inherit", None, &[], GEMINI, &ALL, None, ""),
        // (It is said besides, in the next and in the last three)
        ("reviewer", "", Some(true), &[], TWO[0], &TWO, None, "there is no other one"),
        ("reviewer", "", Some(true), &[PAID], TWO[0], &TWO, Some(PAID), ""),
        // The rest of v1's rule, that its own test leaves out.
        ("reviewer", "", Some(true), &[], ALL[3], &["antigravity/default"], Some("antigravity/default"), ""),
        ("worker", "OPUS", None, &[], GEMINI, &ALL, Some(ALL[3]), ""),
        ("reviewer", GEMINI, Some(true), &[], GEMINI, &[GEMINI, "google/gemini-3-pro"], Some(GEMINI), "there is no other one"),
        ("worker", "missing/model-x", None, &[], GEMINI, &ALL, None, "There is no model missing/model-x"),
        // (v1 took the paid one here, though the user never wrote its provider)
        ("worker", "gpt-4o-mini", None, &[], TWO[0], &TWO, None, "paid for by use"),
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
fn a_provider_paid_for_by_use_is_only_taken_where_somebody_wrote_it() {
    only_taken_where_somebody_wrote_it(7);
}
#[test]
#[ignore = "the same for long: with each list of models, and not only every seventh"]
fn a_provider_paid_for_by_use_is_only_taken_where_somebody_wrote_it_whatever_there_is() {
    only_taken_where_somebody_wrote_it(1);
}
fn only_taken_where_somebody_wrote_it(every: usize) {
    const MODELS: [&str; 5] = ["anthropic/opus", "claude-bridge/opus", "antigravity/default", "antigravity/gemini", "acme/gpt"];
    const BY_USE: [&str; 3] = ["anthropic/", "acme/", "gone/"];
    const NAMES: [&str; 6] = ["", "opus", "anthropic/opus", "antigravity/gemini", "acme/gpt", "gone/away"];
    const SECOND: [&str; 4] = ["", "anthropic/opus", "antigravity/gemini", "acme/gpt"];
    let maker = |model: &str| ["opus", "sonnet", "acme"].iter().find(|it| model.contains(**it)).map_or("google", |it| if *it == "acme" { "acme" } else { "anthropic" });
    let name = |it: &str| (!it.is_empty()).then(|| line(it));
    let mut seen = [0; 5];
    for (list, starter, own) in
        (0..34_usize).filter(|list| list % every == 0 || *list > 31).flat_map(|list| ["", "claude-bridge/opus", "anthropic/sonnet"].into_iter().flat_map(move |by| NAMES.map(|own| (list, by, own))))
    {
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
                    assert!(!asks.is_empty() && [ErrorCode::NotFound, ErrorCode::NotNow, ErrorCode::BadArguments].contains(&why.code()), "{case}: {why:?}");
                    // What couldn't be looked at isn't said to be missing.
                    assert!(why.code() != ErrorCode::NotFound || matches!(models, Models::These(_)), "{case}: {why:?}");
                    assert!(why.code() != ErrorCode::BadArguments || !asks.contains('/'), "{case}: it was written with its provider");
                    seen[0] += usize::from(why.code() == ErrorCode::BadArguments);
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
            let is_written = [own, second, asks].contains(&model);
            assert!(!BY_USE.iter().any(|by_use| model.starts_with(by_use)) || is_starters || is_written, "{case}: {model} costs money, and nobody wrote it down");
            let is_agents = asks.contains('/') && !by_user && ![own, second].contains(&asks) && BY_USE.iter().any(|by_use| asks.starts_with(by_use));
            assert_eq!(says(&picked, "is paid for by use, as far as"), is_agents, "{case}");
            seen[2] += usize::from(is_agents);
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

// ---- what can't be held, and words that nobody knows

/// What its profile takes away by now an agent hasn't got when it goes on. **Where that can't be held it doesn't start,** and what it is is
/// said: one whose rights nobody asked for has them from whoever started it.
#[test]
fn what_its_profile_takes_away_is_gone_or_refuses_the_start_and_says_what_it_is() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let by = |asked: &Bounds| StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: false, for_job: false, asked: Some(Box::new(asked.clone())) };
    let its = runs(&mut desk, &Wish { by: by(&Bounds::none()), ..wish(2, Talk::New) });
    ends(&mut desk, its);
    let users = runs(&mut desk, &wish(3, Talk::New));
    ends(&mut desk, users);
    let goes_on = |n: u64, fields: &ProfileFields, rights: Option<&Bounds>| {
        let (role, has) = (line("worker"), Has { words: WORDS, tools: None, models: Models::Any });
        let origin = |bounds: &Bounds| policy::Origin::new(by(bounds), Some(ProjectId::here(1)), Confinement::None, true);
        pick(&Profile { role: &role, builtin: true, fields }, &Wants { rights, ..Wants::default() }, None, &has, |bounds| policy::would(desk.model(), &agent(n), &origin(bounds)))
    };
    let reads = ProfileFields { mode: name_of("read-only"), ..ProfileFields::default() };
    let no_shell = ProfileFields { without_tools: some(&["execute"]), ..ProfileFields::default() };
    let nearer = Bounds { reach: Reach::OwnSession, ..Bounds::none() };
    assert!(goes_on(3, &ProfileFields::default(), None).is_ok());
    for (fields, rights, word) in [(&ProfileFields::default(), None, "nothing"), (&reads, None, "write"), (&no_shell, None, "shell"), (&ProfileFields::default(), Some(&nearer), "rights")] {
        assert!(goes_on(2, fields, rights).is_ok(), "{word}");
        if word != "nothing" {
            let why = goes_on(3, fields, rights).expect_err(word);
            assert_eq!(why.code(), ErrorCode::CantNarrow);
            assert!(why.message().contains(word), "{word}: {}", why.message());
        }
    }
}

#[test]
fn both_background_tools_come_or_none() {
    let pair = ["bg_shell", "bg_control"];
    for (one, other) in [(pair[0], pair[1]), (pair[1], pair[0])] {
        let (needs, without) = (lines(&[one]), ALL.into_iter().filter(|name| *name != other).collect::<Vec<_>>());
        let tries = |tools: Option<OrAll<TheseTools>>, excluded: &[&str], there: &[&str]| {
            let fields = ProfileFields { tools, without_tools: some(excluded), ..ProfileFields::default() };
            picks("mine", false, &fields, &Wants { tools: &needs, ..Wants::default() }, "", Some(there), Models::Any)
        };
        let both = tries(these(&["bash", one]), &[], &ALL).unwrap();
        assert_eq!(only(&both), ["bash", one, other].into(), "one that is named brings the other");
        for (tools, excluded, there) in [(these(&["bash", one]), &[other][..], &ALL[..]), (None, &[other], &ALL), (these(&["bash", one]), &[], &without), (None, &[], &without)] {
            let why = tries(tools, excluded, there).expect_err("one of them alone is never registered");
            assert_eq!(why.code(), ErrorCode::MissingTools);
            assert!(why.message().contains(one), "{}", why.message());
        }
        let fields = ProfileFields { without_tools: some(&[one]), ..ProfileFields::default() };
        let neither = plainly("worker", true, &fields, &ALL).unwrap();
        assert!(!pair.iter().any(|name| is_given(&neither.tools, name)));
    }
}

/// A ban is never dropped in silence, and what nobody could look up is said.
#[test]
fn a_word_that_nobody_knows_is_told_wherever_it_stands() {
    let bans = |word: &str| ProfileFields { without_tools: some(&[word]), ..ProfileFields::default() };
    let needs = lines(&["brush"]);
    for word in ["paintr", "mcp"] {
        let why = plainly("mine", false, &bans(word), &ALL).expect_err("a ban that nobody holds");
        assert_eq!(why.code(), ErrorCode::BadArguments);
        assert!(why.message().contains(word) && why.message().contains("mine"), "{}", why.message());
        // Nobody can tell yet: the harness gets the word as it is.
        let picked = picks("mine", false, &bans(word), &Wants { tools: &needs, ..Wants::default() }, "", None, Models::Any).unwrap();
        assert!(picked.tools.without.contains(word));
        assert_eq!(picked.warnings.len(), 1, "{:?}", picked.warnings);
        assert!(says(&picked, "can't tell yet whether") && says(&picked, word) && says(&picked, "brush"));
    }
    assert!(plainly("mine", false, &bans("web"), &["read"]).is_ok(), "a word for every harness is known, also where there is nothing to it");
    let named = ProfileFields { tools: these(&["painter"]), ..ProfileFields::default() };
    let picked = picks("mine", false, &named, &Wants::default(), "", None, Models::Any).unwrap();
    assert_eq!(picked.warnings.iter().map(Line::as_str).collect::<Vec<_>>(), ["Deckhand can't tell yet whether painter is there."]);
    assert_eq!(plainly("mine", false, &named, &ALL).unwrap().warnings, []);

    // There is no other spelling of a mode.
    let mode = ProfileFields { mode: name_of("readonly"), ..ProfileFields::default() };
    let picked = plainly("worker", true, &mode, &ALL).unwrap();
    assert_eq!((picked.bounds.confinement, says(&picked, "can't be read")), (Confinement::ReadOnly, true));
}

/// `mcp` is a tool like any other.
#[test]
fn servers_dont_vouch_for_a_tool_of_that_name() {
    let needs = lines(&["mcp"]);
    let every = ProfileFields { mcp_servers: some(&["*"]), ..ProfileFields::default() };
    let named = ProfileFields { tools: these(&["read", "mcp"]), ..ProfileFields::default() };
    for (fields, tools) in [(&every, &needs[..]), (&named, &[])] {
        let missing = picks("mine", false, fields, &Wants { tools, ..Wants::default() }, "", Some(&ALL), Models::Any).unwrap_err();
        assert_eq!((missing.code(), missing.message().contains("mcp")), (ErrorCode::MissingTools, true));
    }
}

#[test]
fn only_nothing_said_and_zero_are_no_limit() {
    for (ms, is) in [(None, None), (Some(0_u32), None), (Some(1), Some(1)), (Some(i32::MAX as u32), Some(2_147_483_647)), (Some(2_592_000_000), Some(2_592_000_000))] {
        let fields = ProfileFields { timeout_ms: ms.map(Into::into), ..ProfileFields::default() };
        assert_eq!(plainly("worker", true, &fields, &ALL).unwrap().at_most, is.map(Duration::from_millis), "{ms:?}");
    }
}

/// Blanks around a name are no part of it, and a blank one is none.
#[test]
fn a_name_is_what_stands_between_the_blanks() {
    let all = lines(&["antigravity/gemini", " claude-bridge/opus ", "openai-codex/gpt", "acme/tiny"]);
    let reviewer = ProfileFields { other_provider: Some(true), ..ProfileFields::default() };
    let reviews = |starter: &str| picks("reviewer", true, &reviewer, &Wants::default(), starter, None, Models::These(&all)).unwrap();
    let goes_to = |starter: &str| reviews(starter).model.map(|it| it.as_str().trim().to_string());
    assert_eq!((goes_to("   "), reviews("   ").warnings.len()), (None, 0), "nobody knows its starter's");
    assert_eq!(goes_to(" antigravity/gemini "), Some("claude-bridge/opus".into()));
    let not_openais = lines(&["openai-codex/gpt", "claude-bridge/opus"]);
    let codex = picks("reviewer", true, &reviewer, &Wants::default(), "5.3-Codex", None, Models::These(&not_openais)).unwrap();
    assert_eq!(codex.model, name_of("claude-bridge/opus"), "it is of the same maker");
    assert_eq!(picks("reviewer", true, &reviewer, &Wants::default(), "claude-bridge-work/opus", None, Models::These(&not_openais)).unwrap().model, name_of("openai-codex/gpt"));

    let fields = ProfileFields { model: name_of("openai-codex/gpt"), thinking: name_of("low"), ..ProfileFields::default() };
    let asks = |model: &str, thinking: &str| {
        let (model, thinking) = (line(model), line(thinking));
        picks("worker", true, &fields, &Wants { model: Some(&model), thinking: Some(&thinking), ..Wants::default() }, "acme/tiny", None, Models::These(&all)).unwrap()
    };
    assert_eq!((asks(" ", " ").model, asks(" ", " ").thinking), (fields.model.clone(), fields.thinking.clone()));
    assert_eq!(asks(" Inherit", "max").model, None, "its starter's, and not the profile's");
    assert_eq!(asks(" OPUS ", "max").model.map(|it| it.as_str().trim().to_string()), Some("claude-bridge/opus".into()));
}

/// An agent gets the paid one that it names whole, and hears that it is paid for. A short name never leads there.
#[test]
fn whoever_wants_a_paid_model_writes_it_with_its_provider() {
    let all = lines(&["claude-bridge/opus", "acme/tiny"]);
    let (whole, short) = (line("acme/tiny"), line("tiny"));
    let asks = |by_user, model, fields: &ProfileFields, starter: &str, models| picks("worker", true, fields, &Wants { by_user, model: Some(model), ..Wants::default() }, starter, None, models);
    let none = ProfileFields::default();
    for models in [Models::These(&all), Models::Unread] {
        let picked = asks(false, &whole, &none, "claude-bridge/opus", models).unwrap();
        assert_eq!((picked.model.as_ref(), says(&picked, "acme/tiny is paid for by use")), (Some(&whole), true));
    }
    let written = ProfileFields { fallback_models: some(&["acme/tiny"]), ..ProfileFields::default() };
    for (by_user, fields) in [(true, &none), (false, &written)] {
        assert_eq!(asks(by_user, &whole, fields, "claude-bridge/opus", Models::These(&all)).unwrap().warnings, [], "the user wrote it");
    }
    for by_user in [true, false] {
        let why = asks(by_user, &short, &none, "claude-bridge/opus", Models::These(&all)).unwrap_err();
        assert_eq!((why.code(), why.message().contains("rite it with its provider"), why.message().contains("acme/tiny")), (ErrorCode::BadArguments, true, true));
    }
    assert_eq!(asks(false, &short, &none, "acme/large", Models::These(&all)).unwrap().model, Some(whole.clone()), "its user pays that provider already");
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
        timeout_ms: Some(45_000.into()),
        ..ProfileFields::default()
    };
    let has: Vec<_> = ALL.into_iter().filter(|name| !WEB[1..].contains(name)).collect();
    let picked = plainly("researcher", true, &fields, &has).unwrap();
    assert_eq!(only(&picked), ["read", "ls", "grep", "find", "edit", "web_search"].into_iter().collect());
    assert_eq!((picked.tools.servers, picked.tools.without.contains("write")), (Some(OrAll::This(["blender".to_string()].into())), true));
    assert_eq!((picked.model, picked.thinking, picked.at_most), (fields.model.clone(), fields.thinking.clone(), Some(Duration::from_secs(45))));
    // (no shell among its tools)
    assert_eq!((picked.bounds.confinement, picked.bounds.shell), (Confinement::None, false));

    let servers = |of: Option<&[&str]>| plainly("blender-artist", false, &ProfileFields { mcp_servers: of.map(lines), ..ProfileFields::default() }, &ALL).unwrap().tools.servers;
    assert_eq!(servers(None), None, "each adapter knows what that means");
    assert_eq!(servers(Some(&["blender", " github "])), Some(OrAll::This(["blender", "github"].map(String::from).into())));
    assert_eq!(servers(Some(&["*"])), Some(OrAll::All(Everything { all: Yes })));
}
fn name_of(it: &str) -> Option<Line> {
    Some(line(it))
}

#[test]
fn templates_say_what_to_pick_and_what_was_asked_for_comes_first() {
    macro_rules! template {
        ($role:literal) => {
            ($role, include_str!(concat!("../../../../deckhand-protocol/templates/roles/", $role, ".md")))
        };
    }
    let given = |role: &str, builtin, fields: &ProfileFields, asked: &Wants<'_>| picks(role, builtin, fields, asked, "claude-bridge/opus", None, Models::Unread).unwrap();
    for (role, text) in [template!("worker"), template!("reviewer"), template!("researcher"), template!("simplifier"), template!("explorer")] {
        let says_it = |key: &str| text.lines().find_map(|line| line.strip_prefix(&format!("pi {key}: ")));
        let fields = ProfileFields {
            mode: says_it("mode").map(line),
            thinking: says_it("thinking").map(line),
            other_provider: says_it("crossProvider").map(|value| value == "true"),
            ..ProfileFields::default()
        };
        let picked = given(role, true, &fields, &Wants::default());
        assert_eq!(picked.thinking.as_ref().map(Line::as_str), says_it("thinking"), "{role}");
        assert_eq!(picked.bounds.confinement == Confinement::None, says_it("mode") == Some("writer"), "{role}");
        assert_eq!(says(&picked, "couldn't read which models"), says_it("crossProvider") == Some("true"), "{role}");
        assert_eq!((picked.at_most, picked.model), (None, None), "{role}");
        // One of the user's own that has its name isn't one of the five.
        let mine = given(role, false, &ProfileFields::default(), &Wants::default());
        assert_eq!((mine.thinking, mine.bounds, mine.tools.only), (None, Bounds::none(), None), "{role}");
    }
    let fields = ProfileFields { thinking: name_of("low"), model: name_of("antigravity/gemini"), ..ProfileFields::default() };
    let (thinking, model) = (line("max"), line("openai-codex/gpt"));
    let asked = Wants { thinking: Some(&thinking), model: Some(&model), ..Wants::default() };
    let (its, others) = (given("worker", true, &fields, &Wants::default()), given("worker", true, &fields, &asked));
    assert_eq!((its.thinking, its.model), (fields.thinking.clone(), fields.model.clone()));
    assert_eq!((others.thinking, others.model), (Some(thinking.clone()), Some(model.clone())));
}
/// Switching a role's name or origin cannot grant a single tool.
#[test]
fn the_same_fields_give_the_same_rights_whatever_the_role() {
    for mode in [None, name_of("writer"), name_of("read-only"), name_of("bad")] {
        for tools in [None, these(&["read"])] {
            let fields = ProfileFields { mode: mode.clone(), tools, ..ProfileFields::default() };
            let mine = plainly("mine", false, &fields, &ALL).unwrap();
            for role in ["worker", "reviewer", "researcher", "simplifier", "explorer", "newer"] {
                let picked = plainly(role, true, &fields, &ALL).unwrap();
                assert_eq!((&picked.bounds, &picked.tools), (&mine.bounds, &mine.tools));
            }
        }
    }
}
