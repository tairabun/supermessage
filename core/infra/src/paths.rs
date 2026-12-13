use std::{
    fs::{self, DirBuilder, Permissions},
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
};

use crate::InfraError;

#[derive(Clone, Debug)]
pub struct Paths {
    pub data_dir: PathBuf,
    pub db: PathBuf,
    pub recovery_copy: PathBuf,
    pub thumbnails: PathBuf,
    /// Copies of the files being sent, under the user's temporary directory: Messages delivers a
    /// file it is handed from there, and not one from `data_dir`. One per `data_dir`, so no two
    /// libraries share it; created by its first file.
    pub outgoing: PathBuf,
    pub logs: PathBuf,
}

impl Paths {
    pub fn resolve(identifier: &str) -> Result<Paths, InfraError> {
        let home = std::env::home_dir().ok_or(InfraError::Io(ErrorKind::NotFound))?;
        Self::resolve_in(&home, identifier)
    }

    /// `resolve` against an explicit home directory.
    pub fn resolve_in(home: &Path, identifier: &str) -> Result<Paths, InfraError> {
        let data_dir = home.join("Library/Application Support").join(identifier);
        let paths = Paths {
            db: data_dir.join("supermessage.sqlite"),
            recovery_copy: data_dir.join("supermessage.recovery.sqlite"),
            thumbnails: data_dir.join("thumbnails"),
            outgoing: std::env::temp_dir()
                .join(identifier)
                .join("outgoing")
                .join(data_dir.strip_prefix("/").unwrap_or(&data_dir)),
            logs: home.join("Library/Logs").join(identifier),
            data_dir,
        };
        let mut dirs = DirBuilder::new();
        dirs.recursive(true).mode(0o700);
        for dir in [&paths.data_dir, &paths.thumbnails, &paths.logs] {
            dirs.create(dir)?;
        }
        fs::set_permissions(&paths.data_dir, Permissions::from_mode(0o700))?;
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn resolves_and_creates_owner_only_directories() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), "app.test").unwrap();
        let data_dir = home.path().join("Library/Application Support/app.test");
        assert_eq!(paths.data_dir, data_dir);
        assert_eq!(paths.db, data_dir.join("supermessage.sqlite"));
        assert_eq!(
            paths.recovery_copy,
            data_dir.join("supermessage.recovery.sqlite")
        );
        assert_eq!(paths.thumbnails, data_dir.join("thumbnails"));
        let staged = std::env::temp_dir().join("app.test/outgoing");
        assert_eq!(
            paths.outgoing,
            staged.join(data_dir.strip_prefix("/").unwrap())
        );
        assert_eq!(paths.logs, home.path().join("Library/Logs/app.test"));
        for dir in [&paths.data_dir, &paths.thumbnails, &paths.logs] {
            assert!(dir.is_dir());
        }
        assert_eq!(mode(&paths.data_dir), 0o700);
    }

    #[test]
    fn tightens_an_existing_data_dir() {
        let home = tempfile::tempdir().unwrap();
        let data_dir = home.path().join("Library/Application Support/app.test");
        fs::create_dir_all(&data_dir).unwrap();
        fs::set_permissions(&data_dir, Permissions::from_mode(0o755)).unwrap();
        Paths::resolve_in(home.path(), "app.test").unwrap();
        assert_eq!(mode(&data_dir), 0o700);
    }

    #[test]
    fn unwritable_home_is_an_io_error() {
        let home = tempfile::tempdir().unwrap();
        fs::set_permissions(home.path(), Permissions::from_mode(0o500)).unwrap();
        let result = Paths::resolve_in(home.path(), "app.test");
        fs::set_permissions(home.path(), Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(
            result,
            Err(InfraError::Io(ErrorKind::PermissionDenied))
        ));
    }
}
