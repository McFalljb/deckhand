//! From a local window's checklist through the holder. Only the terminal guard runs, against a stand-in in a private home.

use super::{
    login::{a_user, goes_on},
    *,
};
use crate::{
    engine::testing::{Heard, Someone, finished},
    workspace,
};
use deckhand_protocol::{
    command::{
        agents::{AgentInstall, InstallAction},
        desk::{FolderChoice, FolderKind, FolderSet, SetupOpen},
    },
    view::ViewName,
};

const BIN: &str = "/home/ada/bin/scripted";
const NPM: &str = "/home/ada/bin/npm";
const COPY: &str = "/home/ada/lib/node_modules/@scripts/scripted/start.js";

fn put(disk: &Disk, at: &str) {
    disk.put(at, "stand-in");
    disk.mode(at, 0o755);
}
fn checklist(update: bool) -> (Desk, Someone, Disk, AgentInstall) {
    let mut desk = desk();
    let disk = desk.there.0.borrow().files.clone();
    put(&disk, NPM);
    if update {
        put(&disk, COPY);
        disk.link(BIN, COPY);
    }
    let mut user = a_user(&mut desk);
    desk.does(looks_anew);
    goes_on(&mut desk);
    desk.hears(&mut user);
    let row = &user.views.views().start.as_ref().unwrap().everywhere[0];
    let offer = row.install.clone().unwrap();
    assert!(offer.runs_here);
    assert_eq!(offer.update, update);
    assert_eq!(offer.copy.as_ref().map(|it| it.get().as_str()), update.then_some(COPY));
    let action = if update { InstallAction::Update } else { InstallAction::Install };
    let click = AgentInstall { harness: row.harness.clone(), item: Some(offer.item), target: Some(offer.target), command: Some(offer.command), action, tab: None };
    (desk, user, disk, click)
}
fn ask(desk: &mut Desk, user: &mut Someone, command: impl Into<deckhand_protocol::command::Command>) -> Heard {
    desk.asks(user, command);
    goes_on(desk);
    match desk.heard(user).pop().unwrap() {
        Heard::Finished(it) => *it,
        it => it,
    }
}
#[test]
fn the_click_agrees_to_one_item_one_command_and_one_copy() {
    let (mut desk, mut user, _, click) = checklist(true);
    let mut browser = desk.browser();
    desk.watch(&mut browser, &[ViewName::Start]);
    desk.hears(&mut browser);
    assert!(browser.views.views().start.as_ref().unwrap().everywhere.iter().all(|it| it.install.is_none()));
    for other in [
        AgentInstall { command: Some(line("another")), ..click.clone() },
        AgentInstall { item: Some(line("another")), ..click.clone() },
        AgentInstall { target: None, ..click.clone() },
        AgentInstall { action: InstallAction::Install, ..click.clone() },
    ] {
        assert_eq!(ask(&mut desk, &mut user, other), Heard::Refused(ErrorCode::Stale));
    }
    for changed in [BIN, COPY, NPM, "absent"] {
        let (mut desk, mut user, disk, click) = checklist(changed != "absent");
        if changed == "absent" {
            put(&disk, BIN);
        } else {
            disk.delete(changed);
            if changed == BIN {
                disk.link(BIN, "/elsewhere");
            } else {
                put(&disk, changed);
            }
        }
        assert_eq!(ask(&mut desk, &mut user, click), Heard::Refused(ErrorCode::Stale), "{changed}");
    }
}
#[test]
fn one_visible_install_survives_the_core_and_failure_looks_again() {
    let (mut desk, mut user, disk, click) = checklist(false);
    desk.asks(&mut user, click.clone());
    desk.asks(&mut user, click.clone());
    goes_on(&mut desk);
    let heard = desk.heard(&mut user);
    assert!(heard.contains(&finished(Heard::Done)) && heard.contains(&Heard::Refused(ErrorCode::Busy)), "{heard:?}");
    let installer = &user.views.views().start.as_ref().unwrap().installer;
    let before = installer.clone().unwrap();
    let tab = before.get().tab;
    let child = desk.model()[Harnesses].installer.get(&()).unwrap().child;
    begins(&mut desk, child);
    let launch = desk.there.0.borrow().holder.launch(child);
    assert!(matches!(launch.role, deckhand_holder_wire::launch::Role::Terminal(_)));
    assert!(!launch.env.iter().any(|it| it.starts_with("DECKHAND_") || it.starts_with("EDITOR=")));
    desk.restart(Ends::Killed);
    desk.attaches();
    knows(&mut desk);
    let mut user = a_user(&mut desk);
    desk.hears(&mut user);
    assert_eq!(user.views.views().start.as_ref().unwrap().installer, Some(before));
    assert_eq!(ask(&mut desk, &mut user, click), Heard::Refused(ErrorCode::Busy));
    assert_eq!(ask(&mut desk, &mut user, SetupOpen { open: false }), Heard::Refused(ErrorCode::Busy));
    assert_eq!(desk.there.0.borrow().holder.running(), [child]);
    put(&disk, BIN);
    desk.holder(|holder| vec![holder.ends(child, Some(1))]);
    goes_on(&mut desk);
    assert!(installed(desk.model(), &"scripted".parse().unwrap()).unwrap().program.is_some());
    assert_eq!(ask(&mut desk, &mut user, SetupOpen { open: false }), Heard::Done);
    let dismiss = AgentInstall { harness: "scripted".parse().unwrap(), action: InstallAction::Dismiss, command: None, item: None, target: None, tab: Some(tab) };
    assert_eq!(ask(&mut desk, &mut user, dismiss), Heard::Done);
    assert!(user.views.views().start.as_ref().unwrap().installer.is_none());
}
#[test]
fn finish_checks_both_before_making_either_and_keeps_them_together() {
    let mut desk = desk();
    let mut user = desk.window();
    let disk = desk.there.0.borrow().files.clone();
    let main = "/w/notes";
    let chats = "/w/talk";
    let finish = FolderSet {
        folder: FolderKind::Main,
        path: Some(main.parse().unwrap()),
        create: Some(true),
        finish: Some(true),
        also: Some(vec![FolderChoice { folder: FolderKind::Chats, path: Some(chats.parse().unwrap()), create: Some(true) }]),
    };
    disk.put(chats, "a file");
    assert_eq!(ask(&mut desk, &mut user, finish.clone()), Heard::Refused(ErrorCode::WrongKind));
    assert!(disk.thing(main).is_none());
    assert_eq!(workspace::chats(desk.model()), Some(&place("/home/ada/Chats")));
    disk.delete(chats);
    assert_eq!(ask(&mut desk, &mut user, finish), Heard::Done);
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    desk.watch(&mut user, &[ViewName::Settings]);
    desk.hears(&mut user);
    let settings = user.views.views().settings.as_ref().unwrap();
    assert!(settings.setup_done && settings.setup.is_none());
    assert_eq!(workspace::chats(desk.model()), Some(&place(chats)));
    for path in [main, chats, "/w/notes/jobs", "/w/notes/atlas", "/w/notes/memory"] {
        assert!(disk.thing(path).is_some(), "{path}");
    }
}

