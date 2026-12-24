//! What the window does with the machine itself, for the core and the user: the clipboard, the default
//! browser, the Finder, notifications and sounds; and which version this app is. macOS is asked
//! directly, as src/native/platform_macos.m did, elsewhere GPUI is.

use std::path::Path;
use std::sync::OnceLock;

use deckhand_wire::request::{Appearance, NotifyMeta};
use deckhand_wire::skew::version_parse;
use gpui_kit::{App, SharedString, SystemNotification, SystemNotificationAction};
#[cfg(not(target_os = "macos"))]
use gpui_kit::{ClipboardEntry, ClipboardItem, ClipboardString, ExternalPaths};
#[cfg(target_os = "macos")]
use objc2::{MainThreadMarker, rc::Retained};
#[cfg(target_os = "macos")]
#[expect(deprecated, reason = "the one form of a list of files that GPUI reads too")]
use objc2_app_kit::NSFilenamesPboardType;
#[cfg(target_os = "macos")]
use objc2_app_kit::{NSAppearance, NSAppearanceCustomization as _, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSBeep, NSPasteboard, NSPasteboardTypeString, NSSound, NSWorkspace};
#[cfg(target_os = "macos")]
use objc2_foundation::{NSArray, NSBundle, NSData, NSString, NSURL};

/// scripts/bundle-app.sh's.
pub const APP_ID: &str = "dev.deckhand.app";

/// nspasteboard.org's marks of a secret: clipboard managers neither show nor keep it.
#[cfg(target_os = "macos")]
const SECRET_MARKS: [&str; 2] = ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"];

/// This app's release, "X.Y.Z", by the rule of the core's `core_version` (src/core/socket.odin): what
/// scripts/release.sh wrote in the bundle's Info.plist. "": a development build, which is compared with
/// nothing (deckhand_wire::skew) and leaves the core's window floor alone.
pub fn app_version() -> &'static str {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION.get_or_init(|| {
        #[cfg(target_os = "macos")]
        return bundle_version(&NSBundle::mainBundle());
        #[cfg(not(target_os = "macos"))]
        return String::new();
    })
}

#[cfg(target_os = "macos")]
fn bundle_version(bundle: &NSBundle) -> String {
    let version = bundle.objectForInfoDictionaryKey(&NSString::from_str("CFBundleShortVersionString"));
    let version = version.and_then(|v| v.downcast::<NSString>().ok()).map(|v| v.to_string());
    version.filter(|v| version_parse(v).is_some()).unwrap_or_default() // (scripts/bundle-app.sh's "0.1" is none)
}

#[cfg(target_os = "macos")]
thread_local! {
    static ON_QUIT_EVENT: std::cell::OnceCell<Box<dyn Fn()>> = const { std::cell::OnceCell::new() };
}

/// Has `ask` run when the Dock, a script or another app asks this one to quit, and the app stay: whoever
/// asks ends it then. macOS would end it at once, with what is not saved. A logout, a restart and a
/// shutdown are not held, nor is the app's own end. (GPUI's delegate has no such method: it gets one.)
#[cfg(target_os = "macos")]
pub fn on_quit_event(ask: impl Fn() + 'static) {
    use objc2::{class, msg_send, runtime::AnyObject};
    let _ = ON_QUIT_EVENT.with(|on| on.set(Box::new(ask)));
    // SAFETY: both have these methods and answer an object or nil, on the main thread, where GPUI runs.
    let delegate: Option<&AnyObject> = unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        msg_send![app, delegate]
    };
    if !delegate.is_some_and(|delegate| hold_quit_events(delegate.class())) {
        eprintln!("Deckhand: a quit from the Dock will not ask about unsaved work");
    }
}

/// The name of the clipboard a scene's window has instead of the user's.
#[cfg(all(target_os = "macos", feature = "test-hooks"))]
static SCENE_BOARD: OnceLock<String> = OnceLock::new();

