//! What a fork takes along has to be `Send`.
use deckhand_os::process::fork;
use deckhand_trust::secframework::NotForked;

fn keeper(_proof: NotForked) -> ! {
    std::process::exit(0)
}
fn keeper_with_a_borrowed_one(_proof: &NotForked) -> ! {
    std::process::exit(0)
}

fn main() {
    let proof = NotForked::proof().unwrap();
    let _ = fork(&proof, keeper_with_a_borrowed_one);
    let _ = fork(proof, keeper);
}
