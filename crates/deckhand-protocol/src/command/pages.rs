//! Web pages and app tabs. All of it happens in the window of the machine the tab is on; what a page or an
//! app says is somebody else's text.

use crate::{
    id::{DownloadId, SessionId, TabId},
    macros::{args, choice, union, wire},
    text::{FileArg, HostPath, Line, Text},
};

args! {
    pub struct BrowserOpen { url: Line ; session: SessionId }
    pub struct BrowserNavigate { tab: TabId, url: Line }
    pub struct BrowserBack { tab: TabId }
    pub struct BrowserForward { tab: TabId }
    pub struct BrowserReload { tab: TabId }
    pub struct BrowserStop { tab: TabId }
    pub struct BrowserTabs { ; session: SessionId }
    pub struct BrowserRead { tab: TabId ; mode: ReadMode, selector: Line, max_chars: u32 }
    pub struct BrowserScreenshot { tab: TabId ; rect: Rect }
    pub struct BrowserWait { tab: TabId, until: PageEvent ; timeout_ms: u32 }
    pub struct BrowserConsole { tab: TabId ; after: u64, limit: u32 }
    pub struct BrowserNetwork { tab: TabId ; after: u64, limit: u32 }
    pub struct BrowserClick { tab: TabId, at: Target ; button: MouseButton, double: bool, modifiers: Vec<Modifier> }
    pub struct BrowserHover { tab: TabId, at: Target }
    pub struct BrowserType { tab: TabId, text: Text ; selector: Line, clear: bool, submit: bool }
    /// Chords with a space between them: `Shift+Tab Enter`.
    pub struct BrowserPress { tab: TabId, keys: Line ; selector: Line }
    pub struct BrowserScroll { tab: TabId ; at: Target, dx: i32, dy: i32 }
    pub struct BrowserSelect { tab: TabId, selector: Line, option: Line }
    pub struct BrowserUpload { tab: TabId, selector: Line, paths: Vec<FileArg> }
    pub struct BrowserZoom { tab: TabId, step: ZoomStep }
    pub struct BrowserFind { tab: TabId, text: Line ; back: bool }
    pub struct BrowserFindClose { tab: TabId }
    pub struct BrowserEdit { tab: TabId, action: EditAction }
    pub struct BrowserDevtools { tab: TabId ; at: Point, close: bool }
    pub struct BrowserOpenOutside { tab: TabId }
    pub struct BrowserDownload { download: DownloadId, action: DownloadAction }
    pub struct BrowserAnswerDialog { tab: TabId, accept: bool ; text: Text }
    pub struct BrowserAnswerPermission { tab: TabId, allow: bool }
    pub struct BrowserAnswerPopup { tab: TabId, open: bool }
    pub struct BrowserAnswerUpload { tab: TabId, allow: bool }
    /// Ends everything agents do in the tab.
    pub struct BrowserStopAgent { tab: TabId }
    /// `on`: the user has the tab, and agents wait. Off: they may go on.
    pub struct BrowserTakeOver { tab: TabId, on: bool }

    pub struct Rect { x: f64, y: f64, w: f64, h: f64 }
    pub struct Point { x: f64, y: f64 }
    pub struct AtSelector { selector: Line }
    pub struct LoadedEvent {}
    pub struct SelectorEvent { selector: Line }
    pub struct TextEvent { text: Line }
    pub struct UrlEvent { url: Line }
}
choice! {
    pub enum ReadMode { Text, Outline, Html }
    pub enum MouseButton { Left, Middle, Right }
    pub enum Modifier { Alt, Control, Meta, Shift }
    pub enum ZoomStep { In, Out, Reset }
    pub enum EditAction { Undo, Redo, Cut, Copy, Paste, SelectAll }
    pub enum DownloadAction { Accept, Refuse, Cancel, Open, Reveal, Clear }
    pub enum LogLevel { Debug, Info, Warning, Error }
}
union! {
    "kind"
    /// Where in a page. A selector can be a reference from an outline: `ref=e12`.
    pub enum Target {
        Selector(AtSelector) = "selector",
        Point(Point) = "point",
    }
    "kind"
    pub enum PageEvent {
        Loaded(LoadedEvent) = "loaded",
        Selector(SelectorEvent) = "selector",
        Text(TextEvent) = "text",
        Url(UrlEvent) = "url",
    }
}
wire! {
    pub struct BrowserTabsReply { tabs: Vec<BrowserTabRow> }
    pub struct BrowserTabRow { tab: TabId, session: SessionId, title: String, url: String, loading: bool, on_screen: bool, comments: u32 }
    pub struct BrowserReadReply { mode: ReadMode, url: String, title: String, text: String, chars: u64, truncated: bool, frames: u32 }
    pub struct PageLogReply { entries: Vec<PageLogRow>, next: u64 }
    pub struct PageLogRow { seq: u64, level: LogLevel, text: String ; source: String }
    pub struct PageNetworkReply { entries: Vec<PageRequestRow>, next: u64 }
    pub struct PageRequestRow { seq: u64, method: String, url: String, kind: String, done: bool, failed: bool ; status: u16, mime: String }
    /// What an action hit, and what the page did.
    pub struct PageActionReply { url: String, navigated: bool, loading: bool ; hit: PageHit, download: DownloadId, popup: TabId, dialog: String }
    pub struct PageHit { role: String, name: String, tag: String ; reference: String }
    pub struct ScreenshotReply { path: HostPath, width: u32, height: u32, bytes: u64, scale: f64, on_screen: bool }
}

args! {
    /// One of the project's apps by `name`, or a program by `argv` that nobody saves.
    pub struct AppOpen { app: AppChoice ; session: SessionId, title: Line }
    pub struct AppList { ; session: SessionId }
    pub struct AppRestart { tab: TabId }
    /// Events as the app protocol has them.
    pub struct AppInput { tab: TabId, events: Vec<serde_json::Value> }
    pub struct AppEvents { tab: TabId, topic: Line ; after: u64, limit: u32 }
    /// The methods are the app's own: `tab.describe` lists them.
    pub struct AppCall { tab: TabId, method: Line ; params: serde_json::Value, timeout_ms: u32 }
    pub struct AppScreenshot { tab: TabId ; rect: Rect }
    pub struct AppInspect { tab: TabId, on: bool }

    pub struct ListedApp { name: Line }
    pub struct OneOffApp { argv: Vec<String> ; folder: FileArg }
}
union! {
    "kind"
    pub enum AppChoice {
        Listed(ListedApp) = "listed",
        OneOff(OneOffApp) = "one_off",
    }
}
wire! {
    pub struct AppListReply { session: SessionId, apps: Vec<AppRow> }
    /// `folder`: of the list that declares it, where it runs.
    pub struct AppRow { name: Line, argv: Vec<String>, folder: HostPath }
    pub struct AppEventsReply { events: Vec<AppEventRow>, next: u64 }
    pub struct AppEventRow { seq: u64, event: serde_json::Value }
    pub struct AppCallReply { result: serde_json::Value }
}
