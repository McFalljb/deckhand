//! Documents and the folders that `workspace` has: who gets at one, and what is said of those in a folder that goes.

use deckhand_protocol::command::desk::{ConfirmAccept, WorkspaceForget};

use super::{super::docs, *};
use crate::workspace::{
    self,
    testing::{files, looks, projects},
};

/// It is judged by where it leads, by the worker that reads it: v1's `refuse_doc`. One that is open already gives nothing away either.
#[test]
fn a_document_is_opened_only_where_its_name_leads() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    projects(&mut desk, ["/w/site"]);
    disk.put("/w/else/a.txt", "a");
    disk.link("/w/site/out.txt", "/w/else/a.txt");
    disk.put("/w/site/.env", "KEY=1");
    let site = Place::new("/w/site").unwrap();
    desk.does(|cx| cx.show_folder(&site));
    let handle = desk.model().engine.handle(&site).unwrap();
    let opens = |path: &str| DocOpen { target: DocTarget::Path(DocAtPath { path: FileArg::new(path).unwrap() }), attach: Some(true), interactive: None };
    let reads = |desk: &mut Desk, who: &mut Someone, path: &str| {
        desk.hears(who);
        desk.asks(who, opens(path));
        if desk.is_at_work("Reads") {
            desk.works("Reads");
        }
        let last = desk.hears_until(who, |message| matches!(message, CoreMessage::Finished(_) | CoreMessage::Result(ResultMessage { result: Said::Final(_), .. }))).pop().unwrap();
        let (CoreMessage::Finished(Finished { answer, .. }) | CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. })) = last else { panic!("{last:?}") };
        answer.read::<DocOpen>().map(|reply| (reply.doc, String::from_utf8(desk.bytes(who.link, &reply.text)).unwrap())).map_err(|why| why.code())
    };
    let (mut window, mut browser) = (desk.window(), desk.browser());
    for (name, says, why) in [("out.txt", "a", ErrorCode::OutsideProject), (".env", "KEY=1", ErrorCode::CredentialsFile)] {
        let theirs = format!("{handle}/{name}");
        assert_eq!(reads(&mut desk, &mut browser, &theirs), Err(why), "{name}: nobody has it open");
        let (doc, text) = reads(&mut desk, &mut window, &format!("/w/site/{name}")).unwrap();
        assert_eq!(text, says);
        assert_eq!(reads(&mut desk, &mut browser, &theirs), Err(why), "{name}: the user here has it open");
        let change = DocChange { at: 0_u32.into(), delete: 0_u32.into(), insert: "x".into() };
        let edit = DocEdit { doc, base_rev: 0_u32.into(), changes: vec![change], group: None };
        desk.asks(&mut browser, edit.clone());
        assert_eq!(desk.answer(&mut browser), Heard::Refused(why), "{name}: its id is no way in");
        let who = desk.caller(&browser).unwrap();
        assert!(docs(&See { model: desk.model(), who: &who, client: None }).unwrap().0.is_empty(), "{name}: they don't hear of it");
        desk.asks(&mut window, edit);
        assert_eq!(desk.answer(&mut window), Heard::Done);
    }
}

/// `workspace::Above::unsaved_in`, by the command that asks it.
#[test]
fn a_text_that_isnt_saved_is_named_before_its_folder_goes_off_a_list() {
    let mut desk = Desk::new();
    let alone = Place::new("/w/alone").unwrap();
    files(&desk).put("/w/alone/a.md", "text");
    desk.does(|cx| workspace::opened_alone(cx, &alone));
    looks(&mut desk);
    let mut window = desk.window();
    let (doc, tab) = (DocId::here(7), TabId::here(1));
    desk.does(|cx| cx.model[Docs].put(doc, alone.inside("a.md").unwrap(), "mine", 3, on_disk(None), tab));
    desk.does(|cx| assert!(workspace::unsaved_in(cx, &Place::new("/w/al").unwrap()).is_none(), "it is in another folder"));
    desk.hears(&mut window);
    desk.asks(&mut window, WorkspaceForget { path: FileArg::new("/w/alone").unwrap() });
    let (ask, says, token) = desk.question(&mut window).expect("it asks");
    assert!(says.contains("a.md has changes that aren't saved"), "{says}");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert!(matches!(desk.hears(&mut window).last(), Some(CoreMessage::Finished(_) | CoreMessage::Result(_))));
    assert_eq!(desk.model()[Docs].lost_with(tab), [doc], "the text is still open");
}

#[test]
fn a_moved_folder_takes_open_documents_and_their_watches_along() {
    let mut desk = Desk::new();
    let (doc, tab) = (DocId::here(7), TabId::here(1));
    let (from, to) = (Place::new("/w/before").unwrap(), Place::new("/w/after").unwrap());
    let new = to.inside("a").unwrap();
    desk.does(|cx| cx.model[Docs].put(doc, from.inside("a").unwrap(), "mine", 3, on_disk(None), tab));
    desk.does(|cx| cx.tell(workspace::News::Moved { from: from.clone(), to }));
    desk.does(|cx| {
        assert!(workspace::unsaved_in(cx, &from).is_none());
        assert!(workspace::unsaved_in(cx, &new).is_some());
        assert_eq!(cx.model[Docs].doc(doc).unwrap().opened.real, new);
    });
}

#[test]
fn moving_the_target_of_a_link_keeps_the_tabs_that_opened_it() {
    let mut desk = desk_with("actual", "text");
    let disk = files(&desk);
    disk.link(path("link"), path("actual"));
    let tabs = [TabId::here(1), TabId::here(2)];
    desk.does(|cx| tabs.iter().for_each(|tab| shows(cx, *tab, place("link"))));
    let mut window = desk.window();
    let (opened, _) = asks_to_open(&mut desk, &mut window, by_tab(1), true);
    desk.hangs_up(&window);
    disk.rename(path("actual"), path("after"));
    desk.does(|cx| cx.tell(workspace::News::Moved { from: place("actual"), to: place("after") }));
    let docs = &desk.model()[Docs];
    assert!(docs.tabs(opened.doc).eq(tabs));
    let mut window = desk.window();
    assert_eq!(asks_to_open(&mut desk, &mut window, by_tab(2), true).0.doc, opened.doc);
}
