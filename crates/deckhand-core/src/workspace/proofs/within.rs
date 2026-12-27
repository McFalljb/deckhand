//! Who gets where: v1's table, written down a second time, and every way to write a path held against the disk.

use deckhand_protocol::{
    caller::AgentRole,
    id::{AgentId, MachineId},
};

use super::*;
use crate::{
    engine::{
        io::files::{Files as _, Last},
        testing::is_on,
    },
    workspace::{For, Workspace, bounds, reach},
};

/// Each kind of place, by a letter, and the folder that there is of it: of a **p**roject, the checkout that the window's tree
/// **s**hows, another one that is on the **l**ist, the **m**ain folder, **a**tlas's, one that was **o**pened by itself, and what is
/// **e**lsewhere.
const PLACES: [(char, &str); 9] =
    [('p', "/w/site"), ('p', "/w/site/inner"), ('p', "/w/other"), ('s', "/w/shown"), ('l', "/w/fix"), ('m', "/w/main"), ('a', "/w/atlas"), ('o', "/w/alone"), ('e', "/w/else")];

/// Who may do what where: v1, read again for this test, and not the table in the code.
#[rustfmt::skip]
fn may(who: &Caller, what: For) -> &'static str {
    let row: [&str; 7] = match who {
        //                             list      read       write      journal    change   reveal    take in
        Caller::UserHere {} =>        ["pslmao", "pslmaoe", "pslmaoe", "pslmaoe", "psmao", "pslmao", "pslmaoe"],
        Caller::UserInBrowser { .. } => ["pslma", "pslma",  "pslm",    "pslm",    "pm",    "pslm",   "pm"],
        Caller::Agent { role: AgentRole::TabAgent, .. } => ["ps"; 7],
        Caller::UserElsewhere { .. } | Caller::Script {} | Caller::Plugin { .. } | Caller::Agent { .. } => ["psl", "ps", "ps", "ps", "ps", "psl", "ps"],
        Caller::Core {} =>            ["pslmaoe"; 7],
        Caller::Sandboxed { .. } | Caller::App { .. } | Caller::TabHost { .. } => [""; 7],
    };
    row[For::ALL.iter().position(|it| *it == what).unwrap()]
}
const BROWSER: &str = "dev_a1";
fn everybody() -> Vec<Caller> {
    vec![
        Caller::UserHere {},
        Caller::UserInBrowser { device: BROWSER.parse().unwrap() },
        Caller::UserElsewhere { machine: MachineId([7; 8]) },
        Caller::Script {},
        Caller::Plugin { plugin: "plg_x".parse().unwrap() },
        Caller::Agent { agent: AgentId::here(1), role: AgentRole::TabAgent },
        Caller::Core {},
        Caller::App { tab: "tab_1".parse().unwrap() },
        Caller::TabHost { tab: "tab_1".parse().unwrap() },
        Caller::Agent { agent: AgentId::here(2), role: AgentRole::Atlas },
        Caller::Agent { agent: AgentId::here(3), role: AgentRole::Job },
    ]
}

/// A desk with one of each, and an agent in the first project.
fn a_world() -> Desk {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/shown", "/w/fix"]);
    for (_, folder) in PLACES {
        disk.put(format!("{folder}/a.txt"), "a");
    }
    let [site, ..] = projects(&mut desk, ["/w/site", "/w/site/inner", "/w/other"]);
    works(&mut desk, 1, "/w/alone", None);
    desk.does(|cx| {
        super::super::holds(cx, [(Held::Main, place("/w/main")), (Held::Atlas, place("/w/atlas"))]);
        is_on(cx, AgentId::here(1), site, Level::Free, []);
    });
    let mut window = desk.window();
    shows(&mut desk, &mut window, "/w/site", Some("/w/shown")).unwrap();
    desk
}
/// What a worker says that looks there now, in the place of this caller.
fn looked(desk: &Desk, who: &Caller, at: &Place, what: For) -> Result<Place, ErrorCode> {
    let bounds = bounds(desk.model(), who, at, what).map_err(|why| why.code())?;
    bounds.look(&mut files(desk).files()).map(|found| found.real).map_err(|why| why.code())
}

