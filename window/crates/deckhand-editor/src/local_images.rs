//! The images a Markdown preview shows: files of this machine only, never a credential or a secret
//! (src/markdown_view.odin's md_embed, src/fsio/cred.odin), read and decoded one at a time on a
//! worker, and no more of them held than a preview is worth.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use gpui_kit::{App, Context, EntityId, ImageCacheError, RenderImage, SvgRenderer, Task, Window};

use crate::image_decode::{Caps, image_format, still};
use crate::image_view::FILE_MAX;

/// Distinct images per document (MD_EMBEDS_MAX).
pub const IMAGES_MAX: usize = 256;
/// Decoded bytes held per document (MD_EMBED_PIXELS_MAX, 4 bytes each).
pub const HELD_BYTES_MAX: usize = 24_000_000 * 4;
/// A larger image shows its alt text (MD_EMBED_SOURCE_PIXELS_MAX).
const SOURCE_PIXELS_MAX: u64 = 50_000_000;
/// The text column's widest, at two pixels a point: no image is shown larger.
const WIDTH_MAX: u32 = 1720;

// ---- what may be read ----

/// The home folder, and the coding agents' folders as they are set: what [`refused`] goes by.
#[derive(Clone, Debug, Default)]
pub struct Places {
    home: PathBuf,
    /// Each agent's folder, and the folders in it that are the user's own.
    agents: Vec<(PathBuf, &'static [&'static str])>,
}

/// pi's folders that are the user's own; secrets in them are looked for all the same.
const PI_OWN: &[&str] = &["extensions", "prompts", "skills", "themes"];
const CLAUDE_OWN: &[&str] = &["agents", "skills", "commands", "output-styles", "rules", "hooks", "themes", "workflows"];
const AGY_OWN: &[&str] = &["config/skills", "antigravity-cli/skills"];

impl Places {
    pub fn of_this_user() -> Self {
        Self::said_by(|name| std::env::var(name).ok())
    }

