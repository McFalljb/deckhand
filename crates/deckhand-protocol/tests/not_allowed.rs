//! What mustn't compile, with what the compiler says to it.

#[test]
fn mistakes_that_dont_compile() {
    trybuild::TestCases::new().compile_fail("tests/not_allowed/*.rs");
}
