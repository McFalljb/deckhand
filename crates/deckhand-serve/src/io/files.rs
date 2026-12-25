//! The user's files and folders, as a worker has them ([`Files`](deckhand_core::engine::io::files::Files)), are the acts of
//! `deckhand_files::acts` on this machine's disk, `deckhand_files::system`. This says only where the user's own Trash is.

use std::path::Path;

use deckhand_files::system::Trash;

/// As Finder has it, or every file manager on a Linux desktop. (The session tells systemd's of `XDG_DATA_HOME`, if it has one.)
pub fn users_trash(home: Option<&Path>) -> Trash {
    #[cfg(target_os = "macos")]
    let trash = {
        let _ = home;
        Trash::Systems(crate::macos::trash::trash)
    };
    #[cfg(not(target_os = "macos"))]
    let trash = trash_of(home.unwrap_or(Path::new("/")), std::env::var_os("XDG_DATA_HOME").as_deref().map(Path::new));
    trash
}
#[cfg(any(test, not(target_os = "macos")))]
fn trash_of(home: &Path, data: Option<&Path>) -> Trash {
    Trash::Folder(data.filter(|data| data.is_absolute()).map_or_else(|| home.join(".local/share"), Path::to_owned).join("Trash"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trash_is_the_desktops() {
        let of = |data: Option<&str>| match trash_of("/home/ada".as_ref(), data.map(Path::new)) {
            Trash::Folder(folder) => folder.to_str().unwrap().to_owned(),
            Trash::Systems(_) => unreachable!(),
        };
        assert_eq!([of(None), of(Some("/data")), of(Some("no/whole/path"))], ["/home/ada/.local/share/Trash", "/data/Trash", "/home/ada/.local/share/Trash"]);
    }
}
