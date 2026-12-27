//! Which release a program is, by where it is and by what its package says of itself. **It is never asked:** a coding agent that is run to
//! hear its version can write into the user's folders, sign in, or update itself.

use deckhand_protocol::{json, limits, version::Release};
use serde::Deserialize;

use super::node::Folder;
use crate::{
    engine::io::files::{Files, Kind, Last, Over},
    model::place::Place,
};

/// How a harness gets onto a machine.
#[derive(Debug, PartialEq)]
pub struct Installs {
    /// Where its own installer puts it, beside the user's `PATH`.
    pub folders: &'static [Folder],
    /// Its package at npm.
    pub npm: Option<&'static str>,
    /// What Homebrew, Nix, mise and asdf call it. (Homebrew can have two, as `claude-code` and `claude-code@latest`.)
    pub called: &'static [&'static str],
    /// Its own installer keeps each release in a folder or a file of that name, right behind this.
    pub versions: Option<&'static str>,
}

/// `at`: the program itself, with no link on the way. `None`: nothing here says it.
pub(super) fn release(files: &mut dyn Files, installs: &Installs, at: &Place) -> Option<Release> {
    let path = at.path().to_str().expect("a place is text");
    if let Some(release) = by_path(installs, path) {
        return Some(release);
    }
    let npm = installs.npm?;
    let packages = [of_volta(at, npm), of_script(files, at, npm)].into_iter().flatten().chain(above(at));
    packages.filter_map(|folder| folder.inside("package.json")).find_map(|file| of_package(files, &file, npm))
}
/// Each line: who installs it, and how the path has its release then.
fn by_path(installs: &Installs, path: &str) -> Option<Release> {
    // the harness's own: `…/claude/versions/2.1.300`
    let own = installs.versions.and_then(|before| as_release(after(path, before)?));
    // Homebrew: `…/Caskroom/claude-code/2.1.300/claude`
    let brew = || ["/Caskroom/", "/Cellar/"].iter().flat_map(|of| installs.called.iter().map(move |name| format!("{of}{name}/"))).find_map(|before| as_release(after(path, &before)?));
    // Nix: `/nix/store/<hash>-claude-code-2.1.300/bin/claude`
    let nix = || {
        let (_, name) = after(path, "/nix/store/")?.split('/').next()?.split_once('-')?;
        installs.called.iter().find_map(|called| as_release(name.strip_prefix(called)?.strip_prefix('-')?))
    };
    // mise and asdf: `…/mise/installs/claude-code/2.1.300/bin/claude`, and `npm-anthropic-ai-claude-code` for one from npm
    let by_folder = || {
        ["/mise/installs/", "/.asdf/installs/"].iter().find_map(|before| {
            let (tool, rest) = after(path, before)?.split_once('/')?;
            as_release(rest).filter(|_| installs.called.iter().any(|called| tool == *called || tool.strip_suffix(called).is_some_and(|before| before.ends_with('-'))))
        })
    };
    own.or_else(brew).or_else(nix).or_else(by_folder)
}
fn after<'a>(path: &'a str, before: &str) -> Option<&'a str> {
    path.rsplit_once(before).map(|(_, rest)| rest)
}
/// What this begins with: `2.1.300/bin`, `0.163.0-aarch64-apple-darwin`, `1.0.119_1`. (What is said of a trial release behind its numbers
/// doesn't count: it is taken for the release that it is to become.)
pub(super) fn as_release(text: &str) -> Option<Release> {
    let end = text.find(|it: char| !it.is_ascii_digit() && it != '.').unwrap_or(text.len());
    Release::parse(&text[..end])
}

#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
}
/// (A `package.json` above a program can be anybody's, as one in the user's home folder.)
fn of_package(files: &mut dyn Files, file: &Place, npm: &str) -> Option<Release> {
    let read = files.read(file, PACKAGE_MOST, Over::Refuse).ok()?;
    let package: Package = json::read(&read.bytes, limits::JSON).ok()?;
    (package.name == npm).then(|| as_release(&package.version))?
}
const PACKAGE_MOST: usize = 1 << 20;
/// The folders above it: npm's, Bun's and pnpm's links lead into the package.
fn above(at: &Place) -> impl Iterator<Item = Place> {
    std::iter::successors(at.folder(), Place::folder).take(8)
}
/// Volta has one program for all: `~/.volta/bin/claude` leads to `volta-shim`, and the package is elsewhere.
fn of_volta(at: &Place, npm: &str) -> Vec<Place> {
    let volta = Some(at).filter(|at| at.name() == "volta-shim").and_then(|at| at.folder()?.folder());
    let ways = ["lib/node_modules", "node_modules"].map(|way| format!("tools/image/packages/{npm}/{way}/{npm}"));
    volta.map_or(vec![], |volta| ways.iter().filter_map(|way| volta.inside(way)).collect())
}
/// pnpm and Nix put a small script in its place, which names the package: `"$basedir/global/5/node_modules/@openai/codex/bin/codex.js"`.
fn of_script(files: &mut dyn Files, at: &Place, npm: &str) -> Vec<Place> {
    // (a larger one is no such script, and its start isn't read)
    let is_small = files.at(at, Last::Itself).is_ok_and(|found| found.is.is_some_and(|it| it.kind == Kind::File && it.size <= SCRIPT_MOST as u64));
    let Some(read) = is_small.then(|| files.read(at, SCRIPT_MOST, Over::Refuse).ok()).flatten() else { return vec![] };
    let Some(text) = str::from_utf8(&read.bytes).ok().filter(|text| text.starts_with("#!")) else { return vec![] };
    let package = format!("node_modules/{npm}");
    let ends = text.match_indices(&package).map(|(from, _)| from + package.len());
    // (another package's name can go on there)
    let ends = ends.filter(|end| text[*end..].starts_with(['/', '"', '\'', ' ', '\n']));
    let paths = ends.map(|end| text[..end].rsplit(['"', '\'', ' ', '\t', '\n', '=', ':', '(', '`']).next().expect("there is always one"));
    paths.filter_map(|path| path.strip_prefix("$basedir/").map_or_else(|| Place::new(path).ok(), |path| at.folder()?.inside(path))).collect()
}
const SCRIPT_MOST: usize = 64 << 10;
