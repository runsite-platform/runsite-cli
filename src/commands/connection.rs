use crate::api::{ApiClient, Connection, ConnectionKind};
use crate::output::Report;
use anyhow::Result;
use serde::Serialize;
use std::io::{self, Write};
use uuid::Uuid;

/// What `connect` returns for a database, a bucket or an email service.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct ResourceConnected {
    pub connection: Connection,
    #[serde(skip)]
    pub kind: ConnectionKind,
    #[serde(skip)]
    pub resource_name: String,
}

impl Report for ResourceConnected {
    /// The API names only one of the variables it saved.
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let name = &self.resource_name;
        let variable = &self.connection.env_var_key;
        match self.kind {
            ConnectionKind::Database | ConnectionKind::Redis => {
                writeln!(out, "Connected {name} as secret env var {variable}.")?
            }
            ConnectionKind::StorageBucket => writeln!(
                out,
                "Connected bucket {name}. Its S3 settings are saved as env vars, starting with {variable}.\n\
                 The key can read and write objects, not delete them."
            )?,
            ConnectionKind::EmailService => writeln!(
                out,
                "Connected email service {name}. The sending key is saved as {variable}, with the API URL next to it."
            )?,
        }
        writeln!(out, "Deploy or restart the service to pick it up.")
    }
}

/// Save the credentials of a resource as env vars of `service`.
pub async fn connect_to_service(
    client: &ApiClient,
    kind: ConnectionKind,
    resource_id: Uuid,
    resource_name: String,
    service: Option<&str>,
) -> Result<ResourceConnected> {
    let service_id = client.resolve_service_id(service).await?;
    Ok(ResourceConnected {
        connection: client
            .connect_service(service_id, kind, resource_id)
            .await?,
        kind,
        resource_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::output::{render_json, render_text};
    use serde_json::json;
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn every_kind_is_sent_by_its_api_name_and_reports_the_variable() {
        for (kind, api_name, expected_text) in [
            (
                ConnectionKind::Database,
                "database",
                "Connected main as secret env var SAVED_KEY.",
            ),
            (
                ConnectionKind::Redis,
                "redis",
                "Connected main as secret env var SAVED_KEY.",
            ),
            (
                ConnectionKind::StorageBucket,
                "storage_bucket",
                "starting with SAVED_KEY.",
            ),
            (
                ConnectionKind::EmailService,
                "email_service",
                "saved as SAVED_KEY,",
            ),
        ] {
            let server = MockServer::start().await;
            let answer = json!({
                "id": PROJECT_ID, "target_type": api_name, "env_var_key": "SAVED_KEY"
            });
            Mock::given(method("POST"))
                .and(path(format!(
                    "/api/v1/web-services/{SERVICE_ID}/connections"
                )))
                .and(body_json(
                    json!({"target_type": api_name, "target_id": DATABASE_ID}),
                ))
                .respond_with(ResponseTemplate::new(201).set_body_json(&answer))
                .expect(1)
                .mount(&server)
                .await;

            let report = connect_to_service(
                &client_for(&server),
                kind,
                uuid(DATABASE_ID),
                "main".to_string(),
                Some(SERVICE_ID),
            )
            .await
            .unwrap();

            let text = render_text(&report);
            assert!(text.contains(expected_text), "{text}");
            assert!(text.ends_with("Deploy or restart the service to pick it up.\n"));
            assert_eq!(render_json(&report), answer);
        }
    }
}
