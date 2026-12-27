//! Browser and app tabs. The tab is the core's, and what is in it the window's: the core asks the window of this machine, and believes an
//! answer only for what it asked about.
//!
//! `browser` has the commands of browser tabs, `route` says whose a tab is and what an answer counts for, and `pages` what is known of a page.
//! `lists` resolves app launches, `apps` owns their tabs and window calls, and `bridge` binds each program to its start.

mod apps;
mod bridge;
mod browser;
mod lists;
mod pages;
#[cfg(test)]
mod proofs;
mod route;

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::TabId,
    message::TabNews,
    table::Table,
    view::TabRow,
};

use crate::{
    engine::{Cx, above, links},
    model::{self, Domain, Model, rows::state},
    sessions,
    views::See,
};

pub use route::plugin_page;

pub fn in_tabs(see: &See<'_>, rows: &mut Table<TabId, TabRow>) {
    pages::in_tabs(see, rows);
    apps::in_tabs(see, rows);
}

state! {
    pub struct TabHost {
        apps: Live<TabId, apps::App>,
        topics: Live<(TabId, String), bridge::Events>,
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
    fn start(cx: &mut Cx<'_>) {
        apps::forget(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(sessions::News::TabClosed(tab)) = news.of() {
            bridge::closed(cx, *tab);
            cx.model[TabHost].pages.remove(tab);
            cx.model[TabHost].open.remove(tab);
        }
        if let Some(it) = news.of() {
            bridge::links(cx, it);
        }
        // Its pages go with a window. The next one counts its reports anew.
        if let Some(links::News::Went(link)) = news.of() {
            cx.model[TabHost].open.remove_each(|_, open| open.link == *link);
        }
    }
    fn check(model: &Model) {
        pages::check(model);
        bridge::check(model);
    }
}

/// What it does for the engine.
pub const FOR_ENGINE: above::Apps = above::Apps { door: bridge::door, app_said: bridge::app_said, report, starts: bridge::starts, to_app: bridge::to_app };
/// The window tells what became of a page, or of an app.
pub fn report(cx: &mut Cx<'_>, it: TabNews) {
    match it {
        TabNews::Page(it) => pages::report(cx, it),
        TabNews::Popup(it) => route::popup(cx, &it),
        TabNews::App(it) => bridge::report(cx, it),
        TabNews::Files(_) => {}
    }
}
