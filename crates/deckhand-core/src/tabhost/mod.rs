//! Which window hosts a browser or app tab, and the commands that reach into one.

use deckhand_protocol::{
    id::TabId,
    message::{AppDoor, TabNews, ToApp},
    table::Table,
    view::TabRow,
};

#[cfg(any(test, feature = "sim"))]
use deckhand_protocol::text::{Line, Secret};

use crate::{
    engine::{Cx, above, command::stubs},
    model::{Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct TabHost {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for TabHost {}

/// What it does for the engine.
pub const FOR_ENGINE: above::Apps = above::Apps { door, app_said, report, starts, to_app };
/// Where the program of an app tab draws. `None`: its window hasn't said it yet, or not which program that is. Until it has,
/// the app's hello waits for its answer.
pub fn door(_model: &Model, _tab: TabId) -> Option<AppDoor> {
    #[cfg(any(test, feature = "sim"))]
    if let Some(service) = _model[crate::probe::Probe].row(&format!("door {_tab}")) {
        return Some(AppDoor { service: Line::new(service).expect("a line"), key: Secret::new("0f"), device: 7.into(), fps: 120, scale: 2.0 });
    }
    None
}
/// An app's program said something, after its hello was answered. It is a line of its own protocol
/// (`deckhand_protocol::bridge`), and nothing of it was read yet.
pub fn app_said(_cx: &mut Cx<'_>, _tab: TabId, _line: &[u8]) {
    #[cfg(any(test, feature = "sim"))]
    {
        let before = _cx.model[crate::probe::Probe].live("app said").unwrap_or_default().to_string();
        _cx.model[crate::probe::Probe].set_live("app said", &format!("{before}{_tab}: {}\n", String::from_utf8_lossy(_line)));
    }
}
/// The window is about to start an app, and waits for `app.env`.
pub fn starts(_: &mut Cx<'_>, _: TabId) {}
/// The window has a line for the app.
pub fn to_app(_: &mut Cx<'_>, _: ToApp) {}
/// The window tells what became of a page, or of an app.
pub fn report(_: &mut Cx<'_>, _: TabNews) {}

/// What a page or an app shows.
pub fn in_tabs(_: &See<'_>, _: &mut Table<TabId, TabRow>) {}

stubs! {
    pages: BrowserOpen BrowserNavigate BrowserBack BrowserForward BrowserReload BrowserStop BrowserTabs BrowserRead BrowserScreenshot BrowserWait
        BrowserConsole BrowserNetwork BrowserClick BrowserHover BrowserType BrowserPress BrowserScroll BrowserSelect BrowserUpload BrowserZoom BrowserFind
        BrowserFindClose BrowserEdit BrowserDevtools BrowserOpenOutside BrowserDownload BrowserAnswerDialog BrowserAnswerPermission BrowserAnswerPopup
        BrowserAnswerUpload BrowserStopAgent BrowserTakeOver AppOpen AppList AppRestart AppInput AppEvents AppCall AppScreenshot AppInspect;
    desk: TerminalOpenLink;
}