#[test]
fn each_caller_gets_where_v1_let_them_and_no_further() {
    let desk = a_world();
    for who in everybody() {
        for what in For::ALL {
            for (letter, folder) in PLACES {
                let file = place(&format!("{folder}/a.txt"));
                let expected = may(&who, what).contains(letter);
                assert_eq!(reach(desk.model(), &who, &file, what).is_ok(), expected, "{who:?} {what:?} {file:?}");
                assert_eq!(looked(&desk, &who, &file, what).is_ok(), expected, "{who:?} {what:?} {file:?}, at the disk");
            }
        }
    }
    // How far that is, for the policy, and what belongs to nobody but the user here.
    let agent = everybody().remove(5);
    let at = |file: &str| reach(desk.model(), &agent, &place(file), For::Read).unwrap().at;
    assert_eq!(["/w/site/a.txt", "/w/shown/a.txt", "/w/other/a.txt"].map(at), [Reach::SameProject, Reach::SameProject, Reach::AllLocal]);
}

/// Which place a path means, and whether that is within reach: with nothing but text, beside what the code does with its tables.
fn is_within(who: &Caller, what: For, path: &str) -> bool {
    let may = may(who, what);
    let here = matches!(who, Caller::UserHere {} | Caller::Core {});
    let roots: Vec<_> = PLACES.iter().filter(|(letter, _)| *letter != 'e' && may.contains(*letter) && !(what == For::TakeIn && *letter == 'l')).map(|(_, folder)| *folder).collect();
    let inside = |root: &str| path.starts_with(&format!("{root}/"));
    let names_git = |text: &str| text.split('/').any(|name| name.to_lowercase() == ".git");
    let is_text = matches!(what, For::Read | For::Write | For::Journal);
    let everywhere = may.contains('e');
    if matches!(what, For::Change | For::TakeIn) && roots.contains(&path) && !(here && roots.iter().any(|root| inside(root))) {
        return false;
    }
    if what == For::TakeIn && names_git(path) || roots.iter().any(|root| inside(root) && names_git(&path[root.len()..])) && !(everywhere && is_text) {
        return false;
    }
    everywhere || roots.iter().any(|root| *root == path || inside(root))
}

/// Every path of up to three names after `/w`, of these. Each has to be within reach twice: as it is written, and where it leads.
#[test]
fn however_a_path_is_written_it_leads_to_what_is_within_reach() {
    const NAMES: [&str; 16] = ["site", "SITE", "inner", "INNER", "other", "fix", "else", ".git", ".GIT", "a.txt", "out", "over", "up", "in", ".", ".."];
    for ignores_case in [false, true] {
        let desk = a_world();
        let disk = files(&desk);
        disk.link("/w/site/out", "/w/else");
        disk.link("/w/site/over", "/w/other");
        disk.link("/w/site/up", "..");
        disk.link("/w/site/in", "inner");
        disk.link("/w/else/in", "/w/site/inner");
        disk.link("/w/other/out", "/w/site/.git");
        if ignores_case {
            disk.ignores_case(false);
        }
        let callers: Vec<_> = everybody().into_iter().take(6).filter(|who| !matches!(who, Caller::Plugin { .. } | Caller::UserElsewhere { .. })).collect();
        let mut paths = std::collections::BTreeSet::new();
        for first in NAMES {
            for second in NAMES.into_iter().chain([""]) {
                for third in NAMES.into_iter().chain([""]) {
                    paths.insert(place(&format!("/w/{first}/{second}/{third}")));
                }
            }
        }
        let (mut yes, mut no, mut led_away) = (0, 0, 0);
        for at in &paths {
            let written = at.path().to_str().unwrap();
            for what in For::ALL {
                let itself = matches!(what, For::Change | For::TakeIn);
                // (one that isn't there is in the folder that is)
                let real = |path: &std::path::Path| if itself { disk.itself(path) } else { disk.real(path) };
                let leads = real(at.path()).or_else(|| Some(disk.real(at.path().parent()?)?.join(at.name())));
                for who in &callers {
                    let says = looked(&desk, who, at, what);
                    // (nothing is in a folder that isn't there, or in a file)
                    let Some(leads) = leads.as_deref().and_then(|path| path.to_str()) else {
                        assert!(says.as_ref().is_ok_and(|real| is_within(who, what, real.path().to_str().unwrap())) || says.is_err(), "{who:?} {what:?} {written}: {says:?}");
                        continue;
                    };
                    let mut expected = is_within(who, what, written) && is_within(who, what, leads);
                    let own = |path: &str| ["/w/site", "/w/shown"].iter().any(|root| path == *root || path.starts_with(&format!("{root}/")));
                    let is_far = matches!(who, Caller::Agent { .. }) && own(written) && !own(leads);
                    let is_out = what == For::TakeIn
                        && is_within(who, For::Change, written)
                        && !["/w/site", "/w/shown", "/w/other", "/w/main", "/w/atlas", "/w/alone"].iter().any(|root| place(root).way_to(&place(leads)).is_some());
                    expected &= !is_far && !is_out;
                    if expected {
                        // (the last name as it was typed: a change of its case is the user's to make)
                        let real = says.unwrap_or_else(|why| panic!("{who:?} {what:?} {written}: {why:?}"));
                        let real = real.path().to_str().unwrap();
                        assert!(real == leads || itself && real.to_lowercase() == leads.to_lowercase(), "{who:?} {what:?} {written}: {real}");
                        yes += 1;
                    } else {
                        assert!(says.is_err() || disk.about(leads).is_none(), "{who:?} {what:?} {written} leads to {leads}: {says:?}");
                        no += 1;
                    }
                    led_away += usize::from(written != leads);
                }
            }
        }
        println!("{} paths: {yes} times within reach, {no} times not, {led_away} times somewhere else than written", paths.len());
        assert!(yes > 1_000 && no > 1_000 && led_away > 1_000);
    }
}

