//! Where a program is found and which release it is said to be, by made-up disks; and what is known of it while nobody can tell.

use std::{cell::RefCell, rc::Rc};

use deckhand_protocol::{activity::Exit, view::StartState};

use super::{
    super::{find, manifest, node},
    login::{a_core, a_user, began, goes_on, prints},
    *,
};
use crate::launch::Looked;

const NVM: &str = "/home/ada/.nvm";
const FNM: &str = "/home/ada/.local/share/fnm";
const RAN: &str = "#!/usr/bin/env node\n";

fn puts(disk: &Disk, path: &str, text: &str) {
    disk.put(path, text);
    disk.mode(path, 0o755);
}
fn places(path: &str, has: &'static [(&str, &str)]) -> Places {
    let has = |name: &str| has.iter().find(|(it, _)| *it == name).map(|(_, is)| *is);
    Places::by(1, path, &place("/home/ada"), has, scripted::NAMES.facts())
}
/// Where it is, or how sure it is that it isn't there.
fn by(disk: &Disk, path: &str, has: &'static [(&str, &str)], shell: &Shell) -> String {
    match find::now(&mut disk.files(), &places(path, has), scripted::NAMES.facts(), shell) {
        Sought::There(program) => program.at.into(),
        Sought::NotThere => "nowhere".into(),
        Sought::Unsure(why) => format!("{:?}", why.code()),
    }
}

/// The whole order: whichever comes first is taken away, and the next one is found.
#[test]
fn each_place_has_its_turn() {
    let disk = Disk::default();
    let has: &'static [(&str, &str)] = &[("SCRIPTED_DIR", "/opt/ada"), ("NVM_DIR", "/opt/nvm"), ("FNM_DIR", "~/fnm")];
    let shell = Shell::Has(place("/odd/scripted"));
    let order = [
        "/first/scripted",
        "/usr/bin/scripted",
        "/opt/ada/bin/scripted",
        "/home/ada/.scripted/bin/scripted",
        "/home/ada/.local/bin/scripted",
        "/opt/nvm/versions/node/v20.1.0/bin/scripted",
        "/home/ada/fnm/node-versions/v18.0.0/installation/bin/scripted",
        "/odd/scripted",
    ];
    order.iter().for_each(|at| puts(&disk, at, RAN));
    // (these are nowhere on the list: a variable's folder is there and nowhere else, and what isn't whole is another one for each program)
    let fnms = "/home/ada/.local/share/fnm/node-versions/v18.0.0/installation/bin/scripted";
    ["/bin/scripted", fnms, "/w/rel/scripted"].iter().for_each(|at| puts(&disk, at, RAN));
    for at in order {
        assert_eq!(by(&disk, "/first:rel::/usr/bin", has, &shell), at);
        disk.delete(at);
    }
    assert_eq!(by(&disk, "/first:rel::/usr/bin", has, &shell), "nowhere");
    disk.delete(fnms);
    assert_eq!(by(&disk, "/first", &[("NVM_DIR", "rel/.nvm")], &Shell::Unclear), "Busy", "the shell hasn't said yet that it has none");
}

/// v1's `nvm_lazy_found_on_disk`.
#[test]
fn nvm_is_read_from_the_disk() {
    let disk = Disk::default();
    let at = |version: &str| format!("{NVM}/versions/node/{version}/bin/scripted");
    ["v9.9.9", "v20.1.0", "v20.11.0", "v22.3.0"].iter().for_each(|version| puts(&disk, &at(version), RAN));
    ["v24.0.0", "not-a-version", "v23"].iter().for_each(|version| disk.folder(format!("{NVM}/versions/node/{version}/bin")));
    let is = |default: &str, should: &str| {
        disk.put(format!("{NVM}/alias/default"), default);
        assert_eq!(by(&disk, "/usr/bin", &[], &Shell::HasNone), at(should), "{default}");
    };
    assert_eq!(by(&disk, "/usr/bin", &[], &Shell::HasNone), at("v22.3.0"), "the newest that has it");
    disk.put(format!("{NVM}/alias/lts/*"), "lts/iron\n");
    disk.put(format!("{NVM}/alias/lts/iron"), "v20.1.0\n");
    disk.put(format!("{NVM}/alias/round"), "default");
    for (default, should) in [
        ("20\n", "v20.11.0"),
        ("v20.1", "v20.1.0"),
        ("9", "v9.9.9"),
        ("lts/*", "v20.1.0"),
        ("node", "v22.3.0"),
        ("system", "v22.3.0"),
        ("24", "v22.3.0"),
        ("round", "v22.3.0"),
        ("../../x", "v22.3.0"),
        ("", "v22.3.0"),
    ] {
        is(default, should);
    }
    disk.mode(format!("{NVM}/versions/node"), 0);
    assert_eq!(by(&disk, "/usr/bin", &[], &Shell::HasNone), "Busy", "nobody may look into it");
}

