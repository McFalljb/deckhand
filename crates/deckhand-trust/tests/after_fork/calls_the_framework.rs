//! The keeper: forked from the holder, and still the holder's program.
use deckhand_trust::kernel::{AuditToken, code_of_self, image_allowed, read_named};
use deckhand_trust::secframework;

fn keeper(socket: i32, own: Option<deckhand_trust::kernel::CodeIdentity>) {
    let (_, _, token): (_, _, AuditToken) = read_named(socket, &mut [0; 8]).unwrap();
    let _ = image_allowed(own.as_ref(), code_of_self().as_ref());
    // the kernel's word isn't enough, so it asks the framework
    secframework::check_peer(&token, deckhand_trust::CORE_IDS);
    secframework::own_signature();
    secframework::code_of_file("/bin/sh".as_ref());
}

fn main() {
    keeper(3, None);
}
