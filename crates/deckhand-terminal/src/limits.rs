//! How much a terminal, its viewers and what is typed can take, and the engine's limits again.

use std::time::Duration;

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Output that a terminal hasn't read, since reading it takes long, in bytes. The oldest goes, and the terminal says so.
    OUTPUT_WAITS_MAX: usize = 1 << 20, Wire DropOldest;
    /// Output of a terminal that a viewer was sent and hasn't said that it took, in bytes. The rest waits until it has.
    VIEWER_CREDIT: usize = 256 << 10, Wire Wait;
    /// Output that a viewer lacks, in bytes. If it is more, it gets a picture instead.
    VIEWER_BEHIND_MAX: usize = 4 << 20, Wire Replace;
    /// A terminal's last output that is kept for a viewer that comes back, in bytes. If that isn't enough, it gets a picture.
    OUTPUT_KEPT_MAX: usize = 256 << 10, Wire DropOldest;
    /// A terminal's picture for a browser, in bytes. What has scrolled away gives way, and never what can be seen.
    PICTURE_FOR_BROWSER_MAX: usize = 256 << 10, Wire DropOldest;
    /// The same for another machine. Neither gets a larger one, also if what can be seen now is more: then there is none.
    PICTURE_FOR_MACHINE_MAX: usize = 2 << 20, Wire DropOldest;
    /// The same for this machine's window: one frame has room for it.
    PICTURE_FOR_WINDOW_MAX: usize = client::FRAME_BYTES_MAX as usize - 17, Wire DropOldest;
    /// What is typed for a program that doesn't read it, in bytes. A piece for which there is no room is dropped, and whoever
    /// typed it is told.
    INPUT_WAITS_MAX: usize = 8 << 20, Wire Refuse;
    /// What the holder is told of that before the program has taken what was before it, in bytes: less than the holder has room
    /// for.
    INPUT_AHEAD_MAX: usize = 256 << 10, Wire Wait;
    /// Viewers of one terminal of which it is remembered how much of their typing was taken, so that they can come back. With
    /// more, those that have been away for longest are forgotten: they begin anew. One that is there doesn't go.
    TYPISTS_MAX: usize = 64, Wire DropOldest;

    /// Before a terminal's picture is tried again that couldn't be made. It doubles each time, up to the second one.
    PICTURE_AGAIN: Duration = Duration::from_millis(50), Wait Wait;
    PICTURE_AGAIN_MAX: Duration = Duration::from_secs(2), Wait Wait;
}
