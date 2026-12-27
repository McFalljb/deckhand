//! Which account a start gets, by its folder and in one order; and what becomes of an account while somebody has chosen it.

use deckhand_protocol::{
    command::agents::{AgentAccountAdd, AgentAccountRemove, AgentAccountRename, AgentAccountSetDefault, SignIn},
    text::{AccountName, HostPath},
};

use super::{
    chosen::{EVERYWHERE, HERE, a_project, account, chooses, does, here, may_as, sets},
    *,
};
use crate::{
    engine::testing::Someone,
    limits::{ACCOUNT_NAME_CHARS_MAX, ACCOUNTS_BYTES_MAX, ACCOUNTS_FOUND_MAX, ACCOUNTS_MAX},
    workspace::testing::files,
};

/// Where Antigravity's list is, and its own profiles.
const LIST: &str = "/home/ada/.local/share/deckhand/antigravity/accounts.json";
const PROFILES: &str = "/home/ada/.local/share/deckhand/antigravity/profiles";
const KEY: &str = "AGY_CLI_FORCE_FILE_TOKEN_STORAGE";

fn name(text: &str) -> AccountName {
    text.parse().unwrap()
}
fn at(path: &str) -> HostPath {
    HostPath::new(path).unwrap()
}
fn looks_at_all(desk: &mut Desk) {
    desk.does(accounts::anew);
    login::goes_on(desk);
}
/// Folders beside the harness's own in which somebody has signed in, like `.scripted-work`.
pub fn has_accounts(desk: &mut Desk, all: &[&str]) {
    for it in all {
        files(desk).put(format!("/home/ada/.scripted-{it}/signed-in"), "");
    }
    looks_at_all(desk);
}
fn the_users(desk: &mut Desk, more: &[(&str, &str)]) {
    let users = [("HOME", "/home/ada"), ("PATH", "bin:/home/ada/bin:/usr/bin")];
    let all = users.iter().chain(more).map(|(name, is)| (name.to_string(), is.to_string())).collect();
    desk.does(|cx| launch::users_environment(cx, all));
    looks_at_all(desk);
}
type Sets = Vec<(&'static str, Option<String>)>;
/// What a start by the user would have: its account, who chose that, and what its program gets.
fn picks(desk: &mut Desk, it: &Wish) -> Result<(String, From, Sets), Refusal> {
    let harness = adapter::of(desk.model(), &it.harness).unwrap();
    choices::account(desk.model(), it, harness).map(|it| it.map(|it| (String::from(it.account.folder), it.from, it.sets)).expect("it has accounts"))
}
fn adds(desk: &mut Desk, who: &mut Someone, harness: &str, folder: Option<&str>, label: Option<&str>, stays: Option<&str>) -> Result<AccountName, Refusal> {
    let command = AgentAccountAdd { harness: harness.parse().unwrap(), folder: folder.map(at), label: label.map(name), name: stays.map(name), sign_in: None };
    does(desk, who, command).map(|it| it.account)
}
fn removes(desk: &mut Desk, who: &mut Someone, harness: &str, account: &str) -> Option<ErrorCode> {
    code(&does(desk, who, AgentAccountRemove { harness: harness.parse().unwrap(), account: name(account) }))
}
fn renames(desk: &mut Desk, who: &mut Someone, harness: &str, account: &str, to: &str) -> Option<ErrorCode> {
    code(&does(desk, who, AgentAccountRename { harness: harness.parse().unwrap(), account: name(account), label: name(to) }))
}
fn is_default(desk: &mut Desk, who: &mut Someone, harness: &str, account: Option<&str>) -> Option<ErrorCode> {
    code(&does(desk, who, AgentAccountSetDefault { harness: harness.parse().unwrap(), account: account.map(name) }))
}
fn rows(desk: &Desk, harness: &str) -> Vec<String> {
    let all = accounts::rows(&See { model: desk.model(), who: &Caller::UserHere {}, client: None });
    all.into_iter()
        .filter(|it| it.harness.as_str() == harness)
        .map(|it| format!("{}{}{}", it.account, if it.is_default { " default" } else { "" }, if it.can_remove { "" } else { " stays" }))
        .collect()
}
fn by_hand(n: u64) -> Wish {
    Wish { by_hand: true, ..wish(n, Talk::New) }
}
fn variable(desk: &Desk, var: &str) -> Option<String> {
    last(desk).env.iter().find_map(|it| it.strip_prefix(&format!("{var}=")).map(String::from))
}

/// One after the other is taken away, and the next one counts.
#[test]
fn whoever_chose_an_account_goes_before_whoever_didnt() {
    let (mut desk, mut window) = a_project();
    has_accounts(&mut desk, &["said", "before", "project", "global", "here", "last"]);
    the_users(&mut desk, &[("SCRIPTED_HOME", "/home/ada/.scripted-env")]);
    let folder = |of: &str| format!("/home/ada/.scripted-{of}");
    let uses = |desk: &mut Desk, project: Option<u64>, of: &str| {
        let its = Account { name: line("x"), folder: place(&folder(of)) };
        desk.does(|cx| accounts::used(cx, &"scripted".parse().unwrap(), project.map(ProjectId::here), Some(&its)));
    };
    uses(&mut desk, Some(1), "here");
    uses(&mut desk, None, "last");
    chooses(&mut desk, &mut window, EVERYWHERE, account(Some("Global")));
    chooses(&mut desk, &mut window, here(), account(Some("Project")));
    // An agent that had one.
    let child = runs(&mut desk, &Wish { chosen: Chosen { account: Some(name("Before")), ..Chosen::default() }, ..by_hand(1) });
    ends(&mut desk, child);
    uses(&mut desk, Some(1), "here");
    uses(&mut desk, None, "last");
    let mut it = Wish { chosen: Chosen { account: Some(name("Said")), ..Chosen::default() }, ..by_hand(1) };
    let is = |desk: &mut Desk, it: &Wish, of: &str, from| {
        let (at, by, sets) = picks(desk, it).unwrap();
        assert_eq!((at, by), (folder(of), from));
        // Whoever wants to start one sees the same.
        let start = in_start(&See { model: desk.model(), who: &HERE, client: None }).unwrap();
        assert_eq!(start.last.as_ref().map(|it| it.as_str()), Some("scripted"));
        if it.agent == agent(2) && of != "env" {
            let all = start.projects.into_iter().find(|_| it.project.is_some()).map_or(start.everywhere, |it| it.rows);
            let row = all.into_iter().find(|it| it.harness.as_str() == "scripted").unwrap();
            assert_eq!(row.account.map(|it| it.as_str().to_lowercase()), Some(of.to_string()));
        }
        assert_eq!(sets, if of == "env" { vec![] } else { vec![("SCRIPTED_HOME", Some(folder(of)))] }, "{of}");
    };
    is(&mut desk, &it, "said", From::Said);
    it.chosen.account = None;
    is(&mut desk, &it, "before", From::Before);
    it.agent = agent(2);
    is(&mut desk, &it, "project", From::Project);
    chooses(&mut desk, &mut window, here(), account(None));
    is(&mut desk, &it, "global", From::Everywhere);
    chooses(&mut desk, &mut window, EVERYWHERE, account(None));
    is(&mut desk, &it, "here", From::Last);
    is(&mut desk, &Wish { project: None, ..it.clone() }, "last", From::Last);
    // What nobody chose is passed over if it isn't there any more.
    for (gone, next, from) in [("here", "last", From::Last), ("last", "env", From::Own)] {
        files(&desk).delete(folder(gone));
        looks_at_all(&mut desk);
        is(&mut desk, &it, next, from);
    }
    // The harness that they started last is the first that they are offered.
    for harness in ["silent", "scripted", "shares", "scripted"] {
        desk.later(Duration::from_millis(5));
        desk.does(|cx| accounts::used(cx, &harness.parse().unwrap(), None, None));
        let start = in_start(&See { model: desk.model(), who: &HERE, client: None }).unwrap();
        assert_eq!(start.last.unwrap().as_str(), harness);
    }
    // (while nobody knows whether it is there, nobody takes another one)
    uses(&mut desk, None, "global");
    desk.does(|cx| drop(cx.model[Harnesses].seen.remove(&"scripted".parse().unwrap())));
    assert_eq!(code(&picks(&mut desk, &Wish { project: None, ..it.clone() })), Some(ErrorCode::Busy));
}

/// What the user's shell says of its account counts for no program of another one, also if that is the ordinary one.
#[test]
fn a_program_gets_its_own_accounts_folder_whatever_the_shell_says() {
    let (mut desk, mut window) = a_project();
    has_accounts(&mut desk, &["work"]);
    files(&desk).put("/home/ada/.scripted/signed-in", "");
    the_users(&mut desk, &[("SCRIPTED_HOME", "/home/ada/.scripted-work")]);
    let mut n = 1;
    let mut gets = |desk: &mut Desk, of: Option<&str>| {
        n += 1;
        let child = runs(desk, &Wish { chosen: Chosen { account: of.map(name), ..Chosen::default() }, ..by_hand(n) });
        ends(desk, child);
        variable(desk, "SCRIPTED_HOME")
    };
    let work = Some("/home/ada/.scripted-work".to_string());
    assert_eq!(gets(&mut desk, None), work);
    // (the shell's own is the first, and `~/.scripted` is beside it)
    let ordinary = rows(&desk, "scripted").into_iter().find(|it| !it.contains("default")).unwrap();
    assert_eq!(gets(&mut desk, Some(&ordinary)), None, "{ordinary}: the variable is taken away");
    assert_eq!(gets(&mut desk, None), None, "it is the one of the last start");
    the_users(&mut desk, &[]);
    assert_eq!(gets(&mut desk, Some("Work")), work);
    chooses(&mut desk, &mut window, here(), account(Some("Work")));
    // An agent of the user's own, with no environment of theirs, has the account all the same.
    let job = Wish { by: StartedBy::User { role: AgentRole::Job, asked: None }, ..wish(20, Talk::New) };
    runs(&mut desk, &job);
    assert_eq!(variable(&desk, "SCRIPTED_HOME"), work);
}

/// A project's account is a folder. Its name can be another's by then, and the folder can be gone.
#[test]
fn a_name_that_another_folder_has_by_now_is_another_account() {
    let (mut desk, mut window) = a_project();
    has_accounts(&mut desk, &["work", "play"]);
    chooses(&mut desk, &mut window, here(), account(Some("Work")));
    assert_eq!(renames(&mut desk, &mut window, "scripted", "Work", "Play"), Some(ErrorCode::AlreadyExists));
    assert_eq!(renames(&mut desk, &mut window, "scripted", "Work", "Old"), None);
    assert_eq!(renames(&mut desk, &mut window, "scripted", "Play", "Work"), None);
    let is = |desk: &mut Desk| picks(desk, &by_hand(2)).map(|(folder, from, _)| (folder, from));
    assert_eq!(is(&mut desk).unwrap(), ("/home/ada/.scripted-work".into(), From::Project));
    let said = Wish { chosen: Chosen { account: Some(name("work")), ..Chosen::default() }, ..by_hand(2) };
    assert_eq!(picks(&mut desk, &said).unwrap().0, "/home/ada/.scripted-play");
    // It goes, and nobody gets the other one.
    files(&desk).delete("/home/ada/.scripted-work");
    looks_at_all(&mut desk);
    let gone = is(&mut desk).unwrap_err();
    let Some(Detail::Choice(choice)) = gone.detail() else { panic!("{gone:?}") };
    assert_eq!((gone.code(), choice.project, choice.account.is_some()), (ErrorCode::ProjectChoiceGone, ProjectId::here(1), true));
    let once = Wish { use_default_for_now: true, ..by_hand(2) };
    assert_eq!(code(&may_as(&mut desk, &HERE, &once)), Some(ErrorCode::BadArguments), "that is no choice that can't be read");
}

/// Between the look and the start the folder goes, or somebody else gets the keychain.
#[test]
fn the_account_is_looked_at_once_more_right_before_the_start() {
    let (mut desk, mut window) = a_project();
    has_accounts(&mut desk, &["work"]);
    files(&desk).put(format!("{PROFILES}/own/antigravity-acp/acp_token.json"), "{}");
    looks_at_all(&mut desk);
    let sees = |desk: &mut Desk, it: &Wish| {
        let looks = desk.tries(|cx| looks(cx, it)).unwrap();
        code(&looks.work(&mut a_worker(files(desk).files())))
    };
    for harness in ["scripted", "shares"] {
        let put = |desk: &Desk, it: &str| {
            let disk = files(desk);
            disk.put(format!("/home/ada/bin/{it}"), "");
            disk.mode(format!("/home/ada/bin/{it}"), 0o755);
        };
        put(&desk, harness);
    }
    let work = Wish { chosen: Chosen { account: Some(name("Work")), ..Chosen::default() }, ..by_hand(1) };
    assert_eq!(sees(&mut desk, &work), None);
    let before = desk.tries(|cx| looks(cx, &work)).unwrap();
    files(&desk).rename("/home/ada/.scripted-work", "/home/ada/.scripted-gone");
    assert_eq!(code(&before.work(&mut a_worker(files(&desk).files()))), Some(ErrorCode::NotFound));

    let shares = |account: &str| Wish { harness: "shares".parse().unwrap(), chosen: Chosen { account: Some(name(account)), ..Chosen::default() }, ..by_hand(1) };
    assert_eq!([sees(&mut desk, &shares("default")), sees(&mut desk, &shares("own"))], [None, None]);
    let before = ["default", "own"].map(|it| desk.tries(|cx| looks(cx, &shares(it))).unwrap());
    files(&desk).put(LIST, r#"{"accounts":[{"name":"own","dir":"/home/ada/other"},{"name":"b","storage":"keyring"}]}"#);
    for looks in before {
        assert_eq!(code(&looks.work(&mut a_worker(files(&desk).files()))), Some(ErrorCode::Stale));
    }
    // A yes to one is none to another: the question has the folder.
    let asks = |desk: &Desk| asks_for(desk.model(), &"scripted".parse().unwrap(), Some(ProjectId::here(1)), None).unwrap();
    has_accounts(&mut desk, &["a", "b"]);
    chooses(&mut desk, &mut window, here(), account(Some("A")));
    let first = asks(&desk);
    renames(&mut desk, &mut window, "scripted", "A", "C");
    renames(&mut desk, &mut window, "scripted", "B", "A");
    chooses(&mut desk, &mut window, here(), account(Some("A")));
    assert!(first.contains(".scripted-a") && asks(&desk).contains(".scripted-b"), "{first}");
    // It was looked for, and then the project has another one.
    let it = by_hand(5);
    let seen = desk.tries(|cx| Ok::<_, Refusal>(now(cx, &it, &saw(2, &it)))).unwrap();
    chooses(&mut desk, &mut window, here(), account(Some("C")));
    assert_eq!(code(&desk.tries(|cx| start(cx, &it, &seen))), Some(ErrorCode::Stale));
}

#[test]
fn an_account_that_somebody_has_chosen_stays_and_no_undo_brings_one_back() {
    let (mut desk, mut window) = a_project();
    has_accounts(&mut desk, &["work"]);
    let remove = |desk: &mut Desk, window: &mut Someone| removes(desk, window, "scripted", "Work");
    chooses(&mut desk, &mut window, here(), account(Some("Work")));
    let refused = does(&mut desk, &mut window, AgentAccountRemove { harness: "scripted".parse().unwrap(), account: name("Work") }).unwrap_err();
    assert!(refused.code() == ErrorCode::NotNow && refused.message().contains("site"), "{refused:?}");
    let cleared = chooses(&mut desk, &mut window, here(), account(None));
    assert_eq!(is_default(&mut desk, &mut window, "scripted", Some("Work")), None);
    assert_eq!(rows(&desk, "scripted"), ["Scripted stays", "Work default"]);
    assert_eq!(remove(&mut desk, &mut window), Some(ErrorCode::NotNow));
    assert_eq!(is_default(&mut desk, &mut window, "scripted", None), None);
    assert_eq!(removes(&mut desk, &mut window, "scripted", "Scripted"), Some(ErrorCode::BadArguments));
    assert_eq!(remove(&mut desk, &mut window), None);
    // It isn't found again, also not by the next core, and stays guarded: nothing in it is a project.
    let is_guarded = |desk: &Desk| desk.model()[Harnesses].accounts.get(&("scripted".parse().unwrap(), place("/home/ada/.scripted-work"))).is_some_and(|it| it.removed);
    assert!(is_guarded(&desk) && files(&desk).get("/home/ada/.scripted-work/signed-in").is_some());
    desk.restart(Ends::Killed);
    desk.attaches();
    knows(&mut desk);
    login::goes_on(&mut desk);
    assert!(is_guarded(&desk));
    assert_eq!(rows(&desk, "scripted"), ["Scripted default stays"]);
    let mut window = desk.window();
    let project = workspace::testing::adds(&mut desk, &mut window, "/home/ada/.scripted-work");
    assert!(project.is_err(), "{project:?}");
    // What would choose it again waits until it is there again.
    let undo = |desk: &mut Desk, window: &mut Someone| code(&does(desk, window, deckhand_protocol::command::agents::AgentConfigureReset { change: Some(cleared) }));
    let before = desk.model()[Harnesses].choices.iter().count();
    assert_eq!(undo(&mut desk, &mut window), Some(ErrorCode::Gone));
    assert_eq!(desk.model()[Harnesses].choices.iter().count(), before);
    assert_eq!(adds(&mut desk, &mut window, "scripted", Some("/home/ada/.scripted-work"), None, None).unwrap(), name("Work"));
    assert_eq!(undo(&mut desk, &mut window), None);
    assert_eq!(picks(&mut desk, &by_hand(3)).unwrap().0, "/home/ada/.scripted-work");
}

/// Agents that were started before go on, and what they ask for is done by the first jobs of a core that knows no shell yet.
#[test]
fn a_new_core_guards_every_account_before_its_first_job() {
    let (mut desk, mut window) = a_project();
    has_accounts(&mut desk, &["work", "old"]);
    files(&desk).folder("/w/other");
    adds(&mut desk, &mut window, "scripted", Some("/w/other"), None, None).unwrap();
    assert_eq!(removes(&mut desk, &mut window, "scripted", "Old"), None);
    let guarded = |desk: &Desk| {
        let all = desk.there.0.borrow().guarded.clone();
        let all = all.iter().filter(|it| it.harness.as_str() == "scripted").map(|it| (String::from(it.folder.clone()), it.removed));
        all.collect::<std::collections::BTreeMap<_, _>>()
    };
    let all = [("/home/ada/.scripted", false), ("/home/ada/.scripted-old", true), ("/home/ada/.scripted-work", false), ("/w/other", false)];
    assert_eq!(guarded(&desk), all.map(|(at, removed)| (at.to_string(), removed)).into());
    // One that a newer Deckhand has written is one all the same.
    desk.there.0.borrow_mut().store.insert(("harness_accounts".into(), r#"["scripted","/w/newer"]"#.into()), r#"{"is":"more"}"#.into());
    let before = desk.there.0.borrow().trail.len();
    desk.restart(Ends::Killed);
    let trail = desk.there.0.borrow().trail[before..].to_vec();
    let first = |what: &str| trail.iter().position(|it| it.starts_with(what)).unwrap_or_else(|| panic!("no {what}: {trail:?}"));
    assert!(first("guards") < first("start "), "{trail:?}");
    // (a folder that only a look finds is one from then on)
    let known = guarded(&desk);
    assert_eq!([known.get("/home/ada/.scripted-old"), known.get("/w/other"), known.get("/w/newer")], [Some(&true), Some(&false), Some(&false)]);
    desk.attaches();
    knows(&mut desk);
    login::goes_on(&mut desk);
    assert_eq!(guarded(&desk).get("/home/ada/.scripted-work"), Some(&false));
}

/// All in an account's folder is guarded, so nothing of the user's may be in one.
#[test]
fn a_folder_with_something_else_in_it_is_no_account() {
    let (mut desk, mut window) = a_project();
    let disk = files(&desk);
    ["/home/ada/of/mine", "/home/ada/.gemini", "/w/other", "/home/ada/.local/share/deckhand"].iter().for_each(|it| disk.folder(it));
    disk.link("/home/ada/home", "/home/ada");
    for (folder, why) in [
        ("/home/ada", ErrorCode::BadArguments),
        ("/", ErrorCode::BadArguments),
        ("/home/ada/home", ErrorCode::BadArguments),
        ("/home/ada/.local/share", ErrorCode::BadArguments),
        ("/w", ErrorCode::BadArguments),
        ("/w/site", ErrorCode::BadArguments),
        ("/home/ada/.gemini", ErrorCode::BadArguments),
        ("/nowhere", ErrorCode::NotFound),
    ] {
        assert_eq!(code(&adds(&mut desk, &mut window, "scripted", Some(folder), None, None)), Some(why), "{folder}");
    }
    assert_eq!(code(&adds(&mut desk, &mut window, "scripted", None, Some("Work"), None)), Some(ErrorCode::BadArguments));
    assert_eq!(code(&adds(&mut desk, &mut window, "scripted", Some("/w/other"), None, Some("other"))), Some(ErrorCode::BadArguments), "only Antigravity's have a name that stays");
    assert_eq!(code(&adds(&mut desk, &mut window, "silent", Some("/w/other"), None, None)), Some(ErrorCode::Unsupported));
    assert_eq!(adds(&mut desk, &mut window, "scripted", Some("/w/other"), Some(" Mine "), None).unwrap(), name("Mine"));
    assert_eq!(code(&adds(&mut desk, &mut window, "scripted", Some("/w/other"), None, None)), Some(ErrorCode::AlreadyExists));
    let list = desk.there.0.borrow().store.keys().filter(|(table, _)| table == "harness_accounts").count();
    assert_eq!(list, 1);
}

// ---- Antigravity's

fn list(desk: &Desk) -> serde_json::Value {
    files(desk).get(LIST).map_or(serde_json::Value::Null, |it| serde_json::from_slice(&it).unwrap())
}

#[test]
fn an_account_of_antigravity_has_a_name_that_stays_and_one_uses_the_keychain() {
    let (mut desk, mut window) = a_project();
    let (work, mine) = ("/home/ada/.gemini-work", "/home/ada/.gemini");
    files(&desk).put(LIST, r#"{"theirs":1,"agyPath":"/bin/agy"}"#);
    files(&desk).put(format!("{work}/antigravity-acp/acp_token.json"), "{}");
    files(&desk).put(format!("{mine}/antigravity-cli/installation_id"), "x");
    looks_at_all(&mut desk);
    assert_eq!(rows(&desk, "shares"), ["Default default stays", "Shares", "Work"]);
    assert_eq!((&list(&desk)["theirs"], &list(&desk)["agyPath"]), (&1.into(), &"/bin/agy".into()));
    // A new profile: its name stays, whatever it is called.
    assert_eq!(adds(&mut desk, &mut window, "shares", None, Some("Acme"), Some("acme-1")).unwrap(), name("Acme"));
    assert_eq!(renames(&mut desk, &mut window, "shares", "acme-1", "Other"), None);
    let its = |desk: &Desk| list(desk)["accounts"].as_array().unwrap().iter().find(|it| it["name"] == "acme-1").cloned().unwrap();
    assert_eq!(its(&desk), serde_json::json!({ "name": "acme-1", "method": "oauth-personal", "label": "Other", "storage": "file" }));
    for (stays, why) in [("acme-1", ErrorCode::AlreadyExists), ("Acme", ErrorCode::BadArguments), ("default", ErrorCode::AlreadyExists)] {
        assert_eq!(code(&adds(&mut desk, &mut window, "shares", None, None, Some(stays))), Some(why), "{stays}");
    }
    // Only the keychain's own goes without the variable; and who has no sign-in yet hears whose it can be.
    let gets = |desk: &mut Desk, account: &str, n| {
        let it = Wish { harness: "shares".parse().unwrap(), chosen: Chosen { account: Some(name(account)), ..Chosen::default() }, ..by_hand(n) };
        let begun = starts(desk, &it).unwrap();
        begins(desk, begun.child);
        ends(desk, begun.child);
        (variable(desk, KEY), begun.warnings.iter().any(|it| it.as_str().contains("keychain")))
    };
    let file = || Some("1".to_string());
    the_users(&mut desk, &[(KEY, "1")]);
    assert_eq!([gets(&mut desk, "default", 2), gets(&mut desk, "Work", 3), gets(&mut desk, "Other", 4)], [(None, false), (file(), false), (file(), true)]);
    // It has its own default, in the list that Pi has, too.
    assert_eq!(code(&does(&mut desk, &mut window, sets("shares", EVERYWHERE, account(Some("Work"))))), Some(ErrorCode::Unsupported));
    assert_eq!(is_default(&mut desk, &mut window, "shares", Some("Work")), None);
    assert_eq!(list(&desk)["defaultAccount"], "work");
    let new = Wish { harness: "shares".parse().unwrap(), ..by_hand(9) };
    assert_eq!(picks(&mut desk, &new).map(|(folder, from, _)| (folder, from)).unwrap(), (work.into(), From::Everywhere));
    assert_eq!(removes(&mut desk, &mut window, "shares", "Work"), Some(ErrorCode::NotNow));
    assert_eq!(is_default(&mut desk, &mut window, "shares", None), None);
    // Whoever is taken off is remembered, in the file, so whoever starts anew guards it, too. Nothing of it is deleted.
    assert_eq!([removes(&mut desk, &mut window, "shares", "Work"), removes(&mut desk, &mut window, "shares", "Default")], [None, Some(ErrorCode::BadArguments)]);
    files(&desk).folder(format!("{PROFILES}/acme-1"));
    looks_at_all(&mut desk);
    assert_eq!(removes(&mut desk, &mut window, "shares", "Other"), None);
    let removed = serde_json::json!([work, format!("{PROFILES}/acme-1")]);
    for _ in 0..2 {
        assert_eq!((&list(&desk)["removedDirs"], rows(&desk, "shares")), (&removed, vec!["Default default stays".to_string(), "Shares".into()]));
        assert!(files(&desk).get(format!("{work}/antigravity-acp/acp_token.json")).is_some());
        assert!(workspace::testing::adds(&mut desk, &mut window, work).is_err());
        desk.restart(Ends::Killed);
        desk.attaches();
        knows(&mut desk);
        login::goes_on(&mut desk);
        window = desk.window();
    }
    assert_eq!(adds(&mut desk, &mut window, "shares", Some(work), None, None).unwrap(), name("Work"));
    assert_eq!(list(&desk)["removedDirs"], serde_json::json!([format!("{PROFILES}/acme-1")]));
}

#[test]
fn whoever_holds_the_keychain_isnt_removed_here() {
    let (mut desk, mut window) = a_project();
    files(&desk).put(LIST, r#"{"accounts":[{"name":"kc","method":"oauth-personal","storage":"keyring"}]}"#);
    looks_at_all(&mut desk);
    let before = list(&desk);
    let refused = does(&mut desk, &mut window, AgentAccountRemove { harness: "shares".parse().unwrap(), account: name("kc") }).unwrap_err();
    assert!(refused.code() == ErrorCode::NotNow && refused.message().contains("/antigravity remove kc"), "{refused:?}");
    // It gets it only after Deckhand looked: the list as it is by then counts.
    files(&desk).put(LIST, r#"{"accounts":[{"name":"kc","method":"oauth-personal","storage":"keyring"},{"name":"b"}]}"#);
    looks_at_all(&mut desk);
    files(&desk).put(LIST, r#"{"accounts":[{"name":"b","storage":"keyring"}]}"#);
    assert_eq!(removes(&mut desk, &mut window, "shares", "b"), Some(ErrorCode::NotNow));
    assert_eq!((before["accounts"].as_array().unwrap().len(), list(&desk)["accounts"].as_array().unwrap().len()), (1, 1));
}

#[test]
fn an_enterprise_account_needs_both_of_its_cloud_fields() {
    let (mut desk, mut window) = a_project();
    let mut adds = |desk: &mut Desk, method: &str, project: Option<&str>, location: Option<&str>| {
        let sign_in = Some(SignIn { method: line(method), cloud_project: project.map(line), cloud_location: location.map(line) });
        code(&does(desk, &mut window, AgentAccountAdd { harness: "shares".parse().unwrap(), folder: None, label: None, name: Some(name("firm")), sign_in }))
    };
    for (project, location) in [(None, None), (Some("p"), None), (None, Some("eu")), (Some(" "), Some("eu"))] {
        assert_eq!(adds(&mut desk, "oauth-business", project, location), Some(ErrorCode::BadArguments));
    }
    assert_eq!(adds(&mut desk, "a-new-way", None, None), Some(ErrorCode::BadArguments));
    assert_eq!(adds(&mut desk, "oauth-business", Some("p"), Some("eu")), None);
    let its = list(&desk)["accounts"][0].clone();
    assert_eq!((&its["gcpProject"], &its["gcpLocation"]), (&"p".into(), &"eu".into()));
    // Somebody takes one of them away.
    files(&desk).put(LIST, r#"{"accounts":[{"name":"firm","method":"oauth-business","gcpProject":"p"}]}"#);
    looks_at_all(&mut desk);
    let it = Wish { harness: "shares".parse().unwrap(), chosen: Chosen { account: Some(name("firm")), ..Chosen::default() }, ..by_hand(1) };
    assert_eq!(code(&picks(&mut desk, &it)), Some(ErrorCode::NotNow));
}

/// Pi is at it, or it can't be read: nobody writes over it, and nobody is told that it was done.
#[test]
fn a_list_that_somebody_else_has_just_now_stays_theirs() {
    let (mut desk, mut window) = a_project();
    files(&desk).put(LIST, r#"{"accounts":[{"name":"a"}]}"#);
    looks_at_all(&mut desk);
    files(&desk).put(format!("{LIST}.lock"), "");
    assert_eq!(renames(&mut desk, &mut window, "shares", "a", "Mine"), Some(ErrorCode::Busy));
    files(&desk).delete(format!("{LIST}.lock"));
    // Its name is another folder's by then.
    files(&desk).put(LIST, r#"{"accounts":[{"name":"a","dir":"/home/ada/other"}]}"#);
    assert_eq!([renames(&mut desk, &mut window, "shares", "a", "Mine"), removes(&mut desk, &mut window, "shares", "a")], [Some(ErrorCode::Stale); 2]);
    assert_eq!(list(&desk), serde_json::json!({ "accounts": [{ "name": "a", "dir": "/home/ada/other" }] }));
    for bad in ["[1]", "{ not JSON", &" x".repeat(ACCOUNTS_BYTES_MAX)] {
        files(&desk).put(LIST, bad);
        looks_at_all(&mut desk);
        let it = Wish { harness: "shares".parse().unwrap(), ..by_hand(1) };
        assert_eq!(code(&picks(&mut desk, &it)), Some(ErrorCode::NotReadable));
        assert_eq!(adds(&mut desk, &mut window, "shares", None, None, Some("new")).unwrap_err().code(), ErrorCode::NotReadable);
        assert_eq!(files(&desk).get(LIST).unwrap(), bad.as_bytes());
    }
}

#[test]
pub fn there_are_so_many_accounts_and_their_names_are_so_long() {
    let (mut desk, mut window) = a_project();
    let all: Vec<String> = (0..ACCOUNTS_FOUND_MAX + 5).map(|n| format!("{n:03}")).collect();
    has_accounts(&mut desk, &all.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(rows(&desk, "scripted").len(), 1 + ACCOUNTS_FOUND_MAX);
    let mut add = |desk: &mut Desk, n: usize| {
        files(desk).folder(format!("/w/acc/{n}"));
        code(&adds(desk, &mut window, "scripted", Some(&format!("/w/acc/{n}")), None, None))
    };
    assert!((0..ACCOUNTS_MAX).all(|n| add(&mut desk, n).is_none()));
    assert_eq!(add(&mut desk, ACCOUNTS_MAX), Some(ErrorCode::NoRoom));
    let list: Vec<_> = (0..ACCOUNTS_MAX).map(|n| serde_json::json!({ "name": format!("a{n}") })).collect();
    files(&desk).put(LIST, serde_json::json!({ "accounts": list }).to_string());
    looks_at_all(&mut desk);
    assert_eq!(code(&adds(&mut desk, &mut window, "shares", None, None, Some("new"))), Some(ErrorCode::NoRoom));
    let long = "é".repeat(ACCOUNT_NAME_CHARS_MAX);
    assert_eq!(renames(&mut desk, &mut window, "shares", "a1", &long), None);
    assert_eq!(renames(&mut desk, &mut window, "shares", "a2", &format!("{long}é")), Some(ErrorCode::BadArguments));
}

/// Somebody else's account is another one, by its folder: an agent that starts one asks for that.
#[test]
fn an_agent_that_starts_one_on_another_account_is_known_to() {
    let (mut desk, mut window) = a_project();
    has_accounts(&mut desk, &["work"]);
    let child = runs(&mut desk, &Wish { chosen: Chosen { account: Some(name("Work")), ..Chosen::default() }, ..by_hand(1) });
    let is = |desk: &mut Desk, said: Option<&str>| {
        desk.tries(|cx| {
            let caller: &'static Caller = Box::leak(Box::new(Caller::Agent { agent: agent(1), role: AgentRole::TabAgent }));
            cx.caller = caller;
            Ok::<_, Refusal>(is_another_account(cx, &"scripted".parse().unwrap(), Some(ProjectId::here(1)), said.map(name).as_ref()))
        })
        .unwrap()
    };
    assert_eq!([is(&mut desk, None), is(&mut desk, Some("work")), is(&mut desk, Some("scripted"))], [false, false, true]);
    renames(&mut desk, &mut window, "scripted", "Work", "Old");
    assert_eq!([is(&mut desk, Some("old")), is(&mut desk, Some("work"))], [false, false], "a name that isn't there starts nothing");
    ends(&mut desk, child);
}
