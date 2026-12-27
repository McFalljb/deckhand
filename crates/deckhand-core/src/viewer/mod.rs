//! What a file, a change or a link opens: it finds the document and the tab for it.
//!
//! `changes` has the tabs that show what is changed in a checkout. What git says of that, and all that is done with it, is `workspace`'s.

mod changes;
mod files;
mod navigate;
#[cfg(test)]
mod proofs;

use deckhand_protocol::{
    command::files::CompareWith,
    id::TabId,
    table::Table,
    text::{FileArg, Line},
    view::{ChangesTab, DocTab, DocView, TabRow, TabShows},
};
use serde::{Deserialize, Serialize};

use crate::{
    docs::{self, Docs},
    engine::Cx,
    model::{self, Domain, Model, place::Place, rows::state},
    sessions::{self, Kind, Sessions},
    views::See,
    workspace::{self, For},
};

state! {
    pub struct Viewer {
        /// A tab keeps its place even while no client has its text open.
        pages: Kept<TabId, Page> = "viewer_pages",
        /// The checkout of each Changes tab.
        changes: Kept<TabId, workspace::InCheckout> = "changes_tabs",
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Viewer {
    fn start(cx: &mut Cx<'_>) {
        let pages: Vec<_> = cx.model[Viewer].pages.iter().map(|(tab, page)| (*tab, page.file.clone())).collect();
        for (tab, file) in pages {
            if cx.model[Sessions].tab(tab).is_ok_and(|row| row.kind == Kind::Doc) {
                docs::shows(cx, tab, file);
            }
        }
    }
    fn check(model: &Model) {
        for (tab, page) in model[Viewer].pages.iter() {
            assert!(model[Sessions].tab(*tab).ok().is_none_or(|row| row.kind == Kind::Doc));
            assert_eq!(page.view == DocView::Diff, page.compared_with.is_some());
            assert!(!page.source || page.view == DocView::Page);
            assert!(page.position.anchor.is_none() || page.position.line.is_none());
            assert!(page.position.column.is_none() || page.position.line.is_some());
        }
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(docs::News::Saved { doc, rev, .. }) = news.of() {
            cx.end(&rev.clone().map(drop), |step: &files::Saved| step.doc == *doc);
        }
        if let Some(sessions::News::TabClosed(tab)) = news.of() {
            cx.model[Viewer].pages.remove(tab);
            let of = cx.model[Viewer].changes.remove(tab);
            if let Some(of) = of.filter(|of| !cx.model[Viewer].changes.iter().any(|(_, it)| it.top == of.top)) {
                workspace::closes_changes(cx, &of.top);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Page {
    file: Place,
    view: DocView,
    compared_with: Option<CompareWith>,
    source: bool,
    wrap: Option<bool>,
    position: navigate::Position,
}
impl Page {
    fn shown_as(&self) -> DocView {
        if self.source { DocView::Editor } else { self.view }
    }
}

/// The path is only for somebody who may read it. In particular an ad hoc folder isn't a browser's.
pub fn in_tabs(see: &See<'_>, tabs: &mut Table<TabId, TabRow>) {
    let unavailable = |row: &mut TabRow| {
        row.title = Line::cleaned("Unavailable");
        FileArg::new("unavailable").expect("a name")
    };
    for (tab, page) in see.model[Viewer].pages.iter() {
        if let Some(row) = tabs.0.get_mut(tab) {
            let may = workspace::reach(see.model, see.who, &page.file, For::Read).is_ok();
            let path = if may { see.file(&page.file) } else { unavailable(row) };
            let doc = may.then(|| see.model[Docs].in_tab(*tab)).flatten();
            row.shows = TabShows::Doc(DocTab { view: page.shown_as(), compared_with: page.compared_with, path, doc });
        }
    }
    for (tab, checkout) in see.model[Viewer].changes.iter() {
        if let Some(row) = tabs.0.get_mut(tab) {
            let root = match workspace::reach(see.model, see.who, &checkout.folder, For::List) {
                Err(_) => unavailable(row),
                Ok(of) if workspace::reach(see.model, see.who, &checkout.top, For::List).is_ok_and(|top| top.at <= of.at) => see.file(&checkout.top),
                Ok(of) => see.file(of.root.as_ref().map_or(&checkout.folder, |it| &it.folder)),
            };
            row.shows = TabShows::Changes(ChangesTab { root });
        }
    }
}
