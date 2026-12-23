//! Only `NotForked::proof`, which asks the kernel, makes one.
use std::marker::PhantomData;

use deckhand_trust::secframework::NotForked;

fn main() {
    let _made_up = NotForked { process: 1, stays_here: PhantomData };
}