    fn said_by(env: impl Fn(&str) -> Option<String>) -> Self {
        let whole = |name: &str| env(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let home = whole("HOME").unwrap_or_default();
        let set = |name: &str| if name == "PI_CODING_AGENT_DIR" { Some(deckhand_find::pi_dir(&home, env(name).as_deref())) } else { whole(name) };
        let mut places = Self::under(&home);
        for (name, like) in [("PI_CODING_AGENT_DIR", 0), ("CLAUDE_CONFIG_DIR", 1), ("CODEX_HOME", 2), ("COPILOT_HOME", 3)] {
            if let Some(dir) = set(name).filter(|dir| !places.home.starts_with(dir)) {
                places.agents.push((dir, places.agents[like].1));
            }
        }
        places
    }

    /// Those of a home folder where nothing is set.
    pub fn under(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let agents = [(".pi/agent", PI_OWN), (".claude", CLAUDE_OWN), (".codex", &["prompts", "skills", "rules", "hooks"]), (".copilot", &["instructions", "skills", "agents"]), (".gemini", AGY_OWN)];
        Self { agents: agents.map(|(dir, own)| (home.join(dir), own)).into(), home }
    }
}

/// `path` is a secret or in a place of secrets, by its name or by where it is. In any case: a
/// volume may ignore it.
pub fn refused(path: &Path, places: &Places) -> bool {
    const FOLDERS: [&str; 7] = ["/.ssh/", "/.aws/", "/.gnupg/", "/.kube/", "/.docker/", "/.config/gh/", "/library/keychains/"];
    const FILES: [&str; 9] = [".env", ".envrc", ".netrc", ".npmrc", ".pypirc", ".htpasswd", ".git-credentials", ".pgpass", ".credentials.json"];
    const STARTS: [&str; 6] = [".env.", "id_rsa", "id_dsa", "id_ecdsa", "id_ed25519", ".claude.json"];
    const ENDS: [&str; 8] = [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".keychain", ".keychain-db"];
    // a folder that holds one of these is an agent's, wherever it is (claude_dir_marked, AGY_GUARD_MARKS)
    const CLAUDE_MARKS: &[&str] = &[".credentials.json", ".claude.json"];
    const AGY_MARKS: &[&str] = &["antigravity-acp/acp_token.json", "antigravity-acp/installation_id", "antigravity-cli/installation_id", "antigravity/installation_id"];

    let lower = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
    let whole = lower(path);
    let name = whole.rsplit('/').next().unwrap_or_default();
    if FOLDERS.iter().any(|f| whole.contains(f)) || FILES.contains(&name) || STARTS.iter().any(|s| name.starts_with(s)) || ENDS.iter().any(|e| name.ends_with(e)) {
        return true;
    }
    let state = |dir: &Path, own: &[&str]| {
        let inside = whole.strip_prefix(&lower(dir)).and_then(|rest| rest.strip_prefix('/'));
        inside.is_some_and(|rest| !own.iter().any(|own| rest.strip_prefix(own).is_some_and(|r| r.starts_with('/'))) || own == PI_OWN && names_a_secret(rest))
    };
    let real = |dir: &Path| dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    if places.agents.iter().any(|(dir, own)| state(dir, own) || state(&real(dir), own)) {
        return true;
    }
    let homes = [places.home.clone(), real(&places.home)];
    let mut folders = path.ancestors().skip(1).take_while(|dir| !homes.iter().any(|home| home.starts_with(dir)));
    folders.any(|dir| [(CLAUDE_MARKS, CLAUDE_OWN), (AGY_MARKS, AGY_OWN)].iter().any(|(marks, own)| marks.iter().any(|mark| dir.join(mark).is_file()) && state(dir, own)))
}

/// A folder in `path` (lower case, inside pi's folder) is named for secrets, or its file looks like
/// one: secret_folder and secret_looking_name, as cred_match_path has them for pi.
fn names_a_secret(path: &str) -> bool {
    const FOLDERS: [&str; 16] =
        ["credential", "credentials", "secret", "secrets", "token", "tokens", ".secret", ".secrets", ".ssh", ".gnupg", ".aws", ".azure", ".docker", ".kube", ".git", ".password-store"];
    const DOTFILES: [&str; 9] = [".npmrc", ".netrc", ".pypirc", ".git-credentials", ".pgpass", ".htpasswd", ".dockercfg", ".s3cfg", ".boto"];
    const DATA: [&str; 10] = ["json", "jsonl", "txt", "yaml", "yml", "toml", "ini", "env", "conf", "cfg"];
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let data = || name.rsplit_once('.').is_none_or(|(stem, ext)| stem.is_empty() || DATA.contains(&ext));
    folders.split('/').any(|f| FOLDERS.contains(&f))
        || name == ".env"
        || DOTFILES.contains(&name)
        || [".env.", "id_"].iter().any(|s| name.starts_with(s))
        || [".key", ".pem", ".p12"].iter().any(|e| name.ends_with(e))
        || ["token", "secret", "credential"].iter().any(|w| name.contains(w)) && data()
}

/// The bytes of the image file at `path`, or why not. The name asked for and the file it leads to
/// are both looked at, and the file that is open is the one that was.
fn read(path: &Path, places: &Places) -> Result<(PathBuf, Vec<u8>), String> {
    let gone = |why: std::io::Error| why.to_string();
    let real = path.canonicalize().map_err(gone)?;
    if refused(path, places) || refused(&real, places) {
        return Err("a credentials file: not opened".into());
    }
    let before = std::fs::metadata(&real).map_err(gone)?;
    if !before.is_file() {
        return Err("not a regular file".into()); // a pipe would wait for ever
    }
    let file = File::open(&real).map_err(gone)?;
    let about = file.metadata().map_err(gone)?;
    if !same_file(&before, &about) || path.canonicalize().map_err(gone)? != real {
        return Err("the file changed while it was opened".into());
    }
    if about.len() > FILE_MAX {
        return Err("too large".into());
    }
    let mut bytes = Vec::with_capacity(about.len() as usize);
    file.take(FILE_MAX + 1).read_to_end(&mut bytes).map_err(gone)?;
    if bytes.len() as u64 > FILE_MAX { Err("too large".into()) } else { Ok((real, bytes)) }
}

#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    (a.dev(), a.ino()) == (b.dev(), b.ino())
}

#[cfg(not(unix))]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.is_file() && b.is_file() && a.len() == b.len()
}