#[test]
fn a_non_owned_npm_prefix_is_copy_only() {
    let (mut desk, mut user, disk, click) = checklist(true);
    let prefix = "/home/ada/lib/node_modules";
    disk.mode(prefix, 0o755);
    disk.not_ours(prefix);
    desk.does(looks_anew);
    goes_on(&mut desk);
    desk.hears(&mut user);
    let offer = user.views.views().start.as_ref().unwrap().everywhere[0].install.clone().unwrap();
    assert!(!offer.runs_here && !offer.command.as_str().is_empty());
    assert_eq!(ask(&mut desk, &mut user, click), Heard::Refused(ErrorCode::Stale));
}

#[test]
fn setup_is_offered_only_to_the_local_window() {
    use deckhand_protocol::{command::CommandName, version::OrNew};
    let mut desk = desk();
    for (mut caller, local) in [(desk.window(), true), (desk.browser(), false), (desk.pairs(crate::engine::testing::a_machine()).unwrap(), false)] {
        desk.watch(&mut caller, &[ViewName::Actions]);
        assert_eq!(caller.views.views().actions.as_ref().unwrap().can.contains(&OrNew::Known(CommandName::SetupOpen)), local);
    }
}

#[test]
fn folders_cannot_contain_an_account() {
    let mut desk = desk();
    let mut user = desk.window();
    let disk = desk.there.0.borrow().files.clone();
    disk.folder("/w/root/private");
    disk.link("/w/alias", "/w");
    desk.does(|cx| workspace::holds(cx, [(workspace::Held::Account, place("/w/root/private")), (workspace::Held::Chats, place("/home/ada/Chats"))]));
    for folder in [FolderKind::Main, FolderKind::Atlas, FolderKind::Jobs, FolderKind::Chats] {
        for path in ["/w/root", "/w/alias/root"] {
            let set = FolderSet { folder, path: Some(path.parse().unwrap()), create: Some(false), also: None, finish: None };
            assert_eq!(ask(&mut desk, &mut user, set), Heard::Refused(ErrorCode::NoAccess));
        }
    }
    assert!(disk.thing("/w/root/jobs").is_none());
    assert_eq!(workspace::chats(desk.model()), Some(&place("/home/ada/Chats")));
}

