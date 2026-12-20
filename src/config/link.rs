//! `.runsite.toml`: ties a folder, usually a repository, to one service, so
//! commands run inside it act on that service when none is named.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const LINK_FILE_NAME: &str = ".runsite.toml";

const LINK_FILE_HEADER: &str =
    "# Written by `runsite link`: commands run in this folder act on this service.\n\
     # It holds no secrets and is safe to commit.\n";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServiceLink {
    pub service_id: Uuid,
    pub service_name: String,
}

/// A link file found in a folder or one of its parents.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundLink {
    pub path: PathBuf,
    pub link: ServiceLink,
}

/// The nearest link file at `start` or above it.
pub fn find_link(start: &Path) -> Result<Option<FoundLink>> {
    for folder in start.ancestors() {
        let path = folder.join(LINK_FILE_NAME);
        if path.is_file() {
            let content = std::fs::read_to_string(&path)
                .with_context(|| format!("failed to read {}", path.display()))?;
            let link = toml::from_str(&content)
                .with_context(|| format!("{} is not a valid link file", path.display()))?;
            return Ok(Some(FoundLink { path, link }));
        }
    }
    Ok(None)
}

pub fn write_link(folder: &Path, link: &ServiceLink) -> Result<PathBuf> {
    let path = folder.join(LINK_FILE_NAME);
    let content = format!("{LINK_FILE_HEADER}{}", toml::to_string(link)?);
    std::fs::write(&path, content)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> ServiceLink {
        ServiceLink {
            service_id: Uuid::parse_str("3f2a1b4c-0000-4000-8000-000000000001").unwrap(),
            service_name: "api".to_string(),
        }
    }

    #[test]
    fn a_link_is_found_from_a_nested_folder() {
        let repository = tempfile::tempdir().unwrap();
        let nested = repository.path().join("src/handlers");
        std::fs::create_dir_all(&nested).unwrap();
        let written = write_link(repository.path(), &link()).unwrap();

        let found = find_link(&nested).unwrap().unwrap();

        assert_eq!(found.path, written);
        assert_eq!(found.link, link());
    }

    #[test]
    fn the_link_file_explains_itself() {
        let folder = tempfile::tempdir().unwrap();
        let path = write_link(folder.path(), &link()).unwrap();
        let content = std::fs::read_to_string(path).unwrap();
        assert!(content.starts_with("# Written by `runsite link`"));
        assert!(content.contains("service_name = \"api\""));
    }

    #[test]
    fn a_broken_link_file_names_itself() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join(LINK_FILE_NAME), "service_id = 42").unwrap();

        let error = find_link(folder.path()).unwrap_err();

        assert!(error
            .to_string()
            .contains(".runsite.toml is not a valid link file"));
    }
}
