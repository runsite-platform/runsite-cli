use crate::api::{ApiClient, Condition, Deployment, Status};
use crate::output::{format::short_id, Report};
use anyhow::{bail, Result};
use indicatif::{ProgressBar, ProgressStyle};
use serde::Serialize;
use std::io::{self, Write};
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct DeploymentTriggered(pub Deployment);

impl Report for DeploymentTriggered {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Deployment {} triggered.", short_id(&self.0.id))
    }
}

/// A watched deployment once it stopped changing.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct DeploymentFinished(pub Deployment);

impl DeploymentFinished {
    /// Fails unless the deployment went live, so `deploy --watch` exits non-zero in CI.
    pub fn ensure_live(&self) -> Result<()> {
        if self.0.status.condition() != Condition::Running {
            bail!(
                "deployment {} did not go live ({})",
                short_id(&self.0.id),
                self.0.status
            );
        }
        Ok(())
    }
}

impl Report for DeploymentFinished {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let deployment = &self.0;
        let id = short_id(&deployment.id);
        match deployment.status.condition() {
            Condition::Running => writeln!(out, "Deployment {id} is live."),
            Condition::Failed => match deployment.error_message.as_deref() {
                Some(reason) => writeln!(out, "Deployment {id} failed: {reason}"),
                None => writeln!(out, "Deployment {id} failed."),
            },
            _ => writeln!(out, "Deployment {id} ended as {}.", deployment.status),
        }
    }
}

/// How long `deploy --watch` waits, and how often it asks when it has no log stream.
pub struct WatchTiming {
    pub poll_interval: Duration,
    pub give_up_after: Duration,
}

impl Default for WatchTiming {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(3),
            give_up_after: Duration::from_secs(60 * 60),
        }
    }
}

pub async fn trigger(client: &ApiClient, service: Option<&str>) -> Result<DeploymentTriggered> {
    let service_id = client.resolve_service_id(service).await?;
    Ok(DeploymentTriggered(
        start_deployment(client, service_id).await?,
    ))
}

/// Trigger a deployment, write its build logs to `build_log` and wait until it settles.
pub async fn trigger_and_watch(
    client: &ApiClient,
    service: Option<&str>,
    build_log: &mut dyn Write,
    timing: &WatchTiming,
) -> Result<DeploymentFinished> {
    let service_id = client.resolve_service_id(service).await?;
    let deployment = start_deployment(client, service_id).await?;
    eprintln!(
        "Deployment {} triggered, following its build logs...",
        short_id(&deployment.id)
    );

    if let Err(error) = copy_build_logs(client, service_id, deployment.id, build_log).await {
        eprintln!("warning: {error}; waiting for the deployment without its logs");
    }
    let finished = wait_until_settled(client, service_id, deployment.id, timing).await?;
    Ok(DeploymentFinished(finished))
}

async fn start_deployment(client: &ApiClient, service_id: Uuid) -> Result<Deployment> {
    // indicatif draws on stderr, so the spinner never mixes into JSON output.
    let spinner = ProgressBar::new_spinner();
    spinner.set_style(
        ProgressStyle::default_spinner()
            .template("{spinner:.cyan} {msg}")
            .unwrap(),
    );
    spinner.set_message("Triggering deployment...");
    spinner.enable_steady_tick(Duration::from_millis(80));

    let deployment = client.trigger_deployment(service_id).await;
    spinner.finish_and_clear();
    deployment
}

async fn copy_build_logs(
    client: &ApiClient,
    service_id: Uuid,
    deployment_id: Uuid,
    build_log: &mut dyn Write,
) -> Result<()> {
    let mut stream = client.follow_build_logs(service_id, deployment_id).await?;
    while let Some(line) = stream.next_line().await? {
        writeln!(build_log, "{line}")?;
        build_log.flush()?;
    }
    Ok(())
}

