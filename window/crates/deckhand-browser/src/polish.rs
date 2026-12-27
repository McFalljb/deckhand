//! What the page asks of its host, as rules and words (src/browser_polish.odin's pure parts):
//! zoom steps, download names and gestures, dialog and permission wording. A file is made here
//! only by [`reserve`].

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_protocol::command::pages::ZoomStep;
use deckhand_protocol::view::DialogKind;

use crate::text::{one_line, origin};

// ---- zoom (Chromium's level: factor = 1.2^level) ----

const FACTORS: [f64; 17] = [0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];

pub fn zoom_factor(level: f64) -> f64 {
    1.2f64.powf(level)
}

/// The level one step in or out; at the end of the list it stays.
pub fn zoom_next(level: f64, step: ZoomStep) -> f64 {
    let f = zoom_factor(level);
    let next = match step {
        ZoomStep::In => FACTORS.iter().find(|z| **z > f + 0.001),
        ZoomStep::Out => FACTORS.iter().rev().find(|z| **z < f - 0.001),
        ZoomStep::Reset => return 0.0,
    };
    next.map_or(level, |z| z.ln() / 1.2f64.ln())
}

pub fn zoom_percent(level: f64) -> String {
    format!("{}%", (zoom_factor(level) * 100.0).round())
}

// ---- downloads ----

/// A download the page starts this soon after the user's click or key goes without asking, once.
pub const GESTURE: Duration = Duration::from_secs(5);
pub const DOWNLOADS_PER_TAB: usize = 20;
const NAME_MAX: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Go,
    Ask,
    /// one is waiting for its answer already
    Refuse,
}

/// What a download the page starts gets. A gesture it goes on is used up.
pub fn download_decision(input_at: &mut Option<Instant>, asking: bool, going: usize, now: Instant) -> Decision {
    if asking {
        return Decision::Refuse;
    }
    if going < DOWNLOADS_PER_TAB && input_at.is_some_and(|at| now.checked_duration_since(at).is_some_and(|d| d < GESTURE)) {
        *input_at = None;
        return Decision::Go;
    }
    Decision::Ask
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    }
}

/// A file name that stays in its folder and shows: no folder part, no control, direction or
/// invisible characters, no leading dots, at most [`NAME_MAX`] bytes with its extension kept.
pub fn safe_name(suggested: &str) -> String {
    let name = suggested.rsplit(['/', '\\']).next().unwrap_or_default();
    let kept: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{fffd}')).map(|c| if c == ':' { '_' } else { c }).collect();
    let name = one_line(&kept);
    let name = name.trim_start_matches(['.', ' ', '\t']).trim_end_matches([' ', '\t']);
    if name.is_empty() {
        return "download".into();
    }
    if name.len() <= NAME_MAX {
        return name.into();
    }
    let (stem, ext) = split_ext(name);
    let (stem, ext) = if ext.len() > 16 { (name, "") } else { (stem, ext) };
    format!("{}{ext}", &stem[..stem.floor_char_boundary(NAME_MAX - ext.len())])
}

