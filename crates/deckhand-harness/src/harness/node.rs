//! Where programs are that a `PATH` may not name: the folders of installers and of the managers of Node's versions. All of it is read from
//! the disk, and nothing of it is ever run.
//!
//! **A `#!/usr/bin/env node` takes the first Node on its `PATH`.** With another one than it was installed for it can fail, so whoever starts
//! a program from one of these folders puts that folder first: `first_on`.

use deckhand_protocol::error::{ErrorCode, Refusal};

use crate::{
    engine::io::files::{Files, Inside, Kind, Last, Over, Reach},
    launch::{SYSTEMS_PATH, not_now},
    model::place::Place,
};

/// A folder that a variable of the user's can name, or that is always in the same place.
#[derive(Debug, PartialEq)]
pub struct Folder {
    /// With a whole path in this one, or one that begins with `~`, it is there and nowhere else.
    pub var: Option<&'static str>,
    /// From the user's home folder, or whole.
    pub at: &'static [&'static str],
    /// Where in it. Empty: right there.
    pub inside: &'static str,
    pub keeps: Keeps,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeps {
    /// Programs, right in it.
    Programs,
    /// A folder for each version of Node, each with programs of its own.
    Nvm,
    Fnm,
}
const fn programs(var: Option<&'static str>, at: &'static [&'static str], inside: &'static str) -> Folder {
    Folder { var, at, inside, keeps: Keeps::Programs }
}

/// **Always looked in, after the user's `PATH` and the harness's own folders,** and in this order. Many shells load these two only once
/// somebody runs `nvm` or `node`, so until then no `PATH` names what is in them.
pub(super) const VERSIONS: [Folder; 2] = [
    Folder { var: Some("NVM_DIR"), at: &[".nvm"], inside: "", keeps: Keeps::Nvm },
    Folder { var: Some("FNM_DIR"), at: &[".local/share/fnm", "Library/Application Support/fnm"], inside: "", keeps: Keeps::Fnm },
];
/// **What the `PATH` gets if the login shell didn't say one:** those of them that are there, in this order. If it did, that is the user's
/// own order, and what isn't on it they have left out.
pub(super) const USUAL: [Folder; 11] = [
    // Homebrew, on a Mac with Apple's chip, any other, and Linux. (The second has much else that people install, too)
    programs(None, &["/opt/homebrew/bin"], ""),
    programs(None, &["/usr/local/bin"], ""),
    programs(None, &["/home/linuxbrew/.linuxbrew/bin"], ""),
    // installers of single programs
    programs(None, &[".local/bin"], ""),
    // npm, for whoever may not write into its own folder
    programs(None, &[".npm-global/bin"], ""),
    programs(Some("VOLTA_HOME"), &[".volta"], "bin"),
    programs(Some("BUN_INSTALL"), &[".bun"], "bin"),
    programs(Some("PNPM_HOME"), &["Library/pnpm", ".local/share/pnpm"], ""),
    // these two choose the version themselves, by the folder that somebody is in
    programs(Some("MISE_DATA_DIR"), &[".local/share/mise"], "shims"),
    programs(Some("ASDF_DATA_DIR"), &[".asdf"], "shims"),
    // Nix: the user's own, NixOS or nix-darwin, and everybody's
    programs(None, &[".nix-profile/bin", "/run/current-system/sw/bin", "/nix/var/nix/profiles/default/bin"], ""),
];

impl Folder {
    /// `has`: what the user has under a name. Only a whole path counts: any other is somewhere else for each program.
    pub(super) fn places<'a>(&self, home: &Place, has: impl Fn(&str) -> Option<&'a str>) -> Vec<Place> {
        let said = self.var.and_then(has).filter(|said| !said.is_empty()).and_then(|said| match said.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => home.inside(rest),
            _ => Place::new(said).ok(),
        });
        let all = said.map_or_else(|| self.at.iter().filter_map(|at| if at.starts_with('/') { Place::new(at).ok() } else { home.inside(at) }).collect(), |said| vec![said]);
        all.into_iter().filter_map(|at| at.inside(self.inside)).collect()
    }
}
impl Keeps {
    /// The folders with programs, the one that the user chose first. An error beside them: something couldn't be looked at, so there may
    /// be more.
    pub(super) fn folders(self, files: &mut dyn Files, root: &Place) -> (Vec<Place>, Result<(), Refusal>) {
        let (versions, chosen, bin) = match self {
            Self::Programs => return (vec![root.clone()], Ok(())),
            Self::Nvm => ("versions/node", None, "bin"),
            Self::Fnm => ("node-versions", at_folder(files, root.inside("aliases/default")), "installation/bin"),
        };
        // (a path has a most that it can be)
        let Some(versions) = root.inside(versions) else { return (vec![], Ok(())) };
        let (mut all, whole) = versions_in(files, &versions);
        // (which one is the newest isn't said by the order of their names)
        all.sort_by(|a, b| b.cmp(a));
        if let (Self::Nvm, Some(wants)) = (self, nvms_default(files, root)) {
            // (the others keep their order)
            let first = all.iter().position(|(version, _)| version.starts_with(&wants));
            first.into_iter().for_each(|first| all[..=first].rotate_right(1));
        }
        let mut found: Vec<_> = all.iter().filter_map(|(_, name)| versions.inside(&format!("{name}/{bin}"))).collect();
        if let Some(chosen) = chosen.and_then(|chosen| chosen.inside("bin")) {
            found.retain(|it| *it != chosen);
            found.insert(0, chosen);
        }
        (found, whole)
    }
}
/// A folder, whatever link leads to it.
fn at_folder(files: &mut dyn Files, at: Option<Place>) -> Option<Place> {
    let found = files.at(&at?, Last::Followed).ok()?;
    found.is.is_some_and(|it| it.kind == Kind::Folder).then_some(found.real)
}
/// Its numbers, and what its folder is called.
type Version = (Vec<u32>, String);
/// Each folder that is called like a version of Node.
fn versions_in(files: &mut dyn Files, folder: &Place) -> (Vec<Version>, Result<(), Refusal>) {
    let list = match files.list(folder, &Reach { entries: VERSIONS_MOST, depth: 0, enters: &|_| false }) {
        Ok(list) => list,
        Err(why) if is_nothing(&why) => return (vec![], Ok(())),
        Err(why) => return (vec![], Err(why)),
    };
    let named = list.entries.iter().filter_map(|it| it.way.text().and_then(|name| Some((numbers(name).filter(|all| all.len() == 3)?, name.into())))).collect();
    (named, if list.inside == Inside::All { Ok(()) } else { Err(not_now(&format!("Not all of {} could be read.", folder.name()))) })
}
const VERSIONS_MOST: usize = 1000;
/// `v22.3.0` or `22`: its numbers.
fn numbers(version: &str) -> Option<Vec<u32>> {
    version.strip_prefix('v').unwrap_or(version).split('.').map(|part| part.parse().ok().filter(|_| part.bytes().all(|it| it.is_ascii_digit()))).collect()
}
/// How the version begins that nvm takes by itself: a file names it, or another name for it, like `lts/*`. Empty: the newest. `None`:
/// nothing is said, or nvm isn't to be used.
fn nvms_default(files: &mut dyn Files, root: &Place) -> Option<Vec<u32>> {
    let mut name = String::from("default");
    for _ in 0..=ALIASES_MOST {
        let file = files.read(&root.inside(&format!("alias/{name}"))?, 256, Over::Refuse).ok()?;
        name = str::from_utf8(&file.bytes).ok()?.trim().into();
        match &*name {
            "node" | "stable" => return Some(vec![]),
            "system" | "" => return None,
            _ => {}
        }
        if let Some(numbers) = numbers(&name) {
            return Some(numbers);
        }
    }
    None
}
/// (`lts/*` is `lts/iron`, and that `v20.18.0`. Two can name each other)
const ALIASES_MOST: usize = 4;

/// Whether that says that nothing is there. (Something else can be where a folder should be.)
pub(super) fn is_nothing(why: &Refusal) -> bool {
    matches!(why.code(), ErrorCode::NotFound | ErrorCode::WrongKind)
}
/// This `PATH` with the program's own folder before all others, so that it gets the Node that is beside it, and whoever starts it by its
/// name from inside gets the same one. (An empty one stands for the system's own programs, and they stay on it.)
pub(super) fn first_on(path: &str, program: &Place) -> Option<String> {
    let (folder, path) = (String::from(program.folder()?), if path.is_empty() { SYSTEMS_PATH } else { path });
    // (such a folder can't be on one)
    (!folder.contains(':') && path.split(':').next() != Some(&folder)).then(|| format!("{folder}:{path}"))
}
