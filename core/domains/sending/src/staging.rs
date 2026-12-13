//! The staged copies of the files being sent, `<outgoing>/<operation id>/<file name>`: Messages is
//! handed these, never a file where the user keeps it.

use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, ErrorKind, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use crate::{OperationId, SendingError};

/// `<outgoing>/<id>`. Only an id of letters, digits, and hyphens (at most 64) names a directory.
fn dir(outgoing: &Path, id: &OperationId) -> Result<PathBuf, SendingError> {
    let safe = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    ((1..=64).contains(&id.0.len()) && id.0.bytes().all(safe))
        .then(|| outgoing.join(&id.0))
        .ok_or(SendingError::AttachmentUnavailable)
}

/// Creates the operation's directory and returns where a file called `name`, less any directory
/// in it, goes there.
fn place(outgoing: &Path, id: &OperationId, name: &Path) -> Result<PathBuf, SendingError> {
    let name = name
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or(SendingError::AttachmentUnavailable)?;
    let dir = dir(outgoing, id)?;
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    Ok(dir.join(name))
}

fn text(path: PathBuf) -> Result<String, SendingError> {
    path.into_os_string()
        .into_string()
        .map_err(|_| SendingError::AttachmentUnavailable)
}

/// Copies `file`, which must be a regular file, into the operation's directory under its name:
/// its contents only, since a locked file's flag, copied along, would keep the copy from ever
/// being removed.
pub fn copy(outgoing: &Path, id: &OperationId, file: &Path) -> Result<String, SendingError> {
    if !fs::metadata(file)?.is_file() {
        return Err(SendingError::AttachmentUnavailable);
    }
    let staged = place(outgoing, id, file)?;
    io::copy(&mut File::open(file)?, &mut File::create(&staged)?)?;
    text(staged)
}

/// Appends `data` to the file `name` in the operation's directory, creating it.
pub fn append(
    outgoing: &Path,
    id: &OperationId,
    name: &str,
    data: &[u8],
) -> Result<String, SendingError> {
    let staged = place(outgoing, id, Path::new(name))?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(&staged)?
        .write_all(data)?;
    text(staged)
}

/// The file in the operation's directory.
pub fn staged(outgoing: &Path, id: &OperationId) -> Result<String, SendingError> {
    let file = fs::read_dir(dir(outgoing, id)?)?
        .next()
        .ok_or(SendingError::AttachmentUnavailable)??;
    text(file.path())
}

/// Removes the operation's directory, if any.
pub fn discard(outgoing: &Path, id: &OperationId) -> Result<(), SendingError> {
    match fs::remove_dir_all(dir(outgoing, id)?) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

/// Removes every staged directory but those of the `kept` files.
pub fn sweep(outgoing: &Path, kept: &[String]) {
    for entry in fs::read_dir(outgoing).into_iter().flatten().flatten() {
        let dir = entry.path();
        if !kept
            .iter()
            .any(|path| Path::new(path).parent() == Some(&dir))
        {
            let _ = fs::remove_dir_all(dir);
        }
    }
}
