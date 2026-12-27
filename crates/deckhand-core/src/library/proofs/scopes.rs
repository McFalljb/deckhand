//! Who is offered what: by the pure rule, and by worktrees, repositories and links as they really are on a disk.

use deckhand_protocol::{activity::NonEmpty, command::library::ToolScope, text::FileArg, which::OrAll};

use super::{
    super::{
        head::{Field, Head, Of, SkillSays},
        scope::{For, Scope, fits},
    },
    *,
};

/// v1's cases (`scope_test.odin`), and what its rule says beside them.
#[test]
fn a_model_is_named_by_itself_by_a_pattern_or_by_its_family() {
    for (named, model, is) in [
        ("gpt-5.4", "openai/gpt-5.4", true),
        ("openai/gpt-5.4:high", "gpt-5.4", true),
        ("gpt-5.4", "us.openai.gpt-5.4:xhigh", true),
        ("claude-opus-4-6", "us.anthropic.claude-opus-4-6", true),
        // The dot of a version stays.
        ("gpt-5.4", "gpt-5.5", false),
        ("gpt-5.4", "gpt-5", false),
        ("gpt-5", "gpt-5.4", true),
        // A family ends where a word does.
        ("gpt-5", "gpt-55", false),
        ("opus", "claude-opus-4-6", true),
        ("opus", "octopus-1", false),
        ("qwen", "qwen3.5-35b", true),
        ("qwen", "qwench-1", false),
        ("sonnet", "bridge/claude-sonnet-4:medium", true),
        ("4-6", "claude-opus-4-65", false),
        // One with a tag that isn't how hard it thinks.
        ("llama3:8b", "ollama/llama3:8b", true),
        ("llama3:8b", "ollama/llama3:70b", false),
        ("claude-*", "anthropic/claude-haiku-4-5", true),
        ("*-haiku-*", "claude-haiku-4-5", true),
        ("claude-*-5", "claude-haiku-4-5", true),
        ("claude-*-5", "claude-haiku-4-6", false),
        ("*", "anything", true),
        ("a*a", "a", false),
        ("CLAUDE", "Claude-Opus", true),
        // What else `scope_test.odin` asks.
        ("claude-haiku", "anthropic/claude-haiku-4-5:medium", true),
        ("claude-haiku*", "claude-bridge-work/claude-haiku-4-5:high", true),
        ("HAIKU", "anthropic/claude-haiku-4-5:medium", true),
        ("claude-sonnet-4-6-v1", "eu.anthropic.claude-sonnet-4-6-v1:0", true),
        ("qwen3.5-35b-a3b", "openrouter/qwen/qwen3.5-35b-a3b:low", true),
        ("qwen3.5", "openrouter/qwen/qwen3.5-35b-a3b", true),
        ("*35b*", "qwen3.5-35b-a3b", true),
        ("gpt", "us.openai.gpt-5.4", true),
        ("gpt-5", "us.openai.gpt-5.4", true),
        ("haiku", "anthropic/claude-sonnet-4-5:high", false),
        ("son", "claude-sonnet-4-5", false),
        ("gpt-5", "gpt-50", false),
        ("o3", "foo3-mini", false),
        ("anthropic/", "claude-haiku-4-5", false),
        ("haiku", "  <SYNTHETIC> ", false),
        ("", "a", false),
        ("a", "", false),
        ("*", "<synthetic>", false),
    ] {
        assert_eq!(fits(named, model), is, "{named} for {model}");
    }
}

