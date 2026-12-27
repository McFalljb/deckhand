//! Browser and app tabs. The tab is the core's, and what is in it the window's: the core asks the window of this machine, and believes an
//! answer only for what it asked about.
//!
//! `browser` has the commands of browser tabs, `route` says whose a tab is and what an answer counts for, and `pages` what is known of a page.

mod browser;
mod pages;
#[cfg(test)]
mod proofs;
mod route;

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::TabId,
    message::{AppDoor, AppStarts, TabNews, ToApp},
};

use crate::{
    engine::{Cx, LinkId, above, command::stubs, links},
    model::{self, Domain, Model, rows::state},
    sessions,
};

pub use pages::in_tabs;

state! {
    pub struct TabHost {
        pages: Kept<TabId, pages::Page> = "browser_pages",
        /// Those that the window has open.
        open: Live<TabId, pages::Open>,
    }
}
#[derive(Debug)]
pub enum News {}
impl TabHost {
    fn page(&self, tab: TabId) -> Result<&pages::Page, Refusal> {
        self.pages.get(&tab).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("Nothing is known of the page in {tab}.")))
    }
}
impl Domain for TabHost {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(sessions::News::TabClosed(tab)) = news.of() {
            cx.model[TabHost].pages.remove(tab);
            cx.model[TabHost].open.remove(tab);
        }
        // Its pages go with a window. The next one counts its reports anew.
        if let Some(links::News::Went(link)) = news.of() {
            cx.model[TabHost].open.remove_each(|_, open| open.link == *link);
        }
    }
    fn check(model: &Model) {
        pages::check(model);
    }
}

/// What it does for the engine.
pub const FOR_ENGINE: above::Apps = above::Apps { door, app_said, report, starts, to_app };
/// Where the program of an app tab draws. `None`: its window hasn't said it yet, or not which program that is. Until it has,
/// the app's hello waits for its answer.
pub fn door(_model: &Model, _tab: TabId) -> Option<AppDoor> {
    #[cfg(any(test, feature = "sim"))]
    return crate::probe::door(_model, _tab);
    #[cfg(not(any(test, feature = "sim")))]
    None
}
/// An app's program said something, after its hello was answered. It is a line of its own protocol
/// (`deckhand_protocol::bridge`), and nothing of it was read yet.
pub fn app_said(_cx: &mut Cx<'_>, _from: LinkId, _tab: TabId, _line: &[u8]) {
    #[cfg(any(test, feature = "sim"))]
    crate::probe::app_said(_cx, _from, _tab, _line);
}
/// The window is about to start an app, and waits for `app.env`.
pub fn starts(_: &mut Cx<'_>, _: AppStarts) {}
/// The window has a line for the app.
pub fn to_app(_: &mut Cx<'_>, _: ToApp) {}
/// The window tells what became of a page, or of an app.
pub fn report(cx: &mut Cx<'_>, it: TabNews) {
    match it {
        TabNews::Page(it) => pages::report(cx, it),
        TabNews::Popup(it) => route::popup(cx, &it),
        TabNews::App(_) | TabNews::Files(_) => {}
    }
}

stubs! {
    TabHost;
    pages: AppOpen AppList AppRestart AppInput AppEvents AppCall AppScreenshot AppInspect;
}
