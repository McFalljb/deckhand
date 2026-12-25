use std::time::Duration;

/// Longer than any test takes. Whoever forgets it finds it gone after that.
const AT_MOST: Duration = Duration::from_secs(10 * 60);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    deckhand_fake_app::run(&args, deckhand_fake_app::SURFACES, AT_MOST)
}