/// The rule against one that is written down otherwise, over all that can be named and everybody who can ask.
#[test]
fn whoever_asks_is_offered_what_names_them_in_each_that_names_something() {
    let folders = [None, Some("/w/mono"), Some("/w/mono/site"), Some("/w/mono/sit"), Some("/gone")];
    let harnesses = [None, Some("pi"), Some("agy"), Some("claude")];
    let models = [None, Some("gemini"), Some("opus")];
    let disk = Disk::default();
    ["/w/mono/site", "/w/other"].iter().for_each(|it| disk.folder(it));
    let mut desk = Desk::new();
    let site = projects(&mut desk, ["/w/mono/site", "/w/other"]);
    let mains = workspace::mains_for_a_worker(desk.model());
    let mut counts = [0; 2];
    for (folder, own_harness, model) in folders.into_iter().flat_map(|f| harnesses.into_iter().flat_map(move |h| models.map(move |m| (f, h, m)))) {
        let line = |field: &str, value: Option<&str>| value.map_or(String::new(), |value| format!("{field}: {value}\n"));
        let head = format!("---\nname: a\n{}{}{}---\n", line("scope_projects", folder), line("scope_harnesses", own_harness), line("scope_models", model));
        let mut scope = SkillSays::read(&head, &home()).scope.unwrap();
        scope.look(&mut disk.files(), &mains);
        let on = [None, Some("antigravity/gemini-3-pro"), Some("antigravity-work/gemini-3"), Some("acme/claude-opus-4-6")];
        let asks = ["pi", "claude", "antigravity"].into_iter().flat_map(|who| on.into_iter().flat_map(move |on| [None, Some(0), Some(1)].map(|at| (who, on, at))));
        for (who, runs_on, at) in asks {
            let at = at.map(|at: usize| site[at]);
            let runs_on_line = runs_on.map(super::line);
            let asks = For::new(desk.model(), Some(&harness(who)), at, None, runs_on_line.as_ref());
            let in_folder = match folder {
                None => true,
                Some("/w/mono" | "/w/mono/site") => at == Some(site[0]),
                _ => false,
            };
            let is_agy = who == "antigravity" || who == "pi" && runs_on.is_some_and(|it| it.starts_with("antigravity"));
            let by_harness = own_harness.is_none_or(|it| if it == "agy" { is_agy } else { it == who });
            let by_model = model.is_none_or(|it| runs_on.is_some_and(|on| on.contains(it)));
            let want = in_folder && by_harness && by_model;
            assert_eq!(scope.holds(&asks), want, "{head} for {who} on {runs_on:?} in {at:?}");
            counts[usize::from(want)] += 1;
        }
    }
    assert!(counts.iter().all(|count| *count > 50), "{counts:?}");
}

