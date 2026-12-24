//! Only `launch` starts a program: what mustn't compile, with what the compiler says to it. (From outside the crate: a private
//! field is as private to another domain in it.)

#[test]
fn mistakes_that_dont_compile() {
    trybuild::TestCases::new().compile_fail("tests/not_allowed/*.rs");
}