#[test]
fn chats_without_creation_refuse_even_a_dangling_link() {
    let mut desk = desk();
    let mut user = desk.window();
    let disk = desk.there.0.borrow().files.clone();
    disk.folder("/w/private");
    desk.does(|cx| workspace::holds(cx, [(workspace::Held::Account, place("/w/private")), (workspace::Held::Chats, place("/home/ada/Chats"))]));
    disk.link("/w/link", "/w/private/chats");
    let set = FolderSet { folder: FolderKind::Chats, path: Some("/w/link".parse().unwrap()), create: Some(false), also: None, finish: None };
    assert_eq!(ask(&mut desk, &mut user, set), Heard::Refused(ErrorCode::WrongKind));
    assert_eq!(workspace::chats(desk.model()), Some(&place("/home/ada/Chats")));
}

#[test]
fn an_unmanaged_copy_or_unusable_manager_means_copy_only() {
    let (mut desk, mut user, disk, click) = checklist(true);
    for target in ["/nix/store/scripted/bin/scripted", "/w/mise/installs/scripted/1/bin/scripted", "/w/.yarn/bin/scripted", "/odd/scripted", COPY, COPY] {
        disk.delete(BIN);
        put(&disk, target);
        disk.link(BIN, target);
        if target == COPY {
            if disk.thing(NPM).is_some() {
                disk.delete(NPM);
            } else {
                put(&disk, NPM);
                disk.mode("/home/ada/lib/node_modules", 0o555);
            }
        }
        desk.does(looks_anew);
        goes_on(&mut desk);
        desk.hears(&mut user);
        let offer = user.views.views().start.as_ref().unwrap().everywhere[0].install.clone().unwrap();
        assert!(!offer.runs_here && !offer.command.as_str().is_empty(), "{target}");
        let try_anyway = AgentInstall { target: Some(offer.target), command: Some(offer.command), ..click.clone() };
        assert_eq!(ask(&mut desk, &mut user, try_anyway), Heard::Refused(ErrorCode::Stale));
    }
}

#[test]
fn a_placed_maintenance_binary_is_found_without_an_install_record() {
    let facts = Facts { program: "agy", harness: "antigravity", ..*scripted::SILENT.facts() };
    let disk = Disk::default();
    let at = "/home/ada/.local/bin/agy";
    put(&disk, at);
    let places = Places::by(1, "/usr/bin", &place("/home/ada"), |_| None, &facts);
    let mut files = disk.files();
    let found = find::now(&mut files, &places, &facts, &Shell::HasNone);
    assert!(matches!(&found, Sought::There(it) if it.at == place(at)));
    let offer = super::super::install::plan(&mut files, &places, &facts, &found).unwrap();
    let mut desk = desk();
    let shown = desk.tries(|cx| Ok(super::super::install::Offer::new(cx, offer).shown(&cx.see(), &facts.harness.parse().unwrap()))).unwrap();
    assert!(shown.update && !shown.runs_here);
}