/// A worktree is its repository's own, with the folder inside it kept. Whatever only says that it is one, isn't.
#[test]
fn a_worktree_has_what_its_own_folder_has_and_no_forged_one_does() {
    let (mut desk, [site, site_fix, other]) = a_desk();
    let disk = files(&desk);
    // A repository of its own inside the site, and a folder whose git only claims to be the site's.
    repository(&disk, "/w/mono/site/vendor", &[]);
    disk.put("/w/forged/site/.keep", "");
    disk.put("/w/forged/.git", "gitdir: /w/forged/own\n");
    disk.put("/w/forged/own/commondir", "/w/mono/.git\n");
    disk.put("/w/forged/own/gitdir", "/w/forged/.git\n");
    disk.put("/w/forged/own/HEAD", "ref: refs/heads/main\n");
    // Another repository whose folders have the same names, and one that is a whole home: what is in it is no part of anything else.
    repository(&disk, "/x/mono", &[]);
    repository(&disk, "/w/dots", &[]);
    disk.folder("/x/mono/site");
    disk.folder("/w/dots/notes");
    disk.folder("/w/mono/shop");
    let [vendor, forged] = projects(&mut desk, ["/w/mono/site/vendor", "/w/forged/site"]);
    let [whole, shop, twin, notes, sub] = projects(&mut desk, ["/w/mono", "/w/mono/shop", "/x/mono/site", "/w/dots/notes", "/w/mono-fix/site/src"]);
    for (name, folder) in [("site", SITE), ("by-the-worktree", SITE_FIX), ("whole", "/w/mono"), ("shop", "/w/mono/shop"), ("other", OTHER), ("gone", "/w/not/there"), ("vendor", "/w/mono/site/vendor")]
    {
        disk.put(skill_file(name), a_skill(name, &format!("scope_projects: {folder}\n")));
    }
    disk.put(skill_file("all"), a_skill("all", ""));
    disk.link("/links/site", SITE);
    disk.put(skill_file("linked"), a_skill("linked", "scope_projects: /links/site\n"));

    let mut has = |n: u64, project| {
        let mut agent = an_agent(&mut desk, n, project, &PI);
        names(&skills_of(&mut desk, &mut agent)).join(" ")
    };
    assert_eq!(has(1, Some(site)), "all by-the-worktree linked site whole");
    assert_eq!(has(2, Some(site_fix)), "all by-the-worktree linked site whole");
    assert_eq!(has(3, Some(other)), "all other");
    assert_eq!(has(4, None), "all", "without a project there is only what is for all");
    // (it is in the site's folder: whoever names that has named all in it)
    assert_eq!(has(5, Some(vendor)), "all by-the-worktree linked site vendor whole");
    assert_eq!(has(6, Some(forged)), "all");
    assert_eq!(has(7, Some(whole)), "all whole", "what is for a part of it isn't for the whole");
    assert_eq!(has(8, Some(shop)), "all shop whole");
    assert_eq!(has(9, Some(twin)), "all");
    assert_eq!(has(10, Some(notes)), "all");
    assert_eq!(has(11, Some(sub)), "all by-the-worktree linked site whole");
}