/// v1's `fs_check_git_any_case`, and a name that only begins like it.
#[test]
fn what_is_in_git_is_told_by_the_whole_name_in_any_case() {
    let desk = a_world();
    let here = Caller::UserHere {};
    let code = |path: &str, what| reach(desk.model(), &here, &place(path), what).err().map(|why| why.code());
    for path in ["/w/site/.GIT", "/w/site/.Git/config", "/w/site/sub/.gIt/HEAD", "/w/site/.GIT/new"] {
        assert_eq!([For::List, For::Change].map(|what| code(path, what)), [Some(ErrorCode::OutsideProject); 2], "{path}");
    }
    for path in ["/w/site/.github/x", "/w/site/a.git", "/w/site/.gitignore"] {
        assert_eq!([For::List, For::Change].map(|what| code(path, what)), [None; 2], "{path}");
    }
}

/// The path was good, and leads somewhere else by the time that somebody opens it.
#[test]
fn a_link_that_turns_is_judged_by_what_was_opened() {
    let desk = a_world();
    let disk = files(&desk);
    disk.link("/w/site/turns", "inner");
    let at = place("/w/site/turns/a.txt");
    let browser = everybody().remove(1);
    let bounds = bounds(desk.model(), &browser, &at, For::Read).unwrap();
    let mut worker = disk.files();
    assert_eq!(bounds.look(&mut worker).unwrap().real, place("/w/site/inner/a.txt"));
    disk.delete("/w/site/turns");
    disk.link("/w/site/turns", "/w/else");
    let opened = worker.at(&at, Last::Followed).unwrap();
    assert_eq!(bounds.judge(&mut worker, &opened).unwrap_err().code(), ErrorCode::OutsideProject);
}
/// The same through `doc.open`, whose worker reads a file: v1's `refuse_doc`. One that is open already gives nothing away either.
#[test]
fn a_document_is_opened_only_where_its_name_leads() {
    use deckhand_protocol::command::files::{DocAtPath, DocChange, DocEdit, DocOpen, DocTarget};
    let mut desk = a_world();
    let disk = files(&desk);
    disk.link("/w/site/out.txt", "/w/else/a.txt");
    disk.put("/w/site/.env", "KEY=1");
    desk.does(|cx| cx.show_folder(&place("/w/site")));
    let handle = desk.model().engine.handle(&place("/w/site")).unwrap();
    let opens = |path: &str| DocOpen { target: DocTarget::Path(DocAtPath { path: arg(path) }), attach: Some(true), interactive: None };
    let reads = |desk: &mut Desk, who: &mut Someone, path: &str| {
        desk.hears(who);
        desk.asks(who, opens(path));
        if desk.is_at_work("Reads") {
            desk.works("Reads");
        }
        let last = desk.hears_until(who, |message| matches!(message, CoreMessage::Finished(_) | CoreMessage::Result(ResultMessage { result: Said::Final(_), .. }))).pop().unwrap();
        let (CoreMessage::Finished(Finished { answer, .. }) | CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. })) = last else { panic!("{last:?}") };
        answer.read::<DocOpen>().map(|reply| (reply.doc, String::from_utf8(desk.bytes(who.link, &reply.text)).unwrap())).map_err(|why| why.code())
    };
    let (mut window, mut browser) = (desk.window(), desk.browser());
    for (name, says, why) in [("out.txt", "a", ErrorCode::OutsideProject), (".env", "KEY=1", ErrorCode::CredentialsFile)] {
        let theirs = format!("{handle}/{name}");
        assert_eq!(reads(&mut desk, &mut browser, &theirs), Err(why), "{name}: nobody has it open");
        let (doc, text) = reads(&mut desk, &mut window, &format!("/w/site/{name}")).unwrap();
        assert_eq!(text, says);
        assert_eq!(reads(&mut desk, &mut browser, &theirs), Err(why), "{name}: the user here has it open");
        let change = DocChange { at: 0_u32.into(), delete: 0_u32.into(), insert: "x".into() };
        let edit = DocEdit { doc, base_rev: 0_u32.into(), changes: vec![change], group: None };
        desk.asks(&mut browser, edit.clone());
        assert_eq!(desk.answer(&mut browser), Heard::Refused(why), "{name}: its id is no way in");
        let who = desk.caller(&browser).unwrap();
        assert!(crate::docs::docs(&See { model: desk.model(), who: &who, client: None }).unwrap().0.is_empty(), "{name}: they don't hear of it");
        desk.asks(&mut window, edit);
        assert_eq!(desk.answer(&mut window), Heard::Done);
    }
}

