# Unported scripts still source this before running programs from build/.
# Never let them pick up a different core, even when called directly.
echo 'This scene has not moved to the Rust runner yet.' >&2
exit 1