/// The picture in the image file at `path`: what its first bytes are, whatever its name says.
pub fn load(path: &Path, places: &Places, svg: &SvgRenderer) -> Result<Arc<RenderImage>, String> {
    let (real, bytes) = read(path, places)?;
    let format = image_format(&real.to_string_lossy(), &bytes).ok_or("not an image")?;
    still(format, &bytes, svg, Caps { pixels: SOURCE_PIXELS_MAX, width: WIDTH_MAX })
}

// ---- what is held ----

enum Slot {
    /// In the queue, or being read.
    Waiting,
    Shown(Arc<RenderImage>),
    Failed(ImageCacheError),
    /// No room while the others are on the screen.
    NoRoom,
}

struct Entry {
    slot: Slot,
    /// The draw it was last in.
    drawn: u64,
    /// The file's, right before it was read.
    stamp: Stamp,
}

/// Which version of a file is there; None: there is no file.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> Stamp {
    let about = std::fs::metadata(path).ok()?;
    Some((about.modified().ok()?, about.len()))
}

/// One document's images.
pub struct LocalImages {
    places: Places,
    entries: HashMap<PathBuf, Entry>,
    queue: VecDeque<PathBuf>,
    reading: Option<Task<()>>,
    held: usize,
    held_max: usize,
    /// Counts the draws that asked for an image.
    draw: u64,
    draw_over: bool,
    view: Option<EntityId>,
}

fn size_of(image: &RenderImage) -> usize {
    image.as_bytes(0).map_or(0, <[u8]>::len)
}

fn alt(why: &'static str) -> ImageCacheError {
    ImageCacheError::Asset(why.into())
}

