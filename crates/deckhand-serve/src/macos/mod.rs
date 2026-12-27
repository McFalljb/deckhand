//! What only macOS has: App Nap, the Trash, banners.

pub mod trash;

use std::path::Path;

/// Time Machine passes over what has this mark, as `tmutil addexclusion` sets it: a binary list with the one text `com.apple.backupd`.
/// (If it can't be set, no harm is done: the next write tries again.)
pub fn is_left_out_of_backups(path: &Path) {
    const MARK: &[u8; 61] = b"bplist00\x5f\x10\x11com.apple.backupd\x08\0\0\0\0\0\0\x01\x01\0\0\0\0\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x1c";
    let _ = rustix::fs::setxattr(path, "com.apple.metadata:com_apple_backup_excludeItem", MARK, rustix::fs::XattrFlags::empty());
}
