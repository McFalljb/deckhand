//! What a fork takes along has to be `Send`, as `deckhand_os::fork` says.
use deckhand_trust::secframework::NotForked;

fn fork<T: Send>(_state: T, _child: fn(T) -> !) {}

fn keeper(_proof: NotForked) -> ! {
    std::process::exit(0)
}
fn keeper_with_a_borrowed_one(_proof: &NotForked) -> ! {
    std::process::exit(0)
}

fn main() {
    let proof = NotForked::proof().unwrap();
    fork(&proof, keeper_with_a_borrowed_one);
    fork(proof, keeper);
}