impl LocalImages {
    pub fn new(places: Places, held_max: usize, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.entries.drain().for_each(|(_, e)| release(e.slot, cx))).detach();
        Self { places, entries: HashMap::new(), queue: VecDeque::new(), reading: None, held: 0, held_max, draw: 0, draw_over: true, view: None }
    }

    /// Decoded bytes held now.
    pub fn held(&self) -> usize {
        self.held
    }

    /// How many images are held now, each once however often the document has it.
    pub fn shown(&self) -> usize {
        self.entries.values().filter(|e| matches!(e.slot, Slot::Shown(_))).count()
    }

    /// The image at `path` for the draw under way (None: on its way).
    pub fn get(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        if std::mem::take(&mut self.draw_over) {
            self.draw += 1;
            cx.on_next_frame(window, |this, _, _| this.draw_over = true);
        }
        self.view = Some(window.current_view());
        let draw = self.draw;
        if !self.entries.contains_key(path) {
            if self.entries.len() >= IMAGES_MAX {
                return Some(Err(alt("too many images in this document")));
            }
            self.ask(path, cx);
        }
        let entry = self.entries.get_mut(path).expect("asked for above");
        let back = entry.drawn + 1 < draw;
        entry.drawn = draw;
        match &entry.slot {
            Slot::Waiting => None,
            Slot::Shown(image) => Some(Ok(image.clone())),
            Slot::Failed(why) => Some(Err(why.clone())),
            // it left the screen and came back: maybe there is room now
            Slot::NoRoom if back => {
                self.ask(path, cx);
                None
            }
            Slot::NoRoom => Some(Err(alt("no room for this image"))),
        }
    }

    fn ask(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.entries.insert(path.to_owned(), Entry { slot: Slot::Waiting, drawn: self.draw, stamp: None });
        self.queue_up(path, cx);
    }

    fn queue_up(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.queue.push_back(path.to_owned());
        if self.reading.is_none() {
            self.read_next(cx);
        }
    }

    /// One at a time: a large image takes much more while it is decoded than after.
    fn read_next(&mut self, cx: &mut Context<Self>) {
        self.reading = self.queue.pop_front().map(|path| {
            let (places, svg, file) = (self.places.clone(), cx.svg_renderer(), path.clone());
            let loaded = cx.background_executor().spawn(async move { (stamp(&file), load(&file, &places, &svg)) });
            cx.spawn(async move |this, cx| {
                let (stamp, loaded) = loaded.await;
                let _ = this.update(cx, |this, cx| {
                    this.took(path, stamp, loaded, cx);
                    this.read_next(cx);
                });
            })
        });
    }

    fn took(&mut self, path: PathBuf, stamp: Stamp, loaded: Result<Arc<RenderImage>, String>, cx: &mut Context<Self>) {
        // (it may be gone by now, and the version before this one was there until now)
        let Some(entry) = self.entries.get_mut(&path) else { return };
        entry.stamp = stamp;
        let before = std::mem::replace(&mut entry.slot, Slot::Waiting);
        self.let_go(before, cx);
        let slot = match loaded {
            Err(why) => Slot::Failed(ImageCacheError::Asset(why.into())),
            Ok(image) if self.make_room(size_of(&image), cx) => {
                self.held += size_of(&image);
                Slot::Shown(image)
            }
            Ok(_) => Slot::NoRoom,
        };
        if let Some(entry) = self.entries.get_mut(&path) {
            entry.slot = slot;
        }
        assert!(self.held <= self.held_max, "more images held than the budget");
        if let Some(view) = self.view {
            App::notify(cx, view);
        }
        cx.notify();
    }

    /// The files it has asked for.
    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.entries.keys()
    }

    /// Some of the files may be others by now: those that are, are read again.
    pub fn files_changed(&mut self, cx: &mut Context<Self>) {
        // (one that is being read right now may be half the old one: it is read once more)
        let read: Vec<_> = self.entries.iter().filter(|(path, _)| !self.queue.contains(path)).map(|(path, e)| (path.clone(), e.stamp)).collect();
        let changed = cx.background_executor().spawn(async move { read.into_iter().filter(|(path, was)| stamp(path) != *was).map(|(path, _)| path).collect::<Vec<_>>() });
        cx.spawn(async move |this, cx| {
            let changed = changed.await;
            let _ = this.update(cx, |this, cx| changed.iter().for_each(|path| this.queue_up(path, cx)));
        })
        .detach();
    }

    /// Lets go of the images longest off the screen until `need` more bytes fit.
    fn make_room(&mut self, need: usize, cx: &mut App) -> bool {
        while self.held + need > self.held_max {
            let off = self.entries.iter().filter(|(_, e)| e.drawn < self.draw && matches!(e.slot, Slot::Shown(_)));
            let Some(path) = off.min_by_key(|(_, e)| e.drawn).map(|(path, _)| path.clone()) else { return false };
            self.forget(&path, cx);
        }
        true
    }

    fn forget(&mut self, path: &Path, cx: &mut App) {
        if let Some(entry) = self.entries.remove(path) {
            self.let_go(entry.slot, cx);
        }
    }

    fn let_go(&mut self, slot: Slot, cx: &mut App) {
        if let Slot::Shown(image) = &slot {
            self.held -= size_of(image);
        }
        release(slot, cx);
    }

    /// The document changed: images it may not name any more go, and those that failed are tried
    /// again.
    pub fn document_changed(&mut self, cx: &mut Context<Self>) {
        let stays = |e: &Entry| matches!(e.slot, Slot::Waiting) || matches!(e.slot, Slot::Shown(_)) && e.drawn == self.draw;
        let gone: Vec<PathBuf> = self.entries.iter().filter(|(_, e)| !stays(e)).map(|(path, _)| path.clone()).collect();
        for path in gone {
            self.forget(&path, cx);
        }
    }
}

