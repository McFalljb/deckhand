//! Contract proofs for services S1 and S2: spec parsing, approval, runtime supervision,
//! Quint ITF trace replay, exhaustive state-space sweep, and crash/ownership durability.

mod approve;
mod logs;
mod run;
mod spec;
mod sweep;
mod trace;

use std::collections::BTreeMap;

use deckhand_protocol::{
    command::{
        Command, CommandArgs,
        automation::{ServiceList, ServiceListReply, ServiceReply, ServiceSave},
    },
    error::Refusal,
    id::ServiceId,
    message::{ClientMessage, CoreMessage, Finally, Finished, ResultMessage, Said},
    text::{Sha256, Text},
    view::ViewName,
};

use crate::{
    engine::testing::{Desk, HOME, Someone, disk::Disk},
    launch,
    model::place::Place,
};

pub fn place(path: &str) -> Place {
    Place::new(path).unwrap()
}

pub fn disk(desk: &Desk) -> Disk {
    desk.there.0.borrow().files.clone()
}

pub fn data_dir(desk: &Desk) -> String {
    desk.model().engine.data().told().as_str().to_owned()
}

/// A fresh core with `/bin/cat`, `/bin/zsh`, `/bin/sh` executable on its disk and the user's shell env loaded.
pub fn a_desk() -> (Desk, Someone) {
    let mut desk = Desk::new();
    let files = disk(&desk);
    put_exec(&files, "/bin/cat", "#!/bin/sh\n");
    put_exec(&files, "/usr/bin/cat", "#!/bin/sh\n");
    put_exec(&files, "/bin/zsh", "#!/bin/sh\n");
    put_exec(&files, "/bin/sh", "#!/bin/sh\n");
    files.folder(data_dir(&desk));
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    let window = desk.window();
    (desk, window)
}

pub fn put_exec(files: &Disk, path: &str, body: &str) {
    files.put(path, body);
    files.mode(path, 0o755);
}

pub fn set_env(desk: &mut Desk, vars: &[(&str, &str)]) {
    let env: BTreeMap<String, String> = vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    desk.does(|cx| launch::users_environment(cx, env));
}

pub fn send<C: CommandArgs + Into<Command>>(desk: &mut Desk, who: &mut Someone, cmd: C) -> Result<C::Reply, Refusal> {
    let req = who.request(cmd);
    let id = req.id;
    desk.says(who, &ClientMessage::Command(req));
    // Pump any File workers queued by the command (ResolveForSave -> WriteSpecWork or ReadSpecWork).
    for _ in 0..8 {
        if desk.is_at_work("") {
            desk.works("");
        } else {
            break;
        }
    }
    let messages = desk.reads(who.link);
    extract_answer::<C>(id, messages).unwrap_or_else(|| panic!("no final answer for request {id:?}"))
}

pub fn extract_answer<C: CommandArgs>(id: deckhand_protocol::id::RequestId, messages: Vec<CoreMessage>) -> Option<Result<C::Reply, Refusal>> {
    for msg in messages.into_iter().rev() {
        match msg {
            CoreMessage::Result(ResultMessage { id: got, result: Said::Final(Finally { answer }), .. }) if got == id => {
                return Some(decode::<C>(answer));
            }
            CoreMessage::Finished(Finished { id: got, answer, .. }) if got == id => {
                return Some(decode::<C>(answer));
            }
            _ => {}
        }
    }
    None
}

fn decode<C: CommandArgs>(answer: deckhand_protocol::message::Final) -> Result<C::Reply, Refusal> {
    match answer {
        deckhand_protocol::message::Final::Ok(ok) => Ok(serde_json::from_value(serde_json::to_value(ok.reply).unwrap()).unwrap()),
        deckhand_protocol::message::Final::Refused(no) => Err(no.refusal),
    }
}

pub fn save(desk: &mut Desk, who: &mut Someone, toml: &str, service: Option<ServiceId>, hash: Option<Sha256>) -> Result<ServiceReply, Refusal> {
    send(desk, who, ServiceSave { toml: Text::new(toml).unwrap(), service, hash })
}

pub fn list(desk: &mut Desk, who: &mut Someone, service: Option<ServiceId>) -> Result<ServiceListReply, Refusal> {
    send(desk, who, ServiceList { service })
}

pub fn services_view(desk: &mut Desk, who: &mut Someone) -> Option<deckhand_protocol::table::Table<ServiceId, deckhand_protocol::command::automation::ServiceRow>> {
    desk.watch(who, &[ViewName::Services]);
    who.views.views().services.clone()
}