/// A command names projects, and a file folders. **Neither way loses a folder that is no project, or one that nobody finds.**
#[test]
fn a_scope_that_a_command_says_is_the_one_that_its_file_has() {
    let (mut desk, [site, _, other]) = a_desk();
    let folder = |path: &str| FileArg::new(path).unwrap();
    let head = "---\nname: a\n# whose\nscope_projects: \"/w/mono/site\", /w/not/there # both\nscope_models: opus\nmine: kept\n---\nText";
    // (a quote that ends before the line does isn't one that Deckhand writes)
    let head = head.replace("\"/w/mono/site\"", "/w/mono/site");
    let mut was = SkillSays::read(&head, &home()).scope.unwrap();
    was.look(&mut files(&desk).files(), &workspace::mains_for_a_worker(desk.model()));
    let window = desk.window();
    desk.does_as(&window, |cx| {
        let (told, others) = was.told(&cx.see(), None);
        let want = ToolScope { projects: NonEmpty::new(vec![site]), folders: NonEmpty::new(vec![folder("/w/not/there")]), harnesses: None, models: NonEmpty::new(vec![line("opus")]) };
        assert_eq!((&told, others), (&OrAll::This(want.clone()), 0));
        let writes = |scope: &Scope| scope.in_a_skill().iter().fold(head.clone(), |raw, (field, value)| Head::read(&raw, Of::Skill).unwrap().with(*field, value.as_ref()));

        // What comes back is what went out, and nothing in the file changes.
        let same = Scope::from_command(cx, &told, Some(&was)).unwrap();
        assert_eq!((&same, writes(&same)), (&was, head.clone()));
        let wider = Scope::from_command(cx, &OrAll::This(ToolScope { projects: NonEmpty::new(vec![site, other]), models: None, ..want.clone() }), Some(&was)).unwrap();
        assert_eq!(writes(&wider), head.replace("site, /w/not/there", "site, /w/other, /w/not/there").replace("scope_models: opus\n", ""));
        assert_eq!(writes(&Scope::from_command(cx, &super::super::scope::everything(), Some(&was)).unwrap()), "---\nname: a\n# whose\nmine: kept\n---\nText");

        let refused = |scope| Scope::from_command(cx, &OrAll::This(scope), Some(&was)).unwrap_err().code();
        let nothing = ToolScope { projects: None, folders: None, harnesses: None, models: None };
        assert_eq!(refused(ToolScope { projects: NonEmpty::new(vec![ProjectId::here(99)]), ..nothing.clone() }), ErrorCode::NotFound);
        assert_eq!(refused(ToolScope { folders: NonEmpty::new(vec![folder("/")]), ..nothing.clone() }), ErrorCode::BadArguments);
        assert_eq!(refused(ToolScope { folders: NonEmpty::new(vec![folder("/w/a, b")]), ..nothing.clone() }), ErrorCode::BadArguments);
        assert_eq!(refused(ToolScope { models: NonEmpty::new(vec![line("a,b")]), ..nothing.clone() }), ErrorCode::BadArguments);

        let agy = Scope::from_command(cx, &OrAll::This(ToolScope { harnesses: NonEmpty::new(vec![harness("agy"), harness("pi")]), ..nothing }), None).unwrap();
        assert_eq!(agy.harnesses, [harness("antigravity"), harness("pi")]);
    });
}
/// Whatever a folder is called, everybody can be told of it, and what they send back means the same one. **Whoever is elsewhere learns its name
/// and not where it is.**
#[test]
fn a_folder_that_is_no_project_comes_back_from_everywhere() {
    let (mut desk, _) = a_desk();
    let long = format!("/tmp/{}", "x".repeat(4_050));
    for folders in ["/tmp/@design", "/tmp/one/notes, /tmp/two/notes, /tmp/@", "/tmp/@0123456789abcdef0123456789abcdef", &long, "/"] {
        disk_has(&desk, folders);
        let mut was = SkillSays::read(&format!("---\nname: a\nscope_projects: {folders}\n---\n"), &home()).scope.unwrap();
        was.look(&mut files(&desk).files(), &workspace::mains_for_a_worker(desk.model()));
        let (window, browser) = (desk.window(), desk.browser());
        for (who, is_here) in [(&window, true), (&browser, false)] {
            desk.does_as(who, |cx| {
                let (told, others) = was.told(&cx.see(), None);
                let text = serde_json::to_string(&told).unwrap();
                assert_eq!((text.contains("/tmp"), others), (is_here && folders != "/", 0), "{text}");
                let told: OrAll<ToolScope> = serde_json::from_str(&text).unwrap();
                if folders != "/" {
                    assert_eq!(Scope::from_command(cx, &told, Some(&was)).unwrap(), was, "{text}");
                }
                // (it means nothing but what the file has)
                assert!(is_here || Scope::from_command(cx, &told, None).is_err());
            });
        }
        // And the view that both have. (Nobody works in the last two.)
        if [&*long, "/"].contains(&folders) {
            continue;
        }
        files(&desk).put(skill_file("a"), a_skill("a", &format!("scope_projects: {folders}\n")));
        for mut who in [window, browser] {
            skills_of(&mut desk, &mut who);
            desk.watch(&mut who, &[ViewName::Library]);
            assert_eq!(view(&mut desk, &mut who).skills.len(), 1);
            // In the text of the file it has the same names as in what is said of it.
            let told = asks(&mut desk, &mut who, SkillList { status: None, project: None, native: None, edit: Some("a".parse().unwrap()) }).unwrap();
            let Some(OrAll::This(ToolScope { projects: None, folders: Some(folders), .. })) = &told.skills[0].scope else { panic!("{told:?}") };
            let head = Head::read(told.skills[0].text.as_ref().unwrap().as_str(), Of::Skill).unwrap().one_line(Field::SCOPE_FOLDERS).unwrap().unwrap();
            assert_eq!(super::super::scope::names(&head), folders.as_slice().iter().map(ToString::to_string).collect::<Vec<_>>());
        }
    }
}
fn disk_has(desk: &Desk, folders: &str) {
    folders.split(", ").filter(|it| *it != "/").for_each(|it| files(desk).folder(it));
}