fn release(slot: Slot, cx: &mut App) {
    if let Slot::Shown(image) = slot {
        cx.drop_image(image, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_refused_by_name_and_by_place() {
        let mut places = Places::under("/Users/me");
        places.agents.push(("/set/codex".into(), places.agents[2].1));
        places.agents.push(("/set/pi".into(), PI_OWN));
        for secret in [
            "/Users/me/.ssh/a.png",
            "/Users/me/.SSH/a.png",
            "/Users/me/.aws/a.png",
            "/Users/me/.gnupg/a.png",
            "/Users/me/.kube/a.png",
            "/Users/me/.config/gh/a.png",
            "/Users/me/Library/Keychains/a.png",
            "/p/.ssh/a.png",
            "/p/.env",
            "/p/.env.local",
            "/p/id_rsa.png",
            "/p/server.pem",
            "/Users/me/.pi/agent/sessions/a.png",
            "/Users/me/.claude/projects/a.png",
            "/Users/me/.claude/skillset/a.png",
            "/Users/me/.codex/a.png",
            "/Users/me/.gemini/a.png",
            "/set/codex/sessions/a.png",
            "/Users/me/.pi/agent/skills/secrets/diagram.png",
            "/Users/me/.pi/agent/skills/x/Tokens/deep/a.png",
            "/Users/me/.pi/agent/skills/x/.git/a.png",
            "/Users/me/.pi/agent/skills/x/id_card.png",
            "/Users/me/.pi/agent/skills/x/token",
            "/Users/me/.pi/agent/skills/x/my-secret.txt",
            "/set/pi/skills/secrets/a.png",
        ] {
            assert!(refused(Path::new(secret), &places), "{secret}");
        }
        for fine in [
            "/p/docs/a.png",
            "/p/ssh/a.png",
            "/Users/me/.claude/skills/x/a.png",
            "/Users/me/.pi/agent/skills/x/secrets.png",
            "/Users/me/.pi/agent/skills/x/secretary/a.png",
            "/p/secrets/a.png",
            "/Users/me/.config/ghostty/a.png",
            "/set/codex/skills/a.png",
            "/Users/me/.claudette/a.png",
            "/p/env.png",
        ] {
            assert!(!refused(Path::new(fine), &places), "{fine}");
        }
    }

    #[cfg(unix)] // (its paths are whole ones there)
    #[test]
    fn pis_folder_is_where_pi_has_it() {
        for (said, image, is) in [("~/pi", "/Users/me/pi/sessions/a.png", true), ("/pi", "/pi/sessions/a.png", true), ("pi", "/Users/me/.pi/agent/a.png", true), ("~", "/Users/me/docs/a.png", false)] {
            let places = Places::said_by(|name| match name {
                "HOME" => Some("/Users/me".into()),
                "PI_CODING_AGENT_DIR" => Some(said.into()),
                _ => None,
            });
            assert_eq!(refused(Path::new(image), &places), is, "{said}");
        }
    }

    /// The folder of an agent's profile is known by a file in it, wherever the folder is.
    #[test]
    fn a_folder_with_an_agents_mark_is_its_profile() {
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("deckhand-marks-{}", std::process::id()));
        for mark in ["antigravity/installation_id", "antigravity-acp/installation_id", "antigravity-cli/installation_id", "antigravity-acp/acp_token.json", ".credentials.json", ".claude.json"] {
            let profile = dir.join(mark.replace('/', "-"));
            let file = profile.join(mark);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "x").unwrap();
            let is_refused = |name: &str| refused(&profile.join(name), &Places::under("/Users/me"));
            for secret in [mark, "a.png", "brain/shots/a.png"] {
                assert!(is_refused(secret), "{mark}: {secret}");
            }
            // each agent's own folders, not another's
            let claude = !mark.contains("antigravity");
            assert_eq!((is_refused("skills/x/a.png"), is_refused("config/skills/x/a.png")), (!claude, claude), "{mark}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_secret_is_the_secret() {
        use std::os::unix::fs::symlink;
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("deckhand-places-{}", std::process::id()));
        for folder in ["home/.ssh", "home/.claude", "account/shots", "docs"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let png = b"\x89PNG\r\n\x1a\n";
        for file in ["home/.ssh/a.png", "account/shots/a.png", "docs/a.png"] {
            std::fs::write(dir.join(file), png).unwrap();
        }
        std::fs::write(dir.join("account/.credentials.json"), "{}").unwrap();
        symlink(dir.join("home/.ssh/a.png"), dir.join("docs/file.png")).unwrap();
        symlink(dir.join("home/.ssh"), dir.join("docs/folder")).unwrap();
        symlink(dir.join("docs/a.png"), dir.join("docs/fine.png")).unwrap();
        let places = Places::under(dir.join("home"));
        let read = |file: &str| read(&dir.join(file), &places).map(|(_, bytes)| bytes);
        for secret in ["home/.ssh/a.png", "docs/file.png", "docs/folder/a.png", "docs/../home/.ssh/a.png", "account/shots/a.png"] {
            assert_eq!(read(secret), Err("a credentials file: not opened".into()), "{secret}");
        }
        assert_eq!(read("docs"), Err("not a regular file".into()));
        assert_eq!((read("docs/a.png"), read("docs/fine.png")), (Ok(png.to_vec()), Ok(png.to_vec())));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
