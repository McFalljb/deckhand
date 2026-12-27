//! The local setup sheet opens once by itself. An installer keeps the keyboard until it ends.

use deckhand_protocol::{
    caller::Caller,
    command::desk::{Done, FolderKind, SetupOpen},
    error::{ErrorCode, Refusal},
    view::{SettingsView, SetupSheet},
};

use super::{Harnesses, find, folders, install};
use crate::{
    engine::{Cx, Handle, Outcome},
    views::See,
};

pub(super) fn start(cx: &mut Cx<'_>) {
    folders::publish(cx);
    if !cx.model[Harnesses].folders.has_unread() && !cx.model[Harnesses].folders.get(&()).is_some_and(|it| it.seen) && folders::folder(cx.model, FolderKind::Main).is_none() {
        cx.model[Harnesses].sheet.insert((), ());
    }
}
pub(super) fn may_change(cx: &Cx<'_>) -> Result<(), Refusal> {
    if cx.model[Harnesses].folders.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "Deckhand can't read the folder choices."));
    }
    if install::busy(cx) || cx.waiting::<folders::Set>().next().is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "An install or folder change is under way. Wait for it or stop the install in its terminal."));
    }
    Ok(())
}
impl Handle<Harnesses> for SetupOpen {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if !matches!(cx.caller, Caller::UserHere {}) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Open Setup at this machine."));
        }
        if self.open {
            cx.model[Harnesses].sheet.insert((), ());
            find::anew(cx);
        } else {
            may_change(cx)?;
            let mut choices = cx.model[Harnesses].folders.get(&()).cloned().unwrap_or_default();
            choices.seen = true;
            cx.model[Harnesses].folders.insert((), choices);
            cx.model[Harnesses].sheet.remove(&());
        }
        Ok(Done {}.into())
    }
}
pub(super) fn show(see: &See<'_>, view: &mut SettingsView) {
    let state = &see.model[Harnesses];
    view.folders = folders::rows(see);
    view.setup_done = state.folders.get(&()).is_some_and(|it| it.seen);
    if state.sheet.get(&()).is_some() {
        let main = folders::folder(see.model, FolderKind::Main);
        let suggestion = main.is_none().then(|| see.model.engine.home()?.inside("Deckhand")).flatten().map(|at| at.told());
        view.setup = see.only_here(SetupSheet { suggestion });
    }
}