/// Gives this process a clipboard of its own in place of the user's, for a scene script: whatever asks AppKit
/// for the general one, GPUI's own copies too, gets it. Before GPUI starts, which keeps the one it finds.
#[cfg(all(target_os = "macos", feature = "test-hooks"))]
pub fn leave_the_clipboard() {
    use objc2::{
        ClassType as _, ffi,
        runtime::{AnyClass, Imp, Sel},
        sel,
    };
    extern "C-unwind" fn own(_: &AnyClass, _: Sel) -> *mut NSPasteboard {
        let name = SCENE_BOARD.get().expect("it is named before AppKit has this");
        Retained::autorelease_return(NSPasteboard::pasteboardWithName(&NSString::from_str(name)))
    }
    type General = extern "C-unwind" fn(&AnyClass, Sel) -> *mut NSPasteboard;
    SCENE_BOARD.get_or_init(|| format!("dev.deckhand.scene.{}", std::process::id()));
    let class = NSPasteboard::class().metaclass();
    // SAFETY: the function is what the types say, id (Class, SEL), as the one it takes the place of.
    unsafe { ffi::class_replaceMethod(std::ptr::from_ref(class).cast_mut(), sel!(generalPasteboard), std::mem::transmute::<General, Imp>(own), c"@@:".as_ptr()) };
    assert!(SCENE_BOARD.get().is_some_and(|name| NSPasteboard::generalPasteboard().name().to_string() == *name), "a scene would write the user's clipboard");
}

/// Its clipboard goes with the scene. (A named one outlives the process.)
#[cfg(all(target_os = "macos", feature = "test-hooks"))]
pub fn drop_the_clipboard() {
    if SCENE_BOARD.get().is_some() {
        // SAFETY: made by this process, which ends. The method takes nothing and gives nothing.
        let _: () = unsafe { objc2::msg_send![&*NSPasteboard::generalPasteboard(), releaseGlobally] };
    }
}

/// What a quit from the Dock runs, for a scene script. False: nobody asked for it.
#[cfg(all(target_os = "macos", feature = "test-hooks"))]
pub fn quit_event() -> bool {
    ON_QUIT_EVENT.with(|on| on.get().map(|ask| ask()).is_some())
}

/// Gives a delegate's class `applicationShouldTerminate:`. False: it has one of its own.
#[cfg(target_os = "macos")]
fn hold_quit_events(class: &objc2::runtime::AnyClass) -> bool {
    use objc2::{
        ffi, msg_send,
        runtime::{AnyObject, Imp, Sel},
        sel,
    };
    extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
        const CANCEL: usize = 0;
        const NOW: usize = 1;
        // SAFETY: the manager is always there; the event it gives, or nil, is only looked at here.
        let event: Option<&AnyObject> = unsafe {
            let manager: *mut AnyObject = msg_send![objc2::class!(NSAppleEventManager), sharedAppleEventManager];
            msg_send![manager, currentAppleEvent]
        };
        let held = event.is_some_and(is_plain_quit) && ON_QUIT_EVENT.with(|on| on.get().map(|ask| ask()).is_some());
        if held { CANCEL } else { NOW }
    }
    type ShouldTerminate = extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize;
    // SAFETY: the function is what the types say: NSUInteger (id, SEL, id). A method is only added.
    unsafe { ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel!(applicationShouldTerminate:), std::mem::transmute::<ShouldTerminate, Imp>(should_terminate), c"Q@:@".as_ptr()) }.as_bool()
}

/// Whether an Apple event asks to quit, and gives no reason: a logout, a restart and a shutdown do.
#[cfg(target_os = "macos")]
fn is_plain_quit(event: &objc2::runtime::AnyObject) -> bool {
    use objc2::{msg_send, runtime::AnyObject};
    let code = |code: &[u8; 4]| u32::from_be_bytes(*code);
    // SAFETY: an NSAppleEventDescriptor has these, with these types.
    unsafe {
        let (class, id): (u32, u32) = (msg_send![event, eventClass], msg_send![event, eventID]);
        let why: *mut AnyObject = msg_send![event, attributeDescriptorForKeyword: code(b"why?")];
        (class, id) == (code(b"aevt"), code(b"quit")) && why.is_null()
    }
}

/// About Deckhand.
pub fn about(version: &str) -> String {
    if version.is_empty() { "Deckhand (development build)".into() } else { format!("Deckhand {version}") }
}