/// A new, empty file in `dir` for `name` ("name (1).ext"… if it is taken): nothing is ever
/// overwritten, and nothing else takes the name before the download lands there.
pub fn reserve(dir: &Path, name: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let (stem, ext) = split_ext(name);
    for n in 0..1000 {
        let path = dir.join(if n == 0 { name.to_string() } else { format!("{stem} ({n}){ext}") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("no free name"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadState {
    Going,
    Done,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Download {
    pub id: u32,
    pub path: PathBuf,
    pub state: DownloadState,
    pub received: i64,
    /// -1: unknown
    pub total: i64,
    pub dismissed: bool,
    /// macOS checks it when it is opened
    pub quarantined: bool,
}

impl Download {
    pub fn new(id: u32, path: PathBuf) -> Self {
        Self { id, path, state: DownloadState::Going, received: 0, total: -1, dismissed: false, quarantined: false }
    }

    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    /// Why the bar's Open must not open it.
    pub fn open_refusal(&self) -> Option<String> {
        if self.state != DownloadState::Done {
            return Some("The download hasn't finished yet.".into());
        }
        if !self.quarantined {
            return Some("The file isn't marked as downloaded, so macOS wouldn't check it before it runs. Show it in the Finder instead.".into());
        }
        // files that run a command or open an address when opened
        const RUNS: [&str; 9] = ["command", "fileloc", "inetloc", "webloc", "terminal", "tool", "workflow", "action", "mobileconfig"];
        let ext = self.path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        RUNS.contains(&ext.as_str()).then(|| format!("Deckhand doesn't open .{ext} files. Show it in the Finder instead."))
    }
}

// ---- words ----

/// By the engine's number. The last is asked before the page loads again.
pub const DIALOGS: [DialogKind; 5] = [DialogKind::Alert, DialogKind::Confirm, DialogKind::Prompt, DialogKind::BeforeUnload, DialogKind::BeforeUnload];

/// A JS dialog bar's text: who asks and what. `kind` indexes [`DIALOGS`].
pub fn dialog_text(kind: usize, message: &str, from: &str, page: &str) -> String {
    match kind {
        3 => return "Leave this page? Changes you made may not be saved.".into(),
        4 => return "Reload this page? Changes you made may not be saved.".into(),
        _ => {}
    }
    let page = origin(page);
    let who = if from.is_empty() { page.clone() } else { origin(from) };
    let frame = if who == page { "" } else { " (embedded frame)" };
    format!("{}{frame} says: {}", one_line(&who), one_line(message))
}

const PERMISSIONS: [(u32, &str, &str); 4] =
    [(1 << 15, "notifications", "show notifications"), (1 << 8, "location", "know your location"), (1 << 2, "camera", "camera"), (1 << 12, "microphone", "microphone")];

/// "camera", "microphone": cef_permission_request_types_t's bits, as the core has them.
pub fn permission_names(bits: u32) -> Vec<&'static str> {
    PERMISSIONS.iter().filter(|(bit, ..)| bits & bit != 0).map(|(_, name, _)| *name).collect()
}

/// "show notifications", "use your camera and microphone".
pub fn permission_phrase(bits: u32) -> String {
    let asked = |range: std::ops::Range<usize>| PERMISSIONS[range].iter().filter(|(bit, ..)| bits & bit != 0).map(|(.., phrase)| phrase.to_string()).collect::<Vec<_>>();
    let (mut parts, media) = (asked(0..2), asked(2..4));
    if !media.is_empty() {
        parts.push(format!("use your {}", media.join(" and ")));
    }
    parts.join(" and ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_go_out_and_back() {
        let mut level = 0.0;
        for want in ["110%", "125%", "150%"] {
            level = zoom_next(level, ZoomStep::In);
            assert_eq!(zoom_percent(level), want);
        }
        for _ in 0..40 {
            level = zoom_next(level, ZoomStep::In);
        }
        assert_eq!(zoom_percent(level), "500%");
        for _ in 0..40 {
            level = zoom_next(level, ZoomStep::Out);
        }
        assert_eq!((zoom_percent(level).as_str(), zoom_next(level, ZoomStep::Reset)), ("25%", 0.0));
    }

    #[test]
    fn a_gesture_lets_one_download_go() {
        let t0 = Instant::now();
        let mut at = Some(t0);
        assert_eq!(download_decision(&mut at, true, 0, t0), Decision::Refuse);
        assert_eq!(download_decision(&mut at, false, DOWNLOADS_PER_TAB, t0), Decision::Ask);
        assert_eq!(download_decision(&mut at, false, 0, t0 + Duration::from_secs(1)), Decision::Go);
        assert_eq!(download_decision(&mut at, false, 0, t0 + Duration::from_secs(1)), Decision::Ask, "used up");
        assert_eq!(download_decision(&mut Some(t0), false, 0, t0 + GESTURE), Decision::Ask);
    }

    #[test]
    fn download_names_stay_in_their_folder() {
        for (name, want) in [
            ("a.pdf", "a.pdf"),
            ("../../etc/passwd", "passwd"),
            ("C:\\x\\b.txt", "b.txt"),
            (".bashrc", "bashrc"),
            ("..", "download"),
            ("", "download"),
            ("a\u{202e}fdp.exe", "afdp.exe"),
            ("a:b\n.txt ", "a_b.txt"),
        ] {
            assert_eq!(safe_name(name), want, "{name:?}");
        }
        let long = safe_name(&format!("{}.tar.gz", "é".repeat(300)));
        assert!(long.len() <= NAME_MAX && long.ends_with(".gz"));
    }

    #[test]
    fn a_reserved_name_overwrites_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "mine").unwrap();
        let names: Vec<String> = (0..2).map(|_| reserve(dir.path(), "a.txt").unwrap().file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["a (1).txt", "a (2).txt"]);
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "mine");
        // a dangling link is taken too: the download never goes where it points
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("elsewhere"), dir.path().join("l")).unwrap();
            assert_eq!(reserve(dir.path(), "l").unwrap(), dir.path().join("l (1)"));
        }
    }

    #[test]
    fn only_a_checked_file_is_opened() {
        let mut d = Download::new(1, "/d/a.pdf".into());
        assert!(d.open_refusal().is_some());
        d.state = DownloadState::Done;
        assert!(d.open_refusal().is_some(), "not quarantined");
        d.quarantined = true;
        assert_eq!(d.open_refusal(), None);
        d.path = "/d/a.COMMAND".into();
        assert!(d.open_refusal().unwrap().contains(".command"));
    }

    #[test]
    fn bars_say_who_asks() {
        assert_eq!(dialog_text(0, "hi\nthere", "https://a.b/", "https://a.b/x"), "https://a.b says: hi there");
        assert_eq!(dialog_text(1, "ok?", "https://ad.c", "https://a.b"), "https://ad.c (embedded frame) says: ok?");
        assert_eq!((permission_names(1 << 2 | 1 << 12), permission_phrase(1 << 2 | 1 << 12).as_str()), (vec!["camera", "microphone"], "use your camera and microphone"));
        assert_eq!(permission_phrase(1 << 15 | 1 << 8), "show notifications and know your location");
    }
}
