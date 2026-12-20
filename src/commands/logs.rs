use crate::api::{ApiClient, ContainerLogs};
use crate::output::Report;
use anyhow::Result;
use chrono::DateTime;
use serde::Serialize;
use std::io::{self, Write};

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Logs(pub ContainerLogs);

impl Report for Logs {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let logs = &self.0.logs;
        if logs.trim().is_empty() {
            return writeln!(out, "No logs available.");
        }
        write!(out, "{}", logs)?;
        if !logs.ends_with('\n') {
            writeln!(out)?;
        }
        Ok(())
    }
}

pub async fn tail(client: &ApiClient, service: Option<&str>, lines: u32) -> Result<Logs> {
    let id = client.resolve_service_id(service).await?;
    Ok(Logs(ContainerLogs {
        logs: client.service_logs(id, lines, None).await?,
    }))
}

/// Print the last `lines` lines, then every new one until the stream ends or the user stops it.
pub async fn follow(
    client: &ApiClient,
    service: Option<&str>,
    lines: u32,
    out: &mut dyn Write,
) -> Result<()> {
    let id = client.resolve_service_id(service).await?;
    let mut stream = client.follow_service_logs(id, lines).await?;
    while let Some(line) = stream.next_line().await? {
        writeln!(out, "{}", without_timestamp(&line))?;
        out.flush()?;
    }
    Ok(())
}

/// The live stream prefixes each line with the time Kubernetes saw it;
/// `runsite logs` prints lines as the app wrote them, so `--follow` does too.
fn without_timestamp(line: &str) -> &str {
    match line.split_once(' ') {
        Some((stamp, rest)) if DateTime::parse_from_rfc3339(stamp).is_ok() => rest,
        _ => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::render_text;

    fn logs(text: &str) -> Logs {
        Logs(ContainerLogs {
            logs: text.to_string(),
        })
    }

    #[test]
    fn followed_lines_lose_the_kubernetes_timestamp() {
        assert_eq!(
            without_timestamp("2026-12-18T10:00:00.123456789Z GET / 200"),
            "GET / 200"
        );
        assert_eq!(without_timestamp("GET / 200"), "GET / 200");
        assert_eq!(without_timestamp("no-spaces"), "no-spaces");
    }

    #[test]
    fn logs_end_with_a_newline() {
        assert_eq!(render_text(&logs("started")), "started\n");
        assert_eq!(render_text(&logs("started\n")), "started\n");
    }

    #[test]
    fn blank_logs_say_so() {
        assert_eq!(render_text(&logs("  \n")), "No logs available.\n");
    }
}