/// Only a web or a mail link leaves Deckhand (term_url_allowed, src/core): never a file, a script or
/// another app's own scheme, whoever asks.
fn may_open(url: &str) -> bool {
    let scheme = url.split_once(':').map(|(scheme, rest)| (scheme.to_ascii_lowercase(), rest));
    scheme.is_some_and(|(scheme, rest)| !rest.is_empty() && matches!(scheme.as_str(), "http" | "https" | "mailto")) && !url.contains(|c: char| c.is_control() || c.is_whitespace())
}

/// What a notification is about: its tag carries it, so that a click finds its way after a restart too.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    /// The core it came from, as its hello says it: another gives the same numbers to other sessions.
    pub core: String,
    pub session: u64,
    pub tab: u64,
    /// The conversation in that tab then ([`crate::surfaces::Surfaces::conversation`]): the next one there
    /// has questions with the same names.
    pub conversation: String,
    pub kind: String,
    /// The one open question it is about, which takes free text (`notice_notify_meta`, src/core), and
    /// its revision then. "": none.
    pub item: String,
    pub rev: u64,
    /// The words of that question ([`About::words`]): what the window has of its views can be newer than what it
    /// has of State, where the conversation is.
    pub asked: u64,
}

impl About {
    /// `body`: a notification's, which has the question after these words (`notify_os`, src/core/notify.odin).
    pub fn words(body: &str) -> u64 {
        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(body, &mut hasher);
        std::hash::Hasher::finish(&hasher)
    }

    /// Whether it is this question that was asked.
    pub fn asks(&self, title: &str) -> bool {
        self.asked == Self::words(&format!("Waiting for you: {title}"))
    }

    pub fn of(meta: &NotifyMeta, body: &str, core: &str, conversation: &str) -> Self {
        let kind = if meta.job_id.is_empty() { &meta.kind } else { "job" };
        let item = if meta.action_item_rev == 0 { "" } else { &meta.action_item_id };
        let asked = if item.is_empty() { 0 } else { Self::words(body) };
        Self { core: core.into(), session: meta.session_id, tab: meta.tab_id, conversation: conversation.into(), kind: kind.into(), item: item.into(), rev: meta.action_item_rev, asked }
    }

    /// `once` makes the tag one of its own: a notification with the tag of another takes its place.
    pub fn tag(&self, once: &str) -> SharedString {
        let Self { core, session, tab, conversation, kind, item, rev, asked } = self;
        SystemNotification::tag_in(&self.thread(), &format!("{core}|{session}|{tab}|{kind}|{once}|{rev}|{asked}|{conversation}|{item}"))
    }

    /// None: another's, or one that an earlier version showed, of which nobody can say what it is about.
    pub fn of_tag(tag: &str) -> Option<Self> {
        let (_, tag) = SystemNotification::thread_of(tag)?;
        let mut parts = tag.splitn(9, '|');
        let mut next = || parts.next();
        let (core, session, tab, kind) = (next()?.into(), next()?.parse().ok()?, next()?.parse().ok()?, next()?.into());
        next()?;
        Some(Self { core, session, tab, kind, rev: next()?.parse().ok()?, asked: next()?.parse().ok()?, conversation: next()?.into(), item: next()?.into() })
    }

    /// What it is shown together with.
    fn thread(&self) -> String {
        match self.kind.as_str() {
            _ if self.session != 0 => format!("deckhand.session.{}", self.session),
            "job" => "deckhand.jobs".into(),
            "atlas" => "deckhand.atlas".into(),
            _ => "deckhand.general".into(),
        }
    }

    fn actions(&self) -> Vec<SystemNotificationAction> {
        // (elsewhere it would be a button that takes no text)
        let reply = (cfg!(target_os = "macos") && !self.item.is_empty() && !self.conversation.is_empty()).then(|| SystemNotificationAction::with_input("reply", "Reply", "Type a reply…"));
        let leads = self.session != 0 || matches!(self.kind.as_str(), "job" | "atlas");
        reply.into_iter().chain(leads.then(|| SystemNotificationAction { id: "open".into(), label: "Open".into() })).collect()
    }
}

/// The machine, or for a test, a picture and a scene script (`quiet`) one of their own: their clipboard is
/// nobody else's, and nothing opens, shows or sounds.
pub struct Machine {
    quiet: bool,
    #[cfg(target_os = "macos")]
    own_board: OnceLock<Retained<NSPasteboard>>,
    notified: u64,
    /// the last link opened, for a scene script
    #[cfg(feature = "test-hooks")]
    pub opened: String,
    /// ...and the last path shown in the Finder
    #[cfg(feature = "test-hooks")]
    pub revealed: String,
    /// whose notifications it shows ([`About::core`])
    pub core: String,
    /// what a quiet one would have done
    #[cfg(test)]
    pub did: Vec<String>,
}