/// What a file is counts beside where it is: v1's `fs_env_files_are_ordinary`, `doc_journal_sensitive` and `fs_credential_places_one_rule`.
#[test]
fn what_holds_a_secret_is_listed_and_no_more() {
    let desk = a_world();
    let disk = files(&desk);
    for name in [".env", ".env.local", "id_rsa", "server.pem", ".netrc"] {
        disk.put(format!("/w/site/{name}"), "secret");
    }
    disk.put("/w/site/.credentials.json", "{}");
    disk.put("/w/site/notes.md", "text");
    let callers = everybody();
    let (here, others) = (&callers[0], &callers[1..6]);
    let code = |who: &Caller, name: &str, what| looked(&desk, who, &place(&format!("/w/site/{name}")), what).err();
    let no = Some(ErrorCode::CredentialsFile);
    for name in [".env", ".env.local", "id_rsa", "server.pem", ".netrc"] {
        assert_eq!([For::List, For::Read, For::Write, For::Journal].map(|what| code(here, name, what)), [None, None, None, no], "{name}");
        for who in others {
            assert_eq!([For::List, For::Read, For::Write, For::Journal].map(|what| code(who, name, what)), [None, no, no, no], "{who:?} {name}");
        }
    }
    for who in &callers[..6] {
        assert_eq!([For::List, For::Read, For::Write, For::Journal].map(|what| code(who, ".credentials.json", what)), [None, no, no, no], "{who:?}: a sign-in is nobody's to read");
        assert_eq!([For::Read, For::Write, For::Journal].map(|what| code(who, "notes.md", what)), [None; 3], "{who:?}");
    }
}
/// v1's `atlas_home_write_allowed`, `review_prompt_write_allowed`, `job_caller_write_allowed`, and what is read-only for everybody.
#[test]
fn some_folders_are_changed_only_by_whom_they_belong_to() {
    let mut desk = a_world();
    desk.does(|cx| super::super::holds(cx, [(Held::UsersAlone, place("/w/site/prompts")), (Held::Jobs, place("/w/site/jobs")), (Held::ReadOnly, place("/w/site/guide.md"))]));
    let job = Caller::Agent { agent: AgentId::here(1), role: AgentRole::Job };
    let refused = |who: &Caller, file: &str, what| reach(desk.model(), who, &place(file), what).is_err();
    for (n, who) in everybody().iter().take(6).chain([&job]).enumerate() {
        for what in [For::Write, For::Change] {
            assert_eq!(refused(who, "/w/site/prompts/a.md", what), n != 0, "{who:?}");
            assert_eq!(refused(who, "/w/site/jobs/a.md", what), *who == job, "{who:?}");
        }
        assert!(!refused(who, "/w/site/prompts/a.md", For::Read) && !refused(who, "/w/site/jobs/a.md", For::Read));
        assert!(reach(desk.model(), who, &place("/w/site/guide.md"), For::Write).unwrap().readonly && !reach(desk.model(), who, &place("/w/site/a.md"), For::Write).unwrap().readonly);
    }
}

