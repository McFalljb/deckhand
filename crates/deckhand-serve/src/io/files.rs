//! The user's files and folders, as a worker has them ([`Files`](deckhand_core::engine::io::files::Files)): the acts of
//! `deckhand_files::acts` on this machine's disk. This says only where the Trash is.

use std::path::Path;

use deckhand_files::{credentials::Places, system::System};

/// For one job: accounts come and go.
pub fn system(places: &Places) -> System {
    #[cfg(target_os = "macos")]
    let trash = Err(crate::macos::trash::trash as deckhand_files::system::SystemsTrash);
    // (the desktop's session tells systemd's of this folder, if it has another one)
    #[cfg(not(target_os = "macos"))]
    let trash = Ok(trash_of(places.home.as_deref().unwrap_or(Path::new("/")), std::env::var_os("XDG_DATA_HOME").as_deref().map(Path::new)));
    System::new(places, trash)
}

/// The user's own Trash, as every file manager on a Linux desktop has it. Something on another disk doesn't go into it.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn trash_of(home: &Path, data: Option<&Path>) -> std::path::PathBuf {
    data.filter(|data| data.is_absolute()).map_or_else(|| home.join(".local/share"), Path::to_owned).join("Trash")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trash_is_the_desktops() {
        let home = Path::new("/home/ada");
        assert_eq!(trash_of(home, None), Path::new("/home/ada/.local/share/Trash"));
        assert_eq!(trash_of(home, Some("/data".as_ref())), Path::new("/data/Trash"));
        assert_eq!(trash_of(home, Some("data".as_ref())), Path::new("/home/ada/.local/share/Trash"), "no whole path is none");
    }
}