impl Machine {
    pub fn new(quiet: bool) -> Self {
        Self {
            quiet,
            #[cfg(target_os = "macos")]
            own_board: OnceLock::new(),
            notified: 0,
            #[cfg(feature = "test-hooks")]
            opened: String::new(),
            #[cfg(feature = "test-hooks")]
            revealed: String::new(),
            core: String::new(),
            #[cfg(test)]
            did: Vec::new(),
        }
    }

    /// True: it is not to be done, only said to who runs the scene.
    fn hush(&mut self, what: &str, with: &str) -> bool {
        #[cfg(test)]
        self.did.push(format!("{what} {with}"));
        if self.quiet {
            println!("[autotest] {what}: {with}");
        }
        self.quiet
    }

    /// Deckhand and this window to the front, with the keyboard.
    pub fn come_forward(&mut self, window: &gpui_kit::Window, cx: &App) {
        if !self.hush("activate", "Deckhand") {
            cx.activate(true);
            window.activate_window();
        }
    }

    /// The system's own wish for less motion. (GPUI does not say it.)
    pub fn reduces_motion(&self) -> bool {
        #[cfg(target_os = "macos")]
        return !self.quiet && NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        #[cfg(not(target_os = "macos"))]
        return false;
    }

    #[cfg(target_os = "macos")]
    fn board(&self) -> Retained<NSPasteboard> {
        #[cfg(feature = "test-hooks")]
        if SCENE_BOARD.get().is_some() {
            return NSPasteboard::generalPasteboard(); // (the scene's, which GPUI has too)
        }
        if self.quiet { self.own_board.get_or_init(NSPasteboard::pasteboardWithUniqueName).clone() } else { NSPasteboard::generalPasteboard() }
    }

    #[cfg(target_os = "macos")]
    pub fn clipboard_set(&mut self, text: &str, _: &App) {
        let board = self.board();
        board.clearContents();
        // SAFETY: a constant of AppKit's.
        board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    }