/// v1's `fnm_multishell_resolved`: the folder that fnm makes for a shell goes with it, so what is found is where that leads.
#[test]
fn fnms_folder_of_one_shell_isnt_what_is_kept() {
    let disk = Disk::default();
    let installation = |version: &str| format!("{FNM}/node-versions/{version}/installation");
    ["v20.0.0", "v22.0.0"].iter().for_each(|version| puts(&disk, &format!("{}/bin/scripted", installation(version)), RAN));
    assert_eq!(by(&disk, "/usr/bin", &[], &Shell::HasNone), format!("{}/bin/scripted", installation("v22.0.0")));
    disk.folder(format!("{FNM}/aliases"));
    disk.link(format!("{FNM}/aliases/default"), installation("v20.0.0"));
    assert_eq!(by(&disk, "/usr/bin", &[], &Shell::HasNone), format!("{}/bin/scripted", installation("v20.0.0")));
    disk.folder("/run/fnm_multishells");
    disk.link("/run/fnm_multishells/12_34", installation("v22.0.0"));
    assert_eq!(by(&disk, "/run/fnm_multishells/12_34/bin", &[], &Shell::HasNone), format!("{}/bin/scripted", installation("v22.0.0")));
}

/// Whoever installs it, and how its release is known then. Nothing of it is run: there is nobody here who could.
#[test]
fn a_release_is_read_from_where_it_is() {
    const NPM: &str = "@scripts/scripted";
    let package = |version: &str| format!(r#"{{"name":"{NPM}","version":"{version}","bin":{{}}}}"#);
    let disk = Disk::default();
    let is = |at: &str| {
        let real: String = Place::new(disk.real(at).unwrap().to_str().unwrap()).unwrap().into();
        manifest::release(&mut disk.files(), scripted::NAMES.facts().installs, &place(&real)).map(|it| format!("{}.{}.{}", it.major, it.minor, it.patch))
    };
    for (at, should) in [
        ("/home/ada/.local/share/scripted/versions/2.1.300", Some("2.1.300")),
        ("/opt/homebrew/Caskroom/scripted/0.163.0/scripted-aarch64", Some("0.163.0")),
        ("/opt/homebrew/Caskroom/scripted@latest/2.1.301/scripted", Some("2.1.301")),
        ("/opt/homebrew/Cellar/scripted/1.0.119_1/bin/scripted", Some("1.0.119")),
        ("/nix/store/0c1-scripted-1.4.0/bin/scripted", Some("1.4.0")),
        ("/home/ada/.local/share/mise/installs/scripted/1.5.0/bin/scripted", Some("1.5.0")),
        ("/home/ada/.local/share/mise/installs/npm-scripts-scripted/1.6.0-beta.1/bin/scripted", Some("1.6.0")),
        ("/home/ada/.asdf/installs/scripted/1.7.0/bin/scripted", Some("1.7.0")),
        // another program's, or nobody's
        ("/opt/homebrew/Cellar/node/22.1.0/bin/scripted", None),
        ("/nix/store/0c1-scripted-extras-1.4.0/bin/scripted", None),
        ("/home/ada/.local/share/mise/installs/node/22.1.0/bin/scripted", None),
        ("/home/ada/bin/scripted", None),
    ] {
        puts(&disk, at, "\x7fELF");
        assert_eq!(is(at).as_deref(), should, "{at}");
    }

    // npm, Bun and pnpm lead into the package; somebody's own `package.json` above it says nothing
    let folder = format!("/usr/lib/node_modules/{NPM}");
    puts(&disk, &format!("{folder}/dist/cli.js"), RAN);
    disk.put(format!("{folder}/dist/package.json"), r#"{"name":"inner","version":"9.9.9"}"#);
    disk.folder("/n/bin");
    disk.link("/n/bin/scripted", format!("{folder}/dist/cli.js"));
    assert_eq!(is("/n/bin/scripted"), None);
    disk.put(format!("{folder}/package.json"), package("3.2.1"));
    assert_eq!(is("/n/bin/scripted").as_deref(), Some("3.2.1"));
    disk.put(format!("{folder}/package.json"), "{");
    assert_eq!(is("/n/bin/scripted"), None);

    // v1's `volta_shim_versions`
    let volta = "/home/ada/.volta";
    puts(&disk, &format!("{volta}/bin/volta-shim"), "\x7fELF");
    disk.link(format!("{volta}/bin/scripted"), format!("{volta}/bin/volta-shim"));
    assert_eq!(is(&format!("{volta}/bin/scripted")), None);
    disk.put(format!("{volta}/tools/image/packages/{NPM}/lib/node_modules/{NPM}/package.json"), package("0.170.0"));
    assert_eq!(is(&format!("{volta}/bin/scripted")).as_deref(), Some("0.170.0"));

    // a script that names the package
    let pnpm = "/home/ada/.local/share/pnpm";
    disk.put(format!("{pnpm}/global/5/node_modules/{NPM}/package.json"), package("4.0.1"));
    for (line, should) in [
        (format!("exec node \"$basedir/global/5/node_modules/{NPM}/bin/it.js\" \"$@\""), Some("4.0.1")),
        (format!("exec node {pnpm}/global/5/node_modules/{NPM}/bin/it.js"), Some("4.0.1")),
        (format!("exec node \"$basedir/global/5/node_modules/{NPM}-extras/it.js\""), None),
    ] {
        puts(&disk, &format!("{pnpm}/scripted"), &format!("#!/bin/sh\n{line}\n"));
        assert_eq!(is(&format!("{pnpm}/scripted")).as_deref(), should, "{line}");
    }
}

/// v1's `tab_cmd_names_the_checked_binary`: it is started from where it was looked at, with the Node beside it.
#[test]
fn a_program_is_started_with_the_node_beside_it() {
    let first = |path: &str, at: &str| node::first_on(path, &place(at));
    assert_eq!(first("/usr/bin:/bin", "/n/bin/scripted").as_deref(), Some("/n/bin:/usr/bin:/bin"));
    assert_eq!(first("/usr/bin:/n/bin", "/n/bin/scripted").as_deref(), Some("/n/bin:/usr/bin:/n/bin"), "another Node before it doesn't count");
    assert_eq!((first("/n/bin:/bin", "/n/bin/scripted"), first("/bin", "/a:b/scripted")), (None, None));
    assert_eq!(first("", "/n/bin/scripted").as_deref(), Some("/n/bin"));

    let mut desk = desk();
    let it = wish(1, Talk::New);
    let mut saw = saw(2, &it);
    saw.looked = desk.tries(|cx| looks(cx, &it)).unwrap();
    let Sought::There(program) = &mut saw.program else { panic!() };
    program.at = place("/home/ada/.nvm/versions/node/v20.1.0/bin/scripted");
    let child = starts_as(&mut desk, &it, &saw).unwrap().child;
    begins(&mut desk, child);
    let is = last(&desk);
    assert_eq!(is.argv[0], "/home/ada/.nvm/versions/node/v20.1.0/bin/scripted");
    let paths: Vec<_> = is.env.iter().filter(|it| it.starts_with("PATH=")).collect();
    assert!(matches!(&paths[..], [path] if path.starts_with("PATH=/home/ada/.nvm/versions/node/v20.1.0/bin:")), "{paths:?}");
}

// ---- what is known

type Says = Rc<RefCell<Result<Looked, Refusal>>>;
/// A core whose user's shell says this when it is asked for a program.
fn knows_of(shell: &'static str, says: Result<Looked, Refusal>) -> (Desk, Says, login::Asked) {
    let says = Rc::new(RefCell::new(says));
    let now = says.clone();
    let (desk, asked) =
        a_core(
            &began(shell),
            move |launch| if launch.argv.last().is_some_and(|last| last.starts_with("command -v")) { now.borrow().clone() } else { Ok(prints(&[("PATH", "/home/ada/bin:/usr/bin")])) },
        );
    (desk, says, asked)
}
fn is_for_it(launch: &Launch) -> bool {
    launch.argv.last().is_some_and(|last| last == "command -v scripted || exit 1")
}
fn says(exit: Exit, out: &str) -> Result<Looked, Refusal> {
    Ok(Looked { exit, out: out.into(), err: b"noise".into() })
}
fn known(desk: &Desk) -> Option<(Option<String>, Wall)> {
    installed(desk.model(), &"scripted".parse().unwrap()).map(|it| (it.program.map(|program| program.at.clone().into()), it.at))
}
fn looks_for_it(desk: &mut Desk) {
    desk.does(looks_anew);
    goes_on(desk);
}
fn times(asked: &login::Asked) -> usize {
    asked.borrow().iter().filter(|launch| is_for_it(launch)).count()
}

/// Only a path and `command -v`'s own no are answers.
#[test]
fn what_the_shell_says_of_a_program_is_a_path_or_a_no() {
    let nowhere = Some(None);
    let odd = Some(Some("/odd/scripted".to_string()));
    let slow = || Err(Refusal::new(ErrorCode::Timeout, "It took too long."));
    for (n, (said, should)) in [
        (says(Exit::Code(0), "Welcome!\n/odd/scripted\nbye\n"), odd.clone()),
        (says(Exit::Code(1), "Welcome!\n"), nowhere.clone()),
        // (a path at which nothing is: it was looked at)
        (says(Exit::Code(0), "/gone/scripted\n"), nowhere),
        (says(Exit::Code(0), "alias scripted=odd\n"), None),
        (says(Exit::Code(127), ""), None),
        (says(Exit::Signal(1), ""), None),
        (slow(), None),
    ]
    .into_iter()
    .enumerate()
    {
        let (mut desk, _, asked) = knows_of("/bin/zsh", said.clone());
        puts(&desk.there.0.borrow().files.clone(), "/odd/scripted", RAN);
        goes_on(&mut desk);
        assert_eq!(known(&desk).map(|(at, _)| at), should, "answer {n}");
        assert_eq!(times(&asked), 1);
        let asked = asked.borrow().iter().find(|launch| is_for_it(launch)).unwrap().clone();
        assert_eq!(asked.argv, ["/bin/zsh", "-l", "-c", "command -v scripted || exit 1"]);
        assert!(asked.env.iter().any(|it| it.starts_with("PATH=/home/ada/bin:/usr/bin")));
    }
    // One with a language of its own isn't asked, and one that is found on the disk needs nobody.
    for shell in ["/usr/bin/fish", "/opt/homebrew/bin/nu", "/bin/tcsh", "/usr/bin/pwsh", "/x/fish-3.7"] {
        let (mut desk, _, asked) = knows_of(shell, slow());
        goes_on(&mut desk);
        assert_eq!((known(&desk).map(|(at, _)| at), times(&asked)), (Some(None), 0), "{shell}");
    }
    let (mut desk, _, asked) = knows_of("/bin/zsh", slow());
    puts(&desk.there.0.borrow().files.clone(), "/usr/bin/scripted", RAN);
    goes_on(&mut desk);
    assert_eq!((known(&desk).unwrap().0.as_deref(), times(&asked)), (Some("/usr/bin/scripted"), 0));
}

/// What was certain stays with its time while nobody can tell, and the next try comes after 15 s, then 30 s, and at most 5 minutes.
#[test]
fn whoever_couldnt_look_everywhere_tries_again_and_forgets_nothing() {
    let slow = || Err(Refusal::new(ErrorCode::Timeout, "It took too long."));
    let (mut desk, now, asked) = knows_of("/bin/zsh", slow());
    let disk = desk.there.0.borrow().files.clone();
    puts(&disk, "/usr/bin/scripted", RAN);
    goes_on(&mut desk);
    let was = known(&desk);
    assert_eq!(was.as_ref().unwrap().0.as_deref(), Some("/usr/bin/scripted"));
    disk.delete("/usr/bin/scripted");
    desk.later(Duration::from_secs(60));
    looks_for_it(&mut desk);
    assert_eq!((known(&desk), times(&asked)), (was.clone(), 1));
    for (n, wait) in [15, 30, 60, 120, 240, 300, 300].into_iter().enumerate() {
        desk.later(Duration::from_secs(wait) - Duration::from_millis(1));
        assert!(!desk.is_at_work("OnDisk"), "before {wait} s");
        desk.later(Duration::from_millis(1));
        goes_on(&mut desk);
        assert_eq!((known(&desk), times(&asked)), (was.clone(), n + 2), "after {wait} s");
    }
    // Who asks for it anew begins with 15 s again, and an answer ends it.
    looks_for_it(&mut desk);
    *now.borrow_mut() = says(Exit::Code(1), "");
    desk.later(Duration::from_secs(15));
    goes_on(&mut desk);
    let (at, when) = known(&desk).unwrap();
    assert!(at.is_none() && when > was.unwrap().1);
    let before = times(&asked);
    desk.later(Duration::from_secs(3600));
    assert_eq!((desk.there.0.borrow().jobs.len(), times(&asked)), (0, before), "nobody looks again by themself");
}

/// Somebody installs it while it is looked for: what the earlier one says then is older than that, and counts no more.
#[test]
fn a_late_answer_of_an_earlier_look_says_nothing() {
    let (mut desk, _, _) = knows_of("/bin/zsh", says(Exit::Code(1), ""));
    goes_on(&mut desk);
    assert_eq!(known(&desk).unwrap().0, None);
    let slots = |desk: &Desk| desk.there.0.borrow().jobs.iter().filter(|(_, job)| format!("{job:?}").contains("scripted")).map(|(slot, _)| *slot).collect::<Vec<_>>();
    desk.does(looks_anew);
    let old = slots(&desk);
    let disk = desk.there.0.borrow().files.clone();
    puts(&disk, "/home/ada/bin/scripted", RAN);
    desk.does(looks_anew);
    let new: Vec<_> = slots(&desk).into_iter().filter(|slot| !old.contains(slot)).collect();
    assert!(!old.is_empty() && !new.is_empty());
    new.into_iter().for_each(|slot| assert!(desk.works_in(slot, false)));
    assert_eq!(known(&desk).unwrap().0.as_deref(), Some("/home/ada/bin/scripted"));
    disk.delete("/home/ada/bin/scripted");
    old.into_iter().for_each(|slot| assert!(desk.works_in(slot, false)));
    goes_on(&mut desk);
    assert_eq!(known(&desk).unwrap().0.as_deref(), Some("/home/ada/bin/scripted"));
}

/// What whoever wants to start one is shown.
#[test]
fn the_view_says_how_it_stands_with_each() {
    let (mut desk, _, _) = knows_of("/bin/zsh", says(Exit::Code(1), ""));
    let mut user = a_user(&mut desk);
    let mut shows = |desk: &mut Desk| {
        desk.hears(&mut user);
        let start = user.views.views().start.clone().unwrap();
        let row = start.everywhere.iter().find(|row| row.harness.as_str() == "scripted").unwrap().clone();
        (row.state, row.needs.map(|needs| needs.as_str().to_string()))
    };
    assert_eq!(shows(&mut desk), (StartState::Looking, None));
    goes_on(&mut desk);
    assert_eq!(shows(&mut desk), (StartState::Missing, None));
    let disk = desk.there.0.borrow().files.clone();
    disk.folder("/home/ada/bin");
    for (release, state) in [("0.9.0", StartState::TooOld), ("2.0.0", StartState::Ready)] {
        let at = format!("/home/ada/.local/share/scripted/versions/{release}");
        puts(&disk, &at, RAN);
        if state == StartState::Ready {
            disk.delete("/home/ada/bin/scripted");
        }
        disk.link("/home/ada/bin/scripted", &at);
        looks_for_it(&mut desk);
        let (is, needs) = shows(&mut desk);
        assert_eq!((is, needs.is_some()), (state, state == StartState::TooOld), "{release}: {needs:?}");
    }
}