async fn wait_until_settled(
    client: &ApiClient,
    service_id: Uuid,
    deployment_id: Uuid,
    timing: &WatchTiming,
) -> Result<Deployment> {
    let deadline = Instant::now() + timing.give_up_after;
    loop {
        let deployment = client.deployment(service_id, deployment_id).await?;
        if !deployment.status.is_transitional() {
            return Ok(deployment);
        }
        if Instant::now() >= deadline {
            bail!(
                "stopped waiting after {} minutes; deployment {} is still {}",
                timing.give_up_after.as_secs() / 60,
                short_id(&deployment_id),
                deployment.status
            );
        }
        tokio::time::sleep(timing.poll_interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::output::{render_json, render_text};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn the_report_is_the_new_deployment() {
        let server = MockServer::start().await;
        expect_request(
            &server,
            "POST",
            &format!("/api/v1/web-services/{SERVICE_ID}/deployments"),
            201,
            serde_json::json!({
                "id": "3f2a1b4c-0000-4000-8000-000000000009", "status": "pending",
                "branch": "main", "commit_sha": null, "commit_message": null,
                "trigger_type": "manual", "error_message": null,
                "rollback_from_deployment_id": null, "created_at": null
            }),
        )
        .await;

        let report = trigger(&client_for(&server), Some(SERVICE_ID))
            .await
            .unwrap();

        assert_eq!(render_json(&report)["status"], "pending");
        assert_eq!(render_text(&report), "Deployment 3f2a1b4c triggered.\n");
    }

    const DEPLOYMENT_ID: &str = "3f2a1b4c-0000-4000-8000-000000000009";

    fn deployment(status: &str, error_message: Option<&str>) -> serde_json::Value {
        serde_json::json!({
            "id": DEPLOYMENT_ID, "status": status, "branch": "main",
            "error_message": error_message, "created_at": null
        })
    }

    fn quick_timing() -> WatchTiming {
        WatchTiming {
            poll_interval: Duration::from_millis(10),
            give_up_after: Duration::from_millis(500),
        }
    }

    /// The deployment is created, then reads as each of `statuses` in turn and stays at the last one.
    /// The mock server has no log stream, so the watch falls back to polling.
    async fn deployment_going_through(server: &MockServer, statuses: &[(&str, Option<&str>)]) {
        Mock::given(method("POST"))
            .and(path(format!(
                "/api/v1/web-services/{SERVICE_ID}/deployments"
            )))
            .respond_with(ResponseTemplate::new(201).set_body_json(deployment("pending", None)))
            .mount(server)
            .await;
        let route = format!("/api/v1/web-services/{SERVICE_ID}/deployments/{DEPLOYMENT_ID}");
        let (last, earlier) = statuses.split_last().unwrap();
        for (status, error_message) in earlier {
            Mock::given(method("GET"))
                .and(path(route.as_str()))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(deployment(status, *error_message)),
                )
                .up_to_n_times(1)
                .mount(server)
                .await;
        }
        Mock::given(method("GET"))
            .and(path(route.as_str()))
            .respond_with(ResponseTemplate::new(200).set_body_json(deployment(last.0, last.1)))
            .mount(server)
            .await;
    }

    async fn watch(server: &MockServer) -> Result<DeploymentFinished> {
        let client = client_for(server);
        let mut build_log = io::sink();
        let timing = quick_timing();
        let watched = trigger_and_watch(&client, Some(SERVICE_ID), &mut build_log, &timing);
        tokio::time::timeout(Duration::from_secs(10), watched).await?
    }

    #[tokio::test]
    async fn a_watched_deployment_that_goes_live_succeeds() {
        let server = MockServer::start().await;
        deployment_going_through(
            &server,
            &[("building", None), ("deploying", None), ("running", None)],
        )
        .await;

        let finished = watch(&server).await.unwrap();

        assert!(finished.ensure_live().is_ok());
        assert_eq!(render_text(&finished), "Deployment 3f2a1b4c is live.\n");
    }

    #[tokio::test]
    async fn a_watched_deployment_that_fails_is_an_error_with_its_reason() {
        let server = MockServer::start().await;
        deployment_going_through(
            &server,
            &[("building", None), ("failed", Some("npm ci exited with 1"))],
        )
        .await;

        let finished = watch(&server).await.unwrap();

        assert_eq!(
            render_text(&finished),
            "Deployment 3f2a1b4c failed: npm ci exited with 1\n"
        );
        assert_eq!(
            finished.ensure_live().unwrap_err().to_string(),
            "deployment 3f2a1b4c did not go live (failed)"
        );
        assert_eq!(render_json(&finished)["status"], "failed");
    }

    #[tokio::test]
    async fn the_watch_gives_up_on_a_deployment_that_never_settles() {
        let server = MockServer::start().await;
        deployment_going_through(&server, &[("building", None)]).await;

        let error = watch(&server).await.unwrap_err();

        assert!(error.to_string().contains("is still building"), "{error}");
    }
}