    /// The text on it, for a scene script.
    #[cfg(feature = "test-hooks")]
    pub fn clipboard_text(&self, cx: &App) -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            let _ = cx;
            // SAFETY: a constant of AppKit's.
            self.board().stringForType(unsafe { NSPasteboardTypeString }).map(|text| text.to_string())
        }
        #[cfg(not(target_os = "macos"))]
        {
            cx.read_from_clipboard().and_then(|item| item.text())
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn clipboard_set(&mut self, text: &str, cx: &App) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
    }

    /// Files, as the Finder's Copy puts them there; a text field gets their paths, a line each.
    #[cfg(target_os = "macos")]
    #[expect(deprecated, reason = "as it is imported")]
    pub fn clipboard_set_files(&mut self, paths: &[String], _: &App) {
        let board = self.board();
        let files = NSArray::from_retained_slice(&paths.iter().map(|path| NSString::from_str(path)).collect::<Vec<_>>());
        board.clearContents();
        // SAFETY: constants of AppKit's, and the list of strings the first of them is for.
        unsafe {
            board.setPropertyList_forType(&files, NSFilenamesPboardType);
            board.setString_forType(&NSString::from_str(&paths.join("\n")), NSPasteboardTypeString);
        }
    }

    /// The files that are on it, the Finder's or our own.
    #[cfg(target_os = "macos")]
    #[expect(deprecated, reason = "as it is imported")]
    pub fn clipboard_files(&self, _: &App) -> Vec<String> {
        // SAFETY: a constant of AppKit's.
        let files = self.board().propertyListForType(unsafe { NSFilenamesPboardType }).and_then(|files| files.downcast::<NSArray>().ok());
        files.map(|files| files.iter().filter_map(|file| file.downcast::<NSString>().ok()).map(|file| file.to_string()).collect()).unwrap_or_default()
    }

    #[cfg(not(target_os = "macos"))]
    pub fn clipboard_set_files(&mut self, paths: &[String], cx: &App) {
        let files = ExternalPaths(paths.iter().map(Into::into).collect());
        cx.write_to_clipboard(ClipboardItem { entries: vec![ClipboardEntry::ExternalPaths(files), ClipboardEntry::String(ClipboardString::new(paths.join("\n")))] });
    }

    #[cfg(not(target_os = "macos"))]
    pub fn clipboard_files(&self, cx: &App) -> Vec<String> {
        let entries = cx.read_from_clipboard().map(|item| item.entries).unwrap_or_default();
        let files = entries.into_iter().find_map(|entry| match entry {
            ClipboardEntry::ExternalPaths(files) => Some(files),
            _ => None,
        });
        files.map(|files| files.paths().iter().map(|path| path.to_string_lossy().into_owned()).collect()).unwrap_or_default()
    }

    /// Onto the clipboard with a secret's marks. The change count after it; None: it is there plainly.
    pub fn clipboard_secret(&mut self, text: &str, cx: &App) -> Option<i64> {
        #[cfg(target_os = "macos")]
        {
            let _ = cx;
            let board = self.board();
            board.clearContents();
            for mark in SECRET_MARKS {
                board.setData_forType(Some(&NSData::new()), &NSString::from_str(mark));
            }
            // SAFETY: a constant of AppKit's.
            board.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
            Some(board.changeCount() as i64)
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.clipboard_set(text, cx);
            None
        }
    }

    /// Clears the clipboard if it still has what `count` was the change count of: nothing copied since.
    pub fn clipboard_clear_if(&mut self, count: i64) {
        #[cfg(target_os = "macos")]
        {
            let board = self.board();
            if board.changeCount() as i64 == count {
                board.clearContents();
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = count; // (clipboard_secret gave none)
    }

    /// Opens a link in the user's default app. False: it was not.
    pub fn open_url(&mut self, url: &str, cx: &App) -> bool {
        if !may_open(url) {
            return false;
        }
        #[cfg(feature = "test-hooks")]
        url.clone_into(&mut self.opened);
        if self.hush("open", url) {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = cx;
            NSURL::URLWithString(&NSString::from_str(url)).is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
        }
        #[cfg(not(target_os = "macos"))]
        {
            cx.open_url(url);
            true
        }
    }

    /// Opens a file in the app that is for it.
    pub fn open_file(&mut self, path: &Path, cx: &App) {
        #[cfg(feature = "test-hooks")]
        {
            self.opened = path.to_string_lossy().into_owned();
        }
        if !self.hush("open", &path.to_string_lossy()) {
            cx.open_with_system(path);
        }
    }

    /// Shows a file or a folder in the Finder. False: there is none.
    pub fn reveal(&mut self, path: &str, cx: &App) -> bool {
        let there = Path::new(path);
        if !there.is_absolute() || there.symlink_metadata().is_err() {
            return false;
        }
        #[cfg(feature = "test-hooks")]
        path.clone_into(&mut self.revealed);
        if self.hush("reveal", path) {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            let _ = cx;
            let url = NSURL::fileURLWithPath(&NSString::from_str(path));
            NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
        }
        #[cfg(not(target_os = "macos"))]
        cx.reveal_path(there);
        true
    }

    /// One of the system's sounds by its name (BELL_SOUND_LABELS, src/core/notify.odin); one it does not
    /// have is a beep.
    pub fn sound(&mut self, name: &str) {
        if matches!(name, "" | "none") || self.hush("sound", name) {
            return;
        }
        #[cfg(target_os = "macos")]
        match NSSound::soundNamed(&NSString::from_str(name)) {
            Some(sound) => {
                sound.stop(); // (there is one of a name: from its start again)
                sound.play();
            }
            None => NSBeep(),
        }
    }

    /// The number on the Dock's icon; 0: none.
    pub fn badge(&mut self, count: usize) {
        if self.hush("badge", &count.to_string()) {
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(main) = MainThreadMarker::new() {
            NSApplication::sharedApplication(main).dockTile().setBadgeLabel((count > 0).then(|| NSString::from_str(&count.to_string())).as_deref());
        }
    }

    /// The frames of the windows are light or dark, whatever the system is. The app's own look is never set:
    /// it says what the system's is.
    pub fn wear(&mut self, mode: Appearance) {
        if self.hush("wear", mode.wire_name()) {
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(main) = MainThreadMarker::new() {
            // SAFETY: constants of AppKit's.
            let name = match mode {
                Appearance::System => None,
                Appearance::Light => Some(unsafe { NSAppearanceNameAqua }),
                Appearance::Dark => Some(unsafe { NSAppearanceNameDarkAqua }),
            };
            let look = name.and_then(NSAppearance::appearanceNamed);
            for window in NSApplication::sharedApplication(main).windows() {
                window.setAppearance(look.as_deref());
            }
        }
    }

    /// Shows a notification. GPUI does it beside this thread, and not at all outside of a bundle. `active`:
    /// Deckhand is in front, where only what is asked for always (`meta.front`) shows.
    pub fn notify(&mut self, title: &str, body: &str, meta: &NotifyMeta, conversation: &str, active: bool, cx: &App) {
        if active && !meta.front {
            return;
        }
        self.notified += 1;
        if self.hush(if meta.front { "notify (front)" } else { "notify" }, &format!("{title} - {body}")) {
            return;
        }
        let about = About::of(meta, body, &self.core, conversation);
        let tag = about.tag(&format!("{}.{}", std::process::id(), self.notified));
        cx.show_system_notification(SystemNotification { tag, title: title.to_owned().into(), body: body.to_owned().into(), actions: about.actions() });
    }

    #[cfg(all(test, target_os = "macos"))]
    pub fn clipboard(&self) -> (Option<String>, Vec<String>) {
        let board = self.board();
        // SAFETY: a constant of AppKit's.
        let text = board.stringForType(unsafe { NSPasteboardTypeString }).map(|s| s.to_string());
        (text, board.types().map(|types| types.iter().map(|t| t.to_string()).collect()).unwrap_or_default())
    }
}

#[cfg(target_os = "macos")]
impl Drop for Machine {
    fn drop(&mut self) {
        if let Some(board) = self.own_board.get() {
            // SAFETY: made by this one, and nobody uses it after. The method takes nothing and gives nothing.
            let _: () = unsafe { objc2::msg_send![&**board, releaseGlobally] };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui_kit::{HeadlessAppContext, NoopTextSystem};

    use super::*;

    fn quietly(act: impl FnOnce(&mut Machine, &App)) -> Machine {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let mut machine = Machine::new(true);
        cx.update(|cx| act(&mut machine, cx));
        machine
    }

    #[test]
    fn only_web_and_mail_links_leave_the_app() {
        for url in ["http://a.test", "https://a.test/x?y#z", "HTTPS://A.test", "mailto:me@a.test"] {
            assert!(may_open(url), "{url}");
        }
        let refused = [
            "",
            "https",
            "https:",
            "a.test",
            "/etc/passwd",
            "file:///etc/passwd",
            "FILE:///x",
            "javascript:alert(1)",
            "data:text/html,x",
            "ssh://a.test",
            "x-apple.systempreferences:",
            "vscode://file/x",
        ];
        for url in refused.into_iter().chain([" https://a.test", "https://a.test/\nfile:///x", "java\tscript:x", "https://a.test\0"]) {
            assert!(!may_open(url), "{url:?}");
        }
        let machine = quietly(|m, cx| {
            assert!(m.open_url("https://a.test", cx));
            assert!(!m.open_url("file:///etc/passwd", cx));
        });
        assert_eq!(machine.did, ["open https://a.test"]);
    }

    #[test]
    fn a_quiet_machine_does_nothing_and_says_what_it_would() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap();
        let machine = quietly(|m, cx| {
            assert!(m.reveal(path, cx));
            assert!(!m.reveal(&format!("{path}/gone"), cx) && !m.reveal("", cx) && !m.reveal("src", cx));
            m.sound("Tink");
            m.sound("none");
            m.sound("");
            let always = NotifyMeta { front: true, ..Default::default() };
            m.notify("a", "in front", &NotifyMeta::default(), "", true, cx);
            m.notify("b", "behind", &NotifyMeta::default(), "", false, cx);
            m.notify("c", "always", &always, "", true, cx);
        });
        assert_eq!(machine.did, [format!("reveal {path}"), "sound Tink".into(), "notify b - behind".into(), "notify (front) c - always".into()]);
    }

    /// GPUI shows it, beside this thread; outside of a bundle, where macOS would end the process, it does
    /// not ask for it at all (vendor/gpui-fast-macos's system_notifications.rs).
    #[test]
    fn a_notification_is_shown_with_the_way_to_what_it_is_about() {
        let cx = gpui_kit::TestAppContext::single();
        cx.update(|cx| {
            cx.set_app_identity(APP_ID, "Deckhand");
            let mut machine = Machine::new(false);
            machine.notify("Fix login", "waits for you", &NotifyMeta { session_id: 3, kind: "waiting".into(), ..Default::default() }, "p", false, cx);
            machine.notify("Done", "", &NotifyMeta::default(), "", false, cx);
            let asks = NotifyMeta { session_id: 3, tab_id: 7, action_item_id: "q|1".into(), action_item_rev: 2, ..Default::default() };
            machine.notify("Which one?", "", &asks, "p", false, cx);
            machine.notify("Whose?", "", &asks, "", false, cx);
            machine.notify("Nightly", "", &NotifyMeta { job_id: "j".into(), ..Default::default() }, "", false, cx);
        });
        let shown: Vec<_> = cx.shown_system_notifications().into_iter().map(|n| (n.title.to_string(), SystemNotification::thread_of(&n.tag).unwrap().0.to_owned(), n.actions)).collect();
        let (open, reply) = (SystemNotificationAction { id: "open".into(), label: "Open".into() }, SystemNotificationAction::with_input("reply", "Reply", "Type a reply…"));
        let asks = if cfg!(target_os = "macos") { vec![reply, open.clone()] } else { vec![open.clone()] };
        let want = [
            ("Fix login".into(), "deckhand.session.3".into(), vec![open.clone()]),
            ("Done".into(), "deckhand.general".into(), vec![]),
            ("Which one?".into(), "deckhand.session.3".into(), asks),
            ("Whose?".into(), "deckhand.session.3".into(), vec![open.clone()]), // no reply without its conversation
            ("Nightly".into(), "deckhand.jobs".into(), vec![open]),
        ];
        assert_eq!(shown, want);
    }

    #[test]
    fn a_tag_says_what_its_notification_is_about() {
        let meta = NotifyMeta { session_id: 3, tab_id: 7, kind: "waiting".into(), ..Default::default() };
        let (one, two) = (About::of(&meta, "Waiting for you: Which?", "c", "p").tag("1"), About::of(&meta, "Waiting for you: Which?", "c", "p").tag("2"));
        assert_ne!(one, two, "neither takes the other's place");
        assert_eq!(About::of_tag(&one), Some(About { core: "c".into(), session: 3, tab: 7, conversation: "p".into(), kind: "waiting".into(), ..Default::default() }));
        let asks = NotifyMeta { action_item_id: "q|1".into(), action_item_rev: 2, ..meta };
        let about = About::of_tag(&About::of(&asks, "Waiting for you: Which?", "c", "p").tag("1")).unwrap();
        assert_eq!((about.item.as_str(), about.rev), ("q|1", 2));
        let unsaid = NotifyMeta { action_item_rev: 0, ..asks };
        assert_eq!(About::of_tag(&About::of(&unsaid, "Waiting for you: Which?", "c", "p").tag("1")).unwrap().item, "", "no revision to hold an answer to");
        let job = NotifyMeta { job_id: "a|b".into(), kind: "error".into(), ..Default::default() };
        assert_eq!(About::of_tag(&About::of(&job, "Waiting for you: Which?", "c", "").tag("1")).unwrap().kind, "job");
        assert_eq!([About::of_tag(""), About::of_tag("3|7|waiting|1"), About::of_tag(&SystemNotification::tag_in("", "c|x|1|k|1|0||"))], [None, None, None]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_secret_is_marked_and_cleared_only_while_it_is_there() {
        quietly(|m, cx| {
            let count = m.clipboard_secret("token", cx).unwrap();
            let (text, types) = m.clipboard();
            assert_eq!(text.as_deref(), Some("token"));
            assert!(SECRET_MARKS.iter().all(|mark| types.iter().any(|t| t == mark)), "{types:?}");

            m.clipboard_clear_if(count - 1);
            assert_eq!(m.clipboard().0.as_deref(), Some("token"), "another's count");
            // the user copied something since, be it the same words
            m.clipboard_set("token", cx);
            assert!(!m.clipboard().1.iter().any(|t| SECRET_MARKS.contains(&t.as_str())), "what is copied after it is no secret");
            m.clipboard_clear_if(count);
            assert_eq!(m.clipboard().0.as_deref(), Some("token"));

            let count = m.clipboard_secret("token", cx).unwrap();
            m.clipboard_clear_if(count);
            assert_eq!(m.clipboard(), (None, vec![]));
        });
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn copied_files_are_files_to_the_finder_and_paths_to_a_text_field() {
        quietly(|m, cx| {
            assert!(m.clipboard_files(cx).is_empty());
            let files = ["/p/a b.txt".to_string(), "/p/src/é.rs".to_string()];
            m.clipboard_set_files(&files, cx);
            assert_eq!(m.clipboard_files(cx), files);
            let (text, types) = m.clipboard();
            assert_eq!(text.as_deref(), Some("/p/a b.txt\n/p/src/é.rs"));
            assert!(types.iter().any(|t| t == "public.file-url"), "what the Finder reads: {types:?}");
            m.clipboard_set("words", cx);
            assert!(m.clipboard_files(cx).is_empty(), "other things were copied since");
        });
    }

    /// A release's plist gives its version, and what scripts/bundle-app.sh writes gives none: as the core
    /// reads them (update_env_find), or a development build would raise its window floor.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_version_is_the_bundles() {
        let version = |plist: Option<&str>| {
            let dir = tempfile::tempdir().unwrap();
            let app = dir.path().join("Some.app");
            std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
            if let Some(version) = plist {
                let plist = format!(
                    "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>dev.test.{}</string><key>CFBundleShortVersionString</key><string>{version}</string></dict></plist>",
                    version.len()
                );
                std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
            }
            bundle_version(&NSBundle::bundleWithPath(&NSString::from_str(app.to_str().unwrap())).unwrap())
        };
        assert_eq!(version(Some("0.9.6")), "0.9.6");
        assert_eq!(version_parse(&version(Some("1.20.3"))).unwrap().to_string(), "1.20.3");
        let script = include_str!("../../scripts/bundle-app.sh");
        let (_, rest) = script.split_once("<key>CFBundleShortVersionString</key><string>").unwrap();
        let dev = rest.split_once('<').unwrap().0;
        for none in [Some(dev), Some("1.2.3-rc1"), Some(""), None] {
            assert_eq!(version(none), "", "{none:?}");
        }
        assert_eq!(app_version(), "", "a test is no release");
        assert_eq!([about("1.2.3"), about("")], ["Deckhand 1.2.3", "Deckhand (development build)"]);
    }

    /// A quit event as the Dock and scripts send it is held, one with a reason (a logout) or another event is
    /// not; and AppKit finds the answer in a delegate that had none. (Without an event it is the app's own end.)
    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_plain_quit_from_outside_waits() {
        use objc2::{class, msg_send, runtime::AnyObject, runtime::ClassBuilder};
        let code = |code: &[u8; 4]| u32::from_be_bytes(*code);
        let event = |id: &[u8; 4], why: bool| unsafe {
            let nothing = std::ptr::null_mut::<AnyObject>();
            let event: *mut AnyObject =
                msg_send![class!(NSAppleEventDescriptor), appleEventWithEventClass: code(b"aevt"), eventID: code(id), targetDescriptor: nothing, returnID: -1i16, transactionID: 0i32];
            if why {
                let reason: *mut AnyObject = msg_send![class!(NSAppleEventDescriptor), descriptorWithEnumCode: code(b"logo")];
                let _: () = msg_send![event, setAttributeDescriptor: reason, forKeyword: code(b"why?")];
            }
            is_plain_quit(&*event)
        };
        assert_eq!([event(b"quit", false), event(b"quit", true), event(b"oapp", false)], [true, false, false]);

        let class = ClassBuilder::new(c"DeckhandTestDelegate", class!(NSObject)).unwrap().register();
        assert!(hold_quit_events(class));
        assert!(!hold_quit_events(class), "one that has its own keeps it");
        let now: usize = unsafe {
            let delegate: *mut AnyObject = msg_send![class, new];
            msg_send![delegate, applicationShouldTerminate: std::ptr::null_mut::<AnyObject>()]
        };
        assert_eq!(now, 1);
    }
}