// ---- other checkouts

/// The rules at the head of v1's `fs_read.odin`, and its `fs_read_only_from_a_repository_top`.
#[test]
fn another_checkout_is_read_only_from_the_top_of_its_repository() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/mono", &["/w/mono-fix"]);
    disk.put("/w/mono/pkg/a/a.txt", "a");
    disk.put("/w/mono/pkg/b/a.txt", "b");
    // The home folder is a repository, too, and has a checkout that is a project.
    repository(&disk, HOME, &["/w/dots"]);
    disk.put(format!("{HOME}/code/foo/a.txt"), "f");
    repository(&disk, "/w/site", &["/w/fix", "/w/signed"]);
    disk.put("/w/signed/.credentials.json", "{}");
    projects(&mut desk, ["/w/mono/pkg/a", &format!("{HOME}/code/foo"), "/w/dots", "/w/site"]);
    let callers = everybody();
    let lists = |who: &Caller, folder: &str| looked(&desk, who, &place(folder), For::List).is_ok();
    for who in &callers[..5] {
        for folder in ["/w/mono/pkg/a", "/w/dots", "/w/site", "/w/fix", "/w/fix/a.txt"] {
            assert!(lists(who, folder), "{who:?} {folder}");
        }
        for folder in ["/w/mono", "/w/mono/pkg/b", "/w/mono-fix", "/w/mono-fix/pkg/a", HOME, "/home", "/", "/w", "/w/fix/.git", "/w/site/.git", "/w/site/.git/worktrees/fix"] {
            assert!(!lists(who, folder), "{who:?} {folder}");
        }
        assert_eq!(lists(who, "/w/signed"), *who == callers[0], "{who:?}: a sign-in lies there");
        // Files makes, moves and removes nothing there. A document is edited and saved, by whoever could open it there.
        assert!(looked(&desk, who, &place("/w/fix/new.txt"), For::Change).is_err(), "{who:?}");
        for what in [For::Read, For::Write, For::Journal] {
            assert_eq!(looked(&desk, who, &place("/w/fix/a.txt"), what).is_ok(), who.is_user() && !matches!(who, Caller::UserElsewhere { .. }), "{who:?} {what:?}");
        }
    }
    assert!(!lists(&callers[5], "/w/fix"), "an agent gets none");
}
/// v1's `wt_crafted_git_file_is_not_a_checkout`, and more of its kind: whoever can write a `.git` file can name any repository in it.
#[test]
fn a_git_file_that_lies_gives_nothing() {
    type Lie = fn(&Disk);
    let lies: [(&str, Lie); 8] = [
        ("it names another checkout's folder", |disk| disk.put("/w/fake/.git", "gitdir: /w/site/.git/worktrees/fix\n")),
        ("it names the repository itself", |disk| disk.put("/w/fake/.git", "gitdir: /w/site/.git\n")),
        ("it is a link to the repository", |disk| disk.link("/w/fake/.git", "/w/site/.git")),
        ("it is a link to a checkout's own", |disk| disk.link("/w/fake/.git", "/w/fix/.git")),
        ("it is a checkout's own, by another name", |disk| disk.name("/w/fix/.git", "/w/fake/.git")),
        ("it has a record that it made itself", |disk| {
            disk.put("/w/fake/own/commondir", "/w/site/.git\n");
            disk.put("/w/fake/own/gitdir", "/w/fake/.git\n");
            disk.put("/w/fake/.git", "gitdir: /w/fake/own\n");
        }),
        ("it has one that looks like one of git's", |disk| {
            disk.put("/w/fake/worktrees/fake/commondir", "/w/site/.git\n");
            disk.put("/w/fake/worktrees/fake/gitdir", "/w/fake/.git\n");
            disk.put("/w/fake/.git", "gitdir: /w/fake/worktrees/fake\n");
        }),
        ("it is nothing of git's", |disk| disk.put("/w/fake/.git", "\0gitdir:")),
    ];
    for (why, lie) in lies {
        let mut desk = a_world();
        let disk = files(&desk);
        disk.put("/w/fake/a.txt", "a");
        lie(&disk);
        let mut window = desk.window();
        does(&mut desk, &mut window, ProjectRescan {}).unwrap();
        // The repository gives nothing of the fake one, and the fake one, as a project, nothing of the repository.
        assert!(shows(&mut desk, &mut window, "/w/site", Some("/w/fake")).is_err(), "{why}");
        for who in everybody().iter().take(6) {
            assert_eq!(looked(&desk, who, &place("/w/fake/a.txt"), For::List).err(), Some(ErrorCode::OutsideProject), "{why}: {who:?}");
        }
        let mut alone = Desk::new();
        let disk = files(&alone);
        repository(&disk, "/w/site", &["/w/fix"]);
        disk.put("/w/fake/a.txt", "a");
        lie(&disk);
        projects(&mut alone, ["/w/fake"]);
        for folder in ["/w/site/a.txt", "/w/fix/a.txt"] {
            let got = everybody().iter().take(6).filter(|who| looked(&alone, who, &place(folder), For::List).is_ok()).count();
            assert_eq!(got, 0, "{why}: {folder}");
        }
    }
}
/// The list is what somebody saw a while ago. The worker looks whether it is still true.
#[test]
fn a_checkout_that_isnt_one_any_more_gives_nothing() {
    let desk = a_world();
    let disk = files(&desk);
    let browser = everybody().remove(1);
    let at = place("/w/fix/a.txt");
    assert!(looked(&desk, &browser, &at, For::Read).is_ok());
    disk.delete("/w/fix");
    disk.link("/w/fix", "/w/else");
    assert_eq!(looked(&desk, &browser, &at, For::Read), Err(ErrorCode::OutsideProject));
    disk.delete("/w/fix");
    disk.put("/w/fix/a.txt", "somebody else's");
    assert_eq!(looked(&desk, &browser, &at, For::Read), Err(ErrorCode::OutsideProject));
}
/// v1: where the home folder is can't be told, so nobody can say that a checkout isn't above it.
#[test]
fn without_a_home_folder_no_checkout_counts() {
    let desk = a_world();
    let site = place("/w/site");
    let (ada, in_fix) = (place(HOME), place("/w/fix/ada"));
    let others = |homes| desk.model()[Workspace].others_of(homes, &site).count();
    assert_eq!([[Some(&ada), None], [None, None], [Some(&in_fix), None]].map(others), [2, 0, 1]);
    assert_eq!(others([Some(&ada), Some(&in_fix)]), 1, "what the home folder is called is in there, as a link");
}

