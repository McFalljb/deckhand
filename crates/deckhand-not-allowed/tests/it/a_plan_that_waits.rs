//! A plan has the environment of a program in it, and is made in the unit in which it starts. So no step can keep one.
use deckhand_core::{engine::Step, launch::LaunchPlan};

fn is_a_step<S: Clone + PartialEq>() {}

fn main() {
    is_a_step::<LaunchPlan>();
}
#[allow(unused)]
fn what_a_step_needs<S: Step>() {
    is_a_step::<S>();
}
