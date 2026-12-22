use anyhow::{anyhow, bail, Result};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

/// What to do when the target already exists.
#[derive(Debug, Clone, Copy)]
pub enum ExistingFile {
    Replace,
    /// Refuse, and tell the user what to do instead.
    Keep {
        hint: &'static str,
    },
}

/// A file that appears at its target only once it is complete. Until `save`
/// it is a temporary file in the same folder, removed on drop.
pub struct NewFile {
    temporary: NamedTempFile,
    target: PathBuf,
    existing: ExistingFile,
}

fn could_not_write(target: &Path, error: impl std::fmt::Display) -> anyhow::Error {
    anyhow!("could not write {}: {error}", target.display())
}

fn already_exists(target: &Path, hint: &str) -> anyhow::Error {
    anyhow!("{} already exists; {hint}", target.display())
}

/// The default is private to the user; the umask still applies to this one.
#[cfg(unix)]
fn temporary_file_in(folder: &Path) -> io::Result<NamedTempFile> {
    use std::os::unix::fs::PermissionsExt;
    tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o666))
        .tempfile_in(folder)
}

#[cfg(not(unix))]
fn temporary_file_in(folder: &Path) -> io::Result<NamedTempFile> {
    NamedTempFile::new_in(folder)
}

impl NewFile {
    /// Fails early when `target` could not be saved later.
    pub fn create(target: PathBuf, existing: ExistingFile) -> Result<Self> {
        if target.is_dir() {
            bail!("{} is a folder", target.display());
        }
        if let ExistingFile::Keep { hint } = existing {
            if target.exists() {
                return Err(already_exists(&target, hint));
            }
        }
        let folder = target
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Ok(Self {
            temporary: temporary_file_in(folder)
                .map_err(|error| could_not_write(&target, error))?,
            target,
            existing,
        })
    }

    pub fn contents(&mut self) -> &mut File {
        self.temporary.as_file_mut()
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
        io::Write::write_all(&mut self.temporary, bytes)
            .map_err(|error| could_not_write(&self.target, error))
    }

    /// Move the file to its target and return the target.
    pub fn save(self) -> Result<PathBuf> {
        let saved = match self.existing {
            ExistingFile::Replace => self.temporary.persist(&self.target),
            ExistingFile::Keep { .. } => self.temporary.persist_noclobber(&self.target),
        };
        match (saved, self.existing) {
            (Ok(_), _) => Ok(self.target),
            // It appeared after `create` had looked.
            (Err(failure), ExistingFile::Keep { hint })
                if failure.error.kind() == io::ErrorKind::AlreadyExists =>
            {
                Err(already_exists(&self.target, hint))
            }
            (Err(failure), _) => Err(could_not_write(&self.target, failure.error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: ExistingFile = ExistingFile::Keep {
        hint: "use --other",
    };

    #[test]
    fn an_unsaved_file_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let mut file = NewFile::create(folder.path().join("report.pdf"), KEEP).unwrap();
        file.write_all(b"half").unwrap();

        drop(file);

        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_file_that_appears_meanwhile_is_kept_unless_replacing() {
        for (existing, expected) in [(KEEP, "theirs"), (ExistingFile::Replace, "ours")] {
            let folder = tempfile::tempdir().unwrap();
            let target = folder.path().join("report.pdf");
            let mut file = NewFile::create(target.clone(), existing).unwrap();
            file.write_all(b"ours").unwrap();
            std::fs::write(&target, "theirs").unwrap();

            let saved = file.save();

            assert_eq!(saved.is_ok(), expected == "ours");
            if let Err(error) = saved {
                assert!(error.to_string().ends_with("already exists; use --other"));
            }
            assert_eq!(std::fs::read_to_string(&target).unwrap(), expected);
            assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_saved_file_has_the_permissions_of_an_ordinary_one() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let ordinary = folder.path().join("ordinary");
        std::fs::write(&ordinary, "").unwrap();
        let saved = NewFile::create(folder.path().join("saved"), KEEP)
            .unwrap()
            .save()
            .unwrap();

        let mode = |file: &Path| std::fs::metadata(file).unwrap().permissions().mode();
        assert_eq!(mode(&saved), mode(&ordinary));
    }
}
