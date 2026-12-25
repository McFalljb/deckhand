//! Web pages and app tabs. All of it happens in the window of the machine the tab is on; what a page or an
//! app says is somebody else's text.

use std::collections::BTreeMap;

use crate::{
    activity::NonEmpty,
    id::{AskId, DownloadId, SessionId, TabId},
    json::Json,
    limits::APP_PARAMS_BYTES_MAX,
    macros::{args, checked, choice, union, wire},
    number::{Count, Positive},
    text::{FileArg, Line, SomeLine, SomeText, Text, WebAddress},
    which::{OneSession, OrAll},
};

args! {
    pub struct BrowserOpen { url: WebAddress ; session: SessionId }
    pub struct BrowserNavigate { tab: TabId, url: WebAddress }
    pub struct BrowserBack { tab: TabId }
    pub struct BrowserForward { tab: TabId }
    pub struct BrowserReload { tab: TabId }
    pub struct BrowserStop { tab: TabId }
    /// Without `which`: those of the caller's own session.
    pub struct BrowserTabs { ; which: OrAll<OneSession> }
    pub struct BrowserRead { tab: TabId ; mode: ReadMode, selector: SomeLine, max_chars: Positive }
    pub struct BrowserScreenshot { tab: TabId ; rect: Rect }
    pub struct BrowserWait { tab: TabId, until: PageEvent ; timeout_ms: Positive }
    pub struct BrowserConsole { tab: TabId ; after: Count, limit: Positive }
    pub struct BrowserNetwork { tab: TabId ; after: Count, limit: Positive }
    pub struct BrowserClick { tab: TabId, at: Target ; button: MouseButton, double: bool, modifiers: Vec<Modifier> }
    pub struct BrowserHover { tab: TabId, at: Target }
    pub struct BrowserSelect { tab: TabId, selector: SomeLine, option: PageOption }
    pub struct BrowserUpload { tab: TabId, selector: SomeLine, paths: NonEmpty<FileArg> }
    pub struct BrowserZoom { tab: TabId, step: ZoomStep }
    pub struct BrowserFind { tab: TabId, text: Line ; back: bool }
    pub struct BrowserFindClose { tab: TabId }
    pub struct BrowserEdit { tab: TabId, action: EditAction }
    pub struct BrowserDevtools { tab: TabId ; at: Point, close: bool }
    pub struct BrowserOpenOutside { tab: TabId }
    pub struct BrowserDownload { download: DownloadId, action: DownloadAction }
    /// The answers to what a page asks: which question, as the view has it. An earlier one is `gone`.
    pub struct BrowserAnswerDialog { tab: TabId, ask: AskId, accept: bool ; text: Text }
    pub struct BrowserAnswerPermission { tab: TabId, ask: AskId, allow: bool }
    pub struct BrowserAnswerPopup { tab: TabId, ask: AskId, open: bool }
    pub struct BrowserAnswerUpload { tab: TabId, ask: AskId, allow: bool }
    /// Ends everything agents do in the tab.
    pub struct BrowserStopAgent { tab: TabId }
    /// `on`: the user has the tab, and agents wait. Off: they may go on.
    pub struct BrowserTakeOver { tab: TabId, on: bool }

    /// By the text a person reads, or by the value the page gives it.
    pub struct OptionLabel { label: SomeText }
    pub struct OptionValue { value: String }
    pub struct AtSelector { selector: SomeLine }
    pub struct LoadedEvent {}
    pub struct SelectorEvent { selector: SomeLine }
    pub struct TextEvent { text: SomeLine }
    pub struct UrlEvent { url: WebAddress }
}
checked! {
    /// An empty text only empties the field (`clear`). Whoever does it never says the text again, in no refusal of it and in no
    /// detail: what came of a request can be asked for by another program than the one that typed it, and that one can't know
    /// what to leave out.
    pub struct BrowserType { tab: TabId, text: Text ; selector: SomeLine, clear: bool, submit: bool }
    /// Chords with a space between them: `Shift+Tab Enter`.
    pub struct BrowserPress { tab: TabId, keys: SomeLine ; selector: SomeLine }
    /// By so much, or until `at` is in sight, or both: what is at `at` is what scrolls.
    pub struct BrowserScroll { tab: TabId ; at: Target, dx: f64, dy: f64 }
    pub struct Rect { x: f64, y: f64, w: f64, h: f64 }
    /// In pixels, from the left and the top of what is shown.
    pub struct Point { x: f64, y: f64 }
}
impl BrowserType {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.text.as_str().is_empty() && self.clear != Some(true) { Err("`text`: empty, which goes only with `clear`") } else { Ok(()) }
    }
}
impl BrowserPress {
    /// (`+` is a key, too)
    pub fn check(&self) -> Result<(), &'static str> {
        let whole = |chord: &str| chord == "+" || chord.split('+').all(|key| !key.is_empty());
        if self.keys.as_str().split_whitespace().all(whole) { Ok(()) } else { Err("`keys`: a key is missing beside a `+`. Chords are like Shift+Tab, with a space between two") }
    }
}
impl BrowserScroll {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.at.is_some() || self.dx.is_some() || self.dy.is_some() { Ok(()) } else { Err("say how far to scroll, `dx` or `dy`, or to what") }
    }
}
impl Rect {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.w > 0.0 && self.h > 0.0 { Ok(()) } else { Err("a part of it has a width and a height over 0") }
    }
}
impl Point {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.x < 0.0 {
            Err("`x`: 0 or more")
        } else if self.y < 0.0 {
            Err("`y`: 0 or more")
        } else {
            Ok(())
        }
    }
}
choice! {
    pub enum ReadMode { Text, Outline, Html }
    pub enum MouseButton { Left, Middle, Right }
    pub enum Modifier { Alt, Control, Meta, Shift }
    pub enum ZoomStep { In, Out, Reset }
    pub enum EditAction { Undo, Redo, Cut, Copy, Paste, SelectAll }
    pub enum DownloadAction { Accept, Refuse, Cancel, Open, Reveal, Clear }
    pub enum LogLevel { Debug, Info, Warning, Error }
    pub enum PageState {
        Open, Opening,
        /// For one of the few pages that can be open at once.
        Waiting,
        /// Let go to make room. It loads again when it is shown.
        Unloaded,
        Closed, Crashed,
    }
    /// What Deckhand keeps of what a page does.
    pub enum PageLog { Console, Network }
}
union! {
    "kind"
    /// Where in a page. A selector can be a reference from an outline: `ref=e12`.
    pub enum Target {
        Selector(AtSelector) = "selector",
        Point(Point) = "point",
    }
    "by"
    pub enum PageOption {
        Label(OptionLabel) = "label",
        Value(OptionValue) = "value",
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
    /// `recording`: which of its logs are kept now.
    pub struct BrowserTabRow { tab: TabId, session: SessionId, title: String, url: String, loading: bool, page: PageState, on_screen: bool, comments: u32, recording: Vec<PageLog> }
    pub struct BrowserReadReply { mode: ReadMode, url: String, title: String, text: String, chars: Count, truncated: bool, frames: u32 }
    pub struct BrowserWaitReply { waited_ms: Count }
    /// What a page says and asks for is only kept once somebody wants it, and for `seconds` after the last time.
    /// `began_now`: so nothing from before is here.
    pub struct PageRecording { on: bool, began_now: bool, seconds: u32 }
    /// `after`: only if there is more now. `next`: from where to ask again later (`catalogue::GoesOn`).
    pub struct PageLogReply { entries: Vec<PageLogRow>, next: Count, recording: PageRecording ; after: Count }
    pub struct PageLogRow { seq: Count, level: LogLevel, text: String ; source: String }
    pub struct PageNetworkReply { entries: Vec<PageRequestRow>, next: Count, recording: PageRecording ; after: Count }
    /// `failed`: why, and only if it did. What the server answered, `404` too, is a `status`.
    pub struct PageRequestRow { seq: Count, method: String, url: String, kind: String, done: bool ; failed: String, status: u16, mime: String }
    /// What an action hit, and what the page did. `download` and `dialog` wait for the user.
    pub struct PageAfter { url: String, navigated: bool, loading: bool ; hit: PageHit, download: DownloadId, popup: TabId, dialog: String, clipboard_changed: bool }
    pub struct PageHit { role: String, name: String, tag: String ; reference: String }
    /// `at`: where the pointer was, in the page as it is on the screen.
    pub struct PointerReply { page: PageAfter, at: Point }
    pub struct TypeReply { page: PageAfter, chars: Count, submitted: bool }
    /// `pressed`: how many of the chords.
    pub struct PressReply { page: PageAfter, pressed: u32 }
    /// `moved`: or it was at its end already.
    pub struct ScrollReply { page: PageAfter, scrolled_to: ScrolledTo, moved: bool }
    /// (a page that is read from right to left has its beginning at 0, and the rest below it)
    pub struct ScrolledTo { x: f64, y: f64 }
    pub struct SelectReply { page: PageAfter, chosen: String }
    /// `files`: by their names.
    pub struct UploadReply { page: PageAfter, files: Vec<String> }
    pub struct PopupReply { ; tab: TabId }
    /// `rect`: what of the page or app it shows, which can be less than was asked for.
    pub struct ScreenshotReply { path: FileArg, width: u32, height: u32, bytes: Count, scale: f64, rect: Rect, on_screen: bool }
    /// `seq` and `tick`: the frame, as the app counts them.
    pub struct AppScreenshotReply { picture: ScreenshotReply, seq: Count, tick: Count }
}

checked! {
    /// The methods are the app's own: `tab.describe` lists them. `params`: an object, which reaches the app
    /// exactly as it is written here.
    pub struct AppCall { tab: TabId, method: String ; params: Json, timeout_ms: Positive }
}
impl AppCall {
    /// Everything `app.call` refuses before the app hears of it. The app gets one line of JSON: `id`, `v`,
    /// `type` and then the fields of `params`.
    pub fn check(&self) -> Result<(), &'static str> {
        const OURS: [&str; 7] = ["tab.quit", "tab.visible", "tab.display", "hello", "result", "event", "input"];
        let plain = |c: char| c.is_ascii_alphanumeric() || "_.:/-".contains(c);
        if self.method.len() > 64 || !self.method.starts_with(|c: char| c.is_ascii_alphabetic()) || !self.method.chars().all(plain) {
            return Err("a method is 1 to 64 letters, digits, and _ . : / -, and starts with a letter");
        }
        if OURS.iter().any(|ours| ours.eq_ignore_ascii_case(&self.method)) {
            return Err("Deckhand sends this message itself, so it isn't a method that can be called");
        }
        let Some(params) = &self.params else { return Ok(()) };
        if params.text().len() > APP_PARAMS_BYTES_MAX {
            return Err("the params are over 256 KiB");
        }
        let fields: BTreeMap<String, Json> = params.read().map_err(|_| "`params`: an object, like {\"on\": true}")?;
        if fields.keys().any(|key| ["id", "v", "type"].contains(&key.as_str()) || key.contains('\0')) {
            return Err("the params can't have `id`, `v` or `type`, which are Deckhand's, nor a zero byte in a name");
        }
        Ok(())
    }
}
args! {
    /// One of the project's apps by `name`, or a program by `argv` that nobody saves.
    pub struct AppOpen { app: AppChoice ; session: SessionId, title: Line }
    pub struct AppList { ; session: SessionId }
    pub struct AppRestart { tab: TabId }
    pub struct AppEvents { tab: TabId, topic: SomeLine ; after: Count, limit: Positive }
    pub struct AppScreenshot { tab: TabId ; rect: Rect }
    pub struct AppInspect { tab: TabId, on: bool }

    pub struct ListedApp { name: SomeLine }
}
checked! {
    /// Events as the app protocol has them: each an object that says which `event` it is.
    pub struct AppInput { tab: TabId, events: NonEmpty<Json> }
    /// `argv`: a program and what it is started with.
    pub struct OneOffApp { argv: Vec<String> ; folder: FileArg }
}
impl AppInput {
    pub fn check(&self) -> Result<(), &'static str> {
        for event in self.events.as_slice() {
            let fields: BTreeMap<String, Json> = event.read().map_err(|_| "`events`: each is an object, like {\"event\": \"key\", \"action\": \"down\", \"key\": \"w\"}")?;
            if !fields.get("event").is_some_and(|event| event.read::<SomeLine>().is_ok()) {
                return Err("`events`: each says which one it is, like \"event\": \"key\"");
            }
            if fields.keys().any(|key| ["type", "v", "id", "source"].contains(&key.as_str())) {
                return Err("`events`: none can have a type, v, id or source, which are Deckhand's");
            }
        }
        Ok(())
    }
}
impl OneOffApp {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.argv.first().is_some_and(|program| !program.trim().is_empty()) { Ok(()) } else { Err("`argv`: it begins with a program") }
    }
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
    pub struct AppRow { name: Line, argv: Vec<String>, folder: FileArg }
    pub struct AppEventsReply { events: Vec<AppEventRow>, next: Count ; after: Count }
    pub struct AppEventRow { seq: Count, event: Json }
    /// What the app answered, as it wrote it. Its error is a refusal: `app_error`, with the same in its detail.
    pub struct AppCallReply { result: Json }
}