#[test]
fn a_skip_is_remembered_and_a_folder_never_takes_over_an_account() {
    use workspace::Held;
    let mut desk = desk();
    let mut user = desk.window();
    desk.watch(&mut user, &[ViewName::Settings]);
    desk.hears(&mut user);
    assert!(user.views.views().settings.as_ref().unwrap().setup.is_some());
    assert_eq!(ask(&mut desk, &mut user, SetupOpen { open: false }), Heard::Done);
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    desk.watch(&mut user, &[ViewName::Settings]);
    desk.hears(&mut user);
    assert!(user.views.views().settings.as_ref().unwrap().setup.is_none());
    assert_eq!(ask(&mut desk, &mut user, SetupOpen { open: true }), Heard::Done);
    assert!(user.views.views().settings.as_ref().unwrap().setup.is_some());
    let account = place("/w/private");
    desk.does(|cx| workspace::holds(cx, [(Held::Account, account.clone())]));
    let disk = desk.there.0.borrow().files.clone();
    disk.folder("/w/private");
    disk.link("/w/alias", "/w/private");
    let main = |at: &str| FolderSet { folder: FolderKind::Main, path: Some(at.parse().unwrap()), create: Some(true), also: None, finish: None };
    assert_eq!(ask(&mut desk, &mut user, main("/w/alias/notes")), Heard::Refused(ErrorCode::NoAccess));
    assert!(disk.thing("/w/private/notes").is_none());
    assert_eq!(ask(&mut desk, &mut user, main("/w/notes")), Heard::Done);
    assert_eq!(workspace::account_roots(desk.model()).collect::<Vec<_>>(), [&account]);
    assert_eq!(workspace::chats(desk.model()), Some(&place("/w/notes/chats")));
}

#[test]
fn the_terminal_refuses_a_late_swap_a_missing_check_or_a_missing_guard() {
    use crate::engine::testing::disk;
    use deckhand_files::program::{self, RunLimits};
    use std::{
        ffi::OsStr,
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt},
    };
    let root = tempfile::tempdir().unwrap();
    let home = root.path().canonicalize().unwrap();
    let bin = home.join("user's bin");
    fs::create_dir(&bin).unwrap();
    let manager = bin.join("npm");
    fs::write(
        &manager,
        "#!/bin/sh\n[ \"$(/usr/bin/readlink \"$(command -v sudo)\")\" = /usr/bin/false ] || exit 9\n[ \"$SUDO_ASKPASS\" = /usr/bin/false ] || exit 10\nprintf '%s\\n' \"$@\" > \"$HOME/ran\"\n",
    )
    .unwrap();
    fs::set_permissions(&manager, fs::Permissions::from_mode(0o755)).unwrap();
    let path = bin.to_str().unwrap();
    let here = place(home.to_str().unwrap());
    let facts = scripted::NAMES.facts();
    let places = Places::by(1, path, &here, |_| None, facts);
    let mut files = disk::real(&home, &Default::default());
    let plan = super::super::install::plan(&mut files, &places, facts, &Sought::NotThere).unwrap().launch(here, facts.program);
    let ran = home.join("ran");
    let run = |script: &str| {
        let args: Vec<_> = plan.spec.args.iter().enumerate().map(|(i, arg)| OsStr::new(if i == 1 { script } else { arg.as_str() })).collect();
        let env = [("HOME", home.as_os_str()), ("PATH", bin.as_os_str()), ("TMPDIR", home.as_os_str())];
        let limits = RunLimits { time: Duration::from_secs(1), grace: Duration::ZERO, output: 4096 };
        let ended = program::look(plan.spec.program.path(), &args, &env, &home, limits, &|| false).unwrap();
        assert_eq!(ended.status.success(), ran.exists(), "{ended:?}");
        ran.exists()
    };
    let script = &plan.spec.args[1];
    if home.metadata().unwrap().uid() == 0 {
        assert!(!run(script));
        return;
    }
    assert!(run(script));
    assert_eq!(fs::read_to_string(&ran).unwrap(), "install\n-g\n@scripts/scripted@latest\n");
    fs::remove_file(&ran).unwrap();
    assert!(!run(&script.replace("/bin/realpath", "/missing/realpath")));
    assert!(!run(&script.replace("/usr/bin/mktemp", "/missing/mktemp")));
    fs::copy(&manager, bin.join("scripted")).unwrap();
    assert!(!run(script));
    fs::rename(bin.join("scripted"), &manager).unwrap();
    assert!(!run(script));
    assert!(!fs::read_dir(&home).unwrap().any(|it| it.unwrap().file_name().to_string_lossy().starts_with("deckhand-install.")));
}
