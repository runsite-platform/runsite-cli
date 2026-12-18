use crate::api::{ApiClient, Condition, ManagedDatabase, ProjectScope, Service, Status};
use crate::output::format::colorize_status;
use crate::output::{write_table, Report};
use anyhow::{bail, Result};
use serde::Serialize;
use std::io::{self, Write};
use tabled::Tabled;

/// Every service and database in scope, and whether any of them failed.
#[derive(Debug, Serialize)]
pub struct Overview {
    pub healthy: bool,
    pub services: Vec<Service>,
    pub databases: Vec<ManagedDatabase>,
}

#[derive(Tabled)]
struct OverviewRow {
    #[tabled(rename = "NAME")]
    name: String,
    #[tabled(rename = "KIND")]
    kind: String,
    #[tabled(rename = "STATUS")]
    status: String,
}

impl Overview {
    fn failed_names(&self) -> Vec<&str> {
        let failed_services = self
            .services
            .iter()
            .filter(|service| service.status.condition() == Condition::Failed)
            .map(|service| service.name.as_str());
        let failed_databases = self
            .databases
            .iter()
            .filter(|database| database.status.condition() == Condition::Failed)
            .map(|database| database.name.as_str());
        failed_services.chain(failed_databases).collect()
    }

    /// Fails when something failed, so `runsite status` can gate a script.
    pub fn ensure_healthy(&self) -> Result<()> {
        let failed = self.failed_names();
        if !failed.is_empty() {
            bail!("failed: {}", failed.join(", "));
        }
        Ok(())
    }
}

impl Report for Overview {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let service_rows = self.services.iter().map(|service| OverviewRow {
            name: service.name.clone(),
            kind: service
                .project_type
                .clone()
                .unwrap_or_else(|| "service".to_string()),
            status: colorize_status(&service.status),
        });
        let database_rows = self.databases.iter().map(|database| OverviewRow {
            name: database.name.clone(),
            kind: database.kind.clone(),
            status: colorize_status(&database.status),
        });
        let rows: Vec<OverviewRow> = service_rows.chain(database_rows).collect();
        let total = rows.len();
        write_table(out, rows)?;
        if total == 0 {
            return Ok(());
        }
        match self.failed_names().len() {
            0 => writeln!(out, "Nothing has failed."),
            failed => writeln!(out, "{failed} of {total} failed."),
        }
    }
}

pub async fn overview(client: &ApiClient, all: bool) -> Result<Overview> {
    let scope = if all {
        ProjectScope::Everything
    } else {
        ProjectScope::selected(client.current_project_id())
    };
    let (services, databases) = tokio::try_join!(client.services(scope), client.databases(scope))?;
    let mut overview = Overview {
        healthy: true,
        services,
        databases,
    };
    overview.healthy = overview.failed_names().is_empty();
    Ok(overview)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::output::{render_json, render_text};
    use wiremock::MockServer;

    async fn serve_workspace(server: &MockServer, worker_status: &str) {
        serve(
            server,
            "/api/v1/web-services",
            serde_json::json!({ "web_services": [
                { "id": SERVICE_ID, "name": "api", "status": "running", "project_type": "web_service" },
                { "id": "3f2a1b4c-0000-4000-8000-000000000002", "name": "queue", "status": worker_status, "project_type": "worker" }
            ]}),
        )
        .await;
        serve(
            server,
            "/api/v1/databases",
            serde_json::json!({ "databases": [
                { "id": DATABASE_ID, "kind": "postgresql", "name": "main", "status": "running",
                  "plan_name": null, "storage_limit_gb": null }
            ], "total": 1}),
        )
        .await;
    }

    #[tokio::test]
    async fn a_workspace_with_nothing_failed_is_healthy() {
        let server = MockServer::start().await;
        serve_workspace(&server, "sleeping").await;

        let overview = overview(&client_for(&server), false).await.unwrap();

        assert!(overview.ensure_healthy().is_ok());
        assert_eq!(render_json(&overview)["healthy"], true);
        assert!(render_text(&overview).ends_with("Nothing has failed.\n"));
    }

    #[tokio::test]
    async fn a_failed_service_makes_the_status_an_error() {
        let server = MockServer::start().await;
        serve_workspace(&server, "failed").await;

        let overview = overview(&client_for(&server), false).await.unwrap();

        assert_eq!(render_json(&overview)["healthy"], false);
        assert_eq!(
            overview.ensure_healthy().unwrap_err().to_string(),
            "failed: queue"
        );
        assert!(render_text(&overview).ends_with("1 of 3 failed.\n"));
    }
}
