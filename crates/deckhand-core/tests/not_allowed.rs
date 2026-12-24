//! What mustn't compile, with what the compiler says to it. (From outside the crate: a private field is as private to another
//! domain in it.)

#[test]
fn only_launch_starts_a_program() {
    trybuild::TestCases::new().compile_fail("tests/not_allowed/*.rs");
}
