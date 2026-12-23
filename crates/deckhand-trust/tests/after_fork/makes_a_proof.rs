//! Only `NotForked::proof`, which asks the kernel, makes one.
use std::marker::PhantomData;

use deckhand_trust::secframework::NotForked;

fn main() {
    let made_up = NotForked(PhantomData);
    let _ = made_up.clone();
}
