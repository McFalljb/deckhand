//! The Trash as Finder has it: it can put back what was moved there, and each disk has one of its own.

use std::{
    ffi::{CStr, CString, OsStr, c_char, c_void},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};

use rustix::io::Errno;

/// An object of Objective-C's.
type It = *mut c_void;

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> It;
    fn sel_registerName(name: *const c_char) -> *const c_void;
    /// It has the type of the method that is called.
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> It;
    fn objc_autoreleasePoolPop(pool: It);
}

/// What `NSError` says of files.
const NO_SUCH_FILE: isize = 4;
const NO_PERMISSION: isize = 513;
const NOT_THERE: isize = 3328;

/// Moves it there, and says where it is now.
pub fn trash(path: &Path) -> Result<Option<PathBuf>, Errno> {
    let is_folder = path.symlink_metadata().map_err(|why| why.raw_os_error().map_or(Errno::IO, Errno::from_raw_os_error))?.is_dir();
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| Errno::INVAL)?;
    // SAFETY: each method is called with the types that Foundation's headers give it, on an object that it says is there: one of
    // `NSURL`, or the shared `NSFileManager`, which any thread may use. What they return lives as long as the pool, and the path
    // that is read from it is copied before that ends.
    unsafe {
        let selector = |name: &CStr| sel_registerName(name.as_ptr());
        let call: unsafe extern "C" fn(It, *const c_void) -> It = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let url: unsafe extern "C" fn(It, *const c_void, *const c_char, i8, It) -> It = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let trash: unsafe extern "C" fn(It, *const c_void, It, *mut It, *mut It) -> i8 = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        let code: unsafe extern "C" fn(It, *const c_void) -> isize = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());

        let pool = objc_autoreleasePoolPush();
        let files = call(objc_getClass(c"NSFileManager".as_ptr()), selector(c"defaultManager"));
        let make = selector(c"fileURLWithFileSystemRepresentation:isDirectory:relativeToURL:");
        let it = url(objc_getClass(c"NSURL".as_ptr()), make, path.as_ptr(), is_folder.into(), null_mut());
        let (mut now, mut why) = (null_mut(), null_mut());
        let is_done = trash(files, selector(c"trashItemAtURL:resultingItemURL:error:"), it, &mut now, &mut why) != 0;
        let trashed = if is_done {
            let path = if now.is_null() { null_mut() } else { call(now, selector(c"fileSystemRepresentation")) };
            Ok((!path.is_null()).then(|| OsStr::from_bytes(CStr::from_ptr(path.cast()).to_bytes()).into()))
        } else {
            Err(match if why.is_null() { 0 } else { code(why, selector(c"code")) } {
                NO_SUCH_FILE => Errno::NOENT,
                NO_PERMISSION => Errno::PERM,
                // (its disk has none: only a copy gets to where there is one)
                NOT_THERE => Errno::XDEV,
                _ => Errno::IO,
            })
        };
        objc_autoreleasePoolPop(pool);
        trashed
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::MetadataExt};

    use super::*;

    /// It never touches the user's own Trash: a disk that isn't the home's has one of its own.
    #[test]
    #[ignore = "it needs TMPDIR on a disk of its own, such as a RAM disk"]
    fn it_says_where_it_put_something() {
        let folder = tempfile::tempdir().unwrap();
        let home = deckhand_os::places::account().unwrap().home;
        assert_ne!(folder.path().metadata().unwrap().dev(), home.metadata().unwrap().dev(), "TMPDIR is on the disk of the user's own Trash");
        let folder = folder.path().canonicalize().unwrap();
        fs::create_dir(folder.join("a folder")).unwrap();
        fs::write(folder.join("a folder/ä.md"), "text").unwrap();
        std::os::unix::fs::symlink("a folder", folder.join("link")).unwrap();
        for name in ["link", "a folder"] {
            let was = folder.join(name).symlink_metadata().unwrap();
            let now = trash(&folder.join(name)).unwrap().expect("macOS says where");
            let is = now.symlink_metadata().unwrap();
            assert_eq!((is.dev(), is.ino()), (was.dev(), was.ino()), "{name} itself, and not what it leads to");
            assert!(folder.join(name).symlink_metadata().is_err());
            if name == "a folder" {
                assert_eq!(fs::read(now.join("ä.md")).unwrap(), b"text");
                fs::remove_dir_all(now).unwrap();
            } else {
                assert!(folder.join("a folder/ä.md").exists());
                fs::remove_file(now).unwrap();
            }
        }
        assert_eq!(trash(&folder.join("a folder")), Err(Errno::NOENT));
    }
}