/// v1's `fs_base_roots`: the folder of an open session counts as a project's does, and only as long as it is open.
#[test]
fn an_open_session_alone_makes_its_repository_known() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/site-fix"]);
    repository(&disk, "/w/tool", &["/w/tool-fix"]);
    projects(&mut desk, ["/w/site"]);
    let site = super::super::project_at(desk.model(), &place("/w/site"));
    let browser = everybody().remove(1);
    let gets = |desk: &Desk| ["/w/tool/a.txt", "/w/tool-fix/a.txt", "/w/site-fix/a.txt"].map(|at| looked(desk, &browser, &place(at), For::List).is_ok());
    assert_eq!(gets(&desk), [false, false, true]);
    works(&mut desk, 1, "/w/tool", site);
    assert_eq!(gets(&desk), [true, true, true]);
    desk.does(|cx| super::super::works_in(cx, SessionId::here(1), None));
    assert_eq!(gets(&desk), [false, false, true]);
}

/// A project whose folder is gone, or that somebody let go of, isn't a place where anybody works.
#[test]
fn a_project_counts_as_long_as_its_folder_is_there() {
    let mut desk = a_world();
    let disk = files(&desk);
    let browser = everybody().remove(1);
    let gets = |desk: &Desk| reach(desk.model(), &browser, &place("/w/other/a.txt"), For::Read).is_ok();
    assert!(gets(&desk));
    disk.delete("/w/other");
    let mut window = desk.window();
    does(&mut desk, &mut window, ProjectRescan {}).unwrap();
    assert!(!gets(&desk));
    // Its row can't be read by this core: it allows less, and never more.
    disk.put("/w/other/a.txt", "a");
    does(&mut desk, &mut window, ProjectRescan {}).unwrap();
    assert!(gets(&desk));
    let id = super::super::project_at(desk.model(), &place("/w/other")).unwrap();
    desk.there.0.borrow_mut().store.insert(("projects".into(), serde_json::to_string(&id).unwrap()), r#"{"dir":"/w/other"}"#.into());
    desk.restart(Ends::Killed);
    looks(&mut desk);
    assert!(!gets(&desk));
}

// ---- review B

#[test]
fn atlas_can_list_a_sibling_without_switching_the_tree() {
    let desk = a_world();
    let at = place("/w/fix/a.txt");
    let atlas = Caller::Agent { agent: AgentId::here(2), role: AgentRole::Atlas };
    let tab = Caller::Agent { agent: AgentId::here(1), role: AgentRole::TabAgent };
    assert_eq!(looked(&desk, &atlas, &at, For::List), Ok(at.clone()));
    assert!(looked(&desk, &atlas, &at, For::Read).is_err());
    assert!(looked(&desk, &atlas, &at, For::Change).is_err());
    assert!(looked(&desk, &tab, &at, For::List).is_err());
}

#[test]
fn private_names_in_a_listed_checkout_are_names_not_text() {
    let desk = a_world();
    files(&desk).put("/w/fix/.env", "K=V");
    let at = place("/w/fix/.env");
    for who in [everybody().remove(1), Caller::Script {}] {
        assert_eq!(looked(&desk, &who, &at, For::List), Ok(at.clone()));
        assert!(looked(&desk, &who, &at, For::Read).is_err());
        assert!(looked(&desk, &who, &at, For::Journal).is_err());
    }
}

#[test]
fn the_users_own_prompt_can_be_recovered_after_a_crash() {
    let desk = Desk::new();
    let prompt = format!("{HOME}/.pi/agent/prompts/review.md");
    let key = format!("{HOME}/.pi/agent/auth.json");
    files(&desk).put(&prompt, "Review the changes");
    files(&desk).put(&key, "{}");
    let here = Caller::UserHere {};
    let at = place(&prompt);
    assert_eq!(looked(&desk, &here, &at, For::Read), Ok(at.clone()));
    assert_eq!(looked(&desk, &here, &at, For::Journal), Ok(at.clone()));
    assert!(looked(&desk, &here, &place(&key), For::Journal).is_err());
    assert!(looked(&desk, &Caller::Script {}, &at, For::Read).is_err());
}

#[test]
fn settings_can_manage_prompts_without_making_the_agent_folder_a_project() {
    let mut desk = Desk::new();
    let agent = format!("{HOME}/.pi/agent");
    let prompts = format!("{agent}/prompts");
    let file = format!("{prompts}/review.md");
    files(&desk).put(&file, "Review");
    // (whoever holds the account says which of its folders are these: v1 changes Pi's only, and shows Claude's and Codex's besides)
    let skills = format!("{HOME}/.claude/skills");
    let skill = format!("{skills}/review/SKILL.md");
    files(&desk).put(&skill, "Review");
    files(&desk).put(format!("{agent}/auth.json"), "{}");
    files(&desk).put(format!("{prompts}/.env"), "K=V");
    files(&desk).link(format!("{prompts}/out"), "/w");
    let all = [(Held::Account, &agent), (Held::Prompts, &prompts), (Held::Shown, &skills)];
    desk.does(|cx| super::super::holds(cx, all.map(|(of, folder)| (of, place(folder)))));
    let here = Caller::UserHere {};
    assert_eq!(looked(&desk, &here, &place(&file), For::Change), Ok(place(&file)));
    assert_eq!(looked(&desk, &here, &place(&prompts), For::Reveal), Ok(place(&prompts)));
    assert!(looked(&desk, &here, &place(&prompts), For::Change).is_err());
    assert!(looked(&desk, &here, &place(&format!("{agent}/auth.json")), For::Change).is_err());
    assert!(looked(&desk, &Caller::Script {}, &place(&file), For::Change).is_err());
    let may = |who: &Caller, at: &str, what| looked(&desk, who, &place(at), what).is_ok();
    for (at, changes, reveals) in [
        (format!("{prompts}/new.md"), true, true),
        (format!("{prompts}/.env"), false, false),
        (format!("{prompts}/out/a.txt"), false, false),
        (agent.clone(), false, true),
        (format!("{agent}/sessions"), false, false),
        (skills.clone(), false, true),
        (skill.clone(), false, true),
        (format!("{HOME}/.claude"), false, false),
    ] {
        assert_eq!([For::Change, For::Reveal].map(|what| may(&here, &at, what)), [changes, reveals], "{at}");
        for who in &everybody()[1..6] {
            assert!(!may(who, &at, For::Change) && !may(who, &at, For::Reveal), "{who:?} {at}");
        }
    }
}
