//! What an agent may upload (src/browser_act.odin's act_files_check): regular files by their real
//! paths, never keys, credentials, browsers' profiles or Deckhand's own data.

use std::path::{Component, Path, PathBuf};

use deckhand_protocol::error::ErrorCode;

use crate::text::one_line;

const FILES_MAX: usize = 20;
const PROTECTED: [&str; 19] = [
    ".ssh",
    ".gnupg",
    "Library/Keychains",
    ".aws",
    ".config/gh",
    ".netrc",
    ".pi",
    ".git-credentials",
    ".docker",
    ".kube",
    ".npmrc",
    // browsers' profiles: cookies, saved passwords
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Chromium",
    "Library/Application Support/Firefox",
    ".mozilla",
    "Library/Safari",
    "Library/Containers/com.apple.Safari",
    "Library/Cookies",
    // Deckhand's data under its old name (platform.odin's data_dir_names; the new one is given)
    "Library/Application Support/pi-desk",
];

/// The folders that are the user's own.
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub home: PathBuf,
    pub data_dir: PathBuf,
}

/// The same path without `.`, `..` and doubled slashes, by name alone.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            part => out.push(part),
        }
    }
    out
}

impl Places {
    /// The path as the upload bar shows it: ~ for the home folder, on one line.
    pub fn shown(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) if !self.home.as_os_str().is_empty() => one_line(&Path::new("~").join(rest).to_string_lossy()),
            _ => one_line(&path.to_string_lossy()),
        }
    }

    fn protected(&self, path: &Path) -> bool {
        let home = (!self.home.as_os_str().is_empty()).then_some(&self.home);
        let dirs = home.into_iter().flat_map(|h| PROTECTED.iter().map(|p| h.join(p)).chain([h.join("Library/Application Support/Deckhand")]));
        // names fold case, as the usual macOS volume does
        let under = |dir: &Path| {
            let (path, dir) = (path.to_string_lossy().to_lowercase(), dir.to_string_lossy().to_lowercase());
            Path::new(&path).starts_with(Path::new(&dir))
        };
        dirs.chain(Some(self.data_dir.clone()).filter(|d| d.components().count() > 1)).any(|dir| under(&dir) || dir.canonicalize().is_ok_and(|real| under(&real)))
    }

    /// The files' real paths. Err: a code and why.
    pub fn check(&self, paths: &[String]) -> Result<Vec<PathBuf>, (ErrorCode, String)> {
        let bad = |why: String| Err((ErrorCode::NotReadable, why));
        if paths.is_empty() {
            return bad("There is no file to upload.".into());
        }
        if paths.len() > FILES_MAX {
            return bad(format!("At most {FILES_MAX} files can be uploaded at once."));
        }
        paths.iter().map(|p| self.check_one(p)).collect()
    }

    fn check_one(&self, given: &str) -> Result<PathBuf, (ErrorCode, String)> {
        let not_allowed = |why: String| Err((ErrorCode::CredentialsFile, why));
        if !Path::new(given).is_absolute() {
            return Err((ErrorCode::NotReadable, format!("{given:?} isn't a whole path.")));
        }
        let path = clean(Path::new(given));
        let shown = self.shown(&path);
        // by name first: nothing in a protected folder is opened or even looked at
        if self.protected(&path) {
            return not_allowed(format!("{shown} is in a folder that agents never upload from: keys, credentials, and what Deckhand and the agents keep."));
        }
        if path.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
            return not_allowed(format!("{shown} is a symbolic link. Name the file itself."));
        }
        let (Ok(real), Ok(meta)) = (path.canonicalize(), path.metadata()) else {
            return Err((ErrorCode::NotReadable, format!("{given:?} isn't there, or can't be read.")));
        };
        if self.protected(&real) {
            return not_allowed(format!("{shown} leads by a link into a folder that agents never upload from."));
        }
        if !meta.is_file() {
            return Err((ErrorCode::NotReadable, format!("{given:?} is no file: folders and devices are never uploaded.")));
        }
        // a hard link is another name for a file that may be anywhere (a key under ~/.ssh)
        #[cfg(unix)]
        if std::os::unix::fs::MetadataExt::nlink(&meta) > 1 {
            return not_allowed(format!("{shown} has other names, by hard links. Agents never upload such a file."));
        }
        Ok(real)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn keys_and_links_never_go() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let places = Places { home: home.clone(), data_dir: home.join("data") };
        for dir in [".ssh", "data/browser", "docs"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        for file in [".ssh/id", "data/browser/cookies", "docs/a.txt", "docs/hard"] {
            std::fs::write(home.join(file), "x").unwrap();
        }
        std::fs::hard_link(home.join("docs/hard"), home.join("docs/hard2")).unwrap();
        std::os::unix::fs::symlink(home.join("docs/a.txt"), home.join("docs/link")).unwrap();
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("docs/keys")).unwrap();
        let code = |p: &str| places.check(&[home.join(p).to_string_lossy().into_owned()]).map_err(|e| e.0);
        assert_eq!(code("docs/a.txt"), Ok(vec![home.join("docs/a.txt")]));
        assert_eq!(code("docs/../docs/./a.txt"), Ok(vec![home.join("docs/a.txt")]));
        for no in [".ssh/id", ".SSH/id", ".ssh/not-there", "docs/../.ssh/id", "data/browser/cookies", "docs/link", "docs/keys/id", "docs/hard"] {
            assert_eq!(code(no), Err(ErrorCode::CredentialsFile), "{no}");
        }
        for no in ["docs", "docs/none"] {
            assert_eq!(code(no), Err(ErrorCode::NotReadable), "{no}");
        }
        assert_eq!(places.check(&[]).unwrap_err().0, ErrorCode::NotReadable);
        assert_eq!(places.check(&["a.txt".into()]).unwrap_err().0, ErrorCode::NotReadable);
        assert_eq!(places.check(&vec!["/x".to_string(); FILES_MAX + 1]).unwrap_err().0, ErrorCode::NotReadable);
        assert_eq!(places.shown(&home.join("docs/a\nb")), "~/docs/a b");
    }
}
