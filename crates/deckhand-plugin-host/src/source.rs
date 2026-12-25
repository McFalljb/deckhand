//! Reads a script: a plain file, and never more than it may have.

use std::{
    fs::File,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

/// The file has to be one itself: not a link to one, nor anything that could keep whoever reads it waiting.
pub fn read_file(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let shown = path.display();
    let file = match File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path) {
        Ok(file) => file,
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Err(format!("there is no file {shown}")),
        Err(why) if why.raw_os_error() == Some(libc::ELOOP) => return Err(format!("{shown} is a link: name the file itself")),
        Err(why) => return Err(format!("{shown}: {why}")),
    };
    match file.metadata() {
        Ok(about) if about.is_file() => read(file, max).map_err(|why| format!("{shown}: {why}")),
        Ok(_) => Err(format!("{shown} isn't a plain file")),
        Err(why) => Err(format!("{shown}: {why}")),
    }
}

pub fn read(from: impl Read, max: usize) -> Result<Vec<u8>, String> {
    let mut source = vec![];
    from.take(max as u64 + 1).read_to_end(&mut source).map_err(|why| why.to_string())?;
    if source.len() > max {
        return Err(format!("larger than {} KiB", max >> 10));
    }
    Ok(source)
}

pub fn text(source: Vec<u8>) -> Result<String, String> {
    String::from_utf8(source).map_err(|_| "SyntaxError: it isn't UTF-8".into())
}
