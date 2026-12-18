use crate::api::ApiClient;
use crate::config::link::{find_link, write_link, ServiceLink};
use crate::output::Report;
use anyhow::{Context, Result};
use serde::Serialize;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct Linked {
    pub service_id: Uuid,
    pub service_name: String,
    pub path: PathBuf,
}

impl Report for Linked {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Linked this folder to service {}. Commands run here act on it when no service is named.",
            self.service_name
        )
    }
}

#[derive(Debug, Serialize)]
pub struct Unlinked {
    /// The link file that was removed, if there was one.
    pub path: Option<PathBuf>,
}

impl Report for Unlinked {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        match &self.path {
            Some(path) => writeln!(out, "Removed {}.", path.display()),
            None => writeln!(out, "This folder is not linked to a service."),
        }
    }
}

/// Tie `folder` to the named service, or to the one the usual lookup picks.
pub async fn link(client: &ApiClient, service: Option<&str>, folder: &Path) -> Result<Linked> {
    let service_id = client.resolve_service_id(service).await?;
    let service = client.service(service_id).await?;
    let link = ServiceLink {
        service_id: service.id,
        service_name: service.name,
    };
    let path = write_link(folder, &link)?;
    Ok(Linked {
        service_id: link.service_id,
        service_name: link.service_name,
        path,
    })
}

/// Remove the link file that applies to `folder`, which may sit in a parent.
pub fn unlink(folder: &Path) -> Result<Unlinked> {
    let Some(found) = find_link(folder)? else {
        return Ok(Unlinked { path: None });
    };
    std::fs::remove_file(&found.path)
        .with_context(|| format!("failed to remove {}", found.path.display()))?;
    Ok(Unlinked {
        path: Some(found.path),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::output::render_json;
    use wiremock::MockServer;

    #[tokio::test]
    async fn linking_writes_the_service_and_its_name() {
        let server = MockServer::start().await;
        serve(
            &server,
            &format!("/api/v1/web-services/{SERVICE_ID}"),
            serde_json::json!({ "id": SERVICE_ID, "name": "api", "status": "running" }),
        )
        .await;
        let folder = tempfile::tempdir().unwrap();

        let linked = link(&client_for(&server), Some(SERVICE_ID), folder.path())
            .await
            .unwrap();

        assert_eq!(render_json(&linked)["service_name"], "api");
        let found = find_link(folder.path()).unwrap().unwrap();
        assert_eq!(found.link.service_id, uuid(SERVICE_ID));
    }

    #[test]
    fn unlinking_removes_the_file_from_a_parent_folder() {
        let repository = tempfile::tempdir().unwrap();
        let nested = repository.path().join("web");
        std::fs::create_dir_all(&nested).unwrap();
        let path = write_link(
            repository.path(),
            &ServiceLink {
                service_id: uuid(SERVICE_ID),
                service_name: "api".to_string(),
            },
        )
        .unwrap();

        let unlinked = unlink(&nested).unwrap();

        assert_eq!(unlinked.path, Some(path.clone()));
        assert!(!path.exists());
    }
}
