//! Which window hosts a browser or app tab, and the commands that reach into one.

use deckhand_protocol::{
    id::TabId,
    message::{AppDoor, TabNews},
    table::Table,
    view::TabRow,
};

use crate::{
    engine::{Cx, command::stubs},
    model::{Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct TabHost {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for TabHost {}

/// What a new link of an app's program is told: where its window listens.
pub fn door(_: &Model, _: TabId) -> Option<AppDoor> {
    None
}
/// An app's program said something. It speaks the app protocol, so nothing of it was read yet.
pub fn app_said(_: &mut Cx<'_>, _: TabId, _: &[u8]) {}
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
