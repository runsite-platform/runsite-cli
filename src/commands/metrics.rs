use crate::api::{ApiClient, MetricsPoint, ResourceMetrics};
use crate::output::Report;
use anyhow::Result;
use serde::Serialize;
use std::io::{self, Write};
use uuid::Uuid;

const SHORTEST_PERIOD_SECONDS: u32 = 60;
const LONGEST_PERIOD_SECONDS: u32 = 604_800;
const BYTES_PER_MEGABYTE: i64 = 1024 * 1024;

/// `90s`, `30m`, `1h`, `7d`, or plain seconds.
pub fn parse_period(text: &str) -> Result<u32, String> {
    let (number, unit_seconds) = match text.chars().last() {
        Some('s') => (&text[..text.len() - 1], 1),
        Some('m') => (&text[..text.len() - 1], 60),
        Some('h') => (&text[..text.len() - 1], 3600),
        Some('d') => (&text[..text.len() - 1], 86_400),
        _ => (text, 1),
    };
    number
        .parse::<u32>()
        .ok()
        .and_then(|count| count.checked_mul(unit_seconds))
        .filter(|seconds| (SHORTEST_PERIOD_SECONDS..=LONGEST_PERIOD_SECONDS).contains(seconds))
        .ok_or_else(|| "expected a period from 60s to 7d, such as 30m, 1h or 7d".to_string())
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Trend {
    pub min: f64,
    pub avg: f64,
    pub max: f64,
}

impl Trend {
    fn of(values: impl Iterator<Item = f64>) -> Option<Self> {
        let values: Vec<f64> = values.collect();
        if values.is_empty() {
            return None;
        }
        Some(Self {
            min: values.iter().copied().fold(f64::INFINITY, f64::min),
            avg: values.iter().sum::<f64>() / values.len() as f64,
            max: values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        })
    }
}

#[derive(Debug, Serialize)]
pub struct ServiceMetrics {
    pub service_id: Uuid,
    pub period_seconds: u32,
    pub current: ResourceMetrics,
    pub cpu_percent: Option<Trend>,
    pub memory_percent: Option<Trend>,
    pub data_points: Vec<MetricsPoint>,
}

fn write_trend(out: &mut dyn Write, label: &str, trend: &Trend) -> io::Result<()> {
    writeln!(
        out,
        "{label} min/avg/max: {:.1}% / {:.1}% / {:.1}%",
        trend.min, trend.avg, trend.max
    )
}

impl Report for ServiceMetrics {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let current = &self.current;
        if current.instance_count == 0 {
            writeln!(out, "No running instances.")?;
        } else {
            writeln!(out, "Instances: {}", current.instance_count)?;
            writeln!(out, "CPU:       {:.1}%", current.cpu_usage_percent)?;
            writeln!(
                out,
                "Memory:    {:.1}% ({} of {} MB)",
                current.memory_usage_percent,
                current.memory_usage_bytes / BYTES_PER_MEGABYTE,
                current.memory_limit_bytes / BYTES_PER_MEGABYTE
            )?;
        }
        match (&self.cpu_percent, &self.memory_percent) {
            (Some(cpu), Some(memory)) => {
                writeln!(
                    out,
                    "\nLast {}s, {} samples",
                    self.period_seconds,
                    self.data_points.len()
                )?;
                write_trend(out, "CPU   ", cpu)?;
                write_trend(out, "Memory", memory)
            }
            _ => writeln!(out, "No samples in this period."),
        }
    }
}

pub async fn show(
    client: &ApiClient,
    service: Option<&str>,
    period: u32,
) -> Result<ServiceMetrics> {
    let service_id = client.resolve_service_id(service).await?;
    let (current, data_points) = tokio::try_join!(
        client.service_metrics(service_id),
        client.service_metrics_history(service_id, period)
    )?;
    Ok(ServiceMetrics {
        service_id,
        period_seconds: period,
        current,
        cpu_percent: Trend::of(data_points.iter().map(|point| point.cpu_usage_percent)),
        memory_percent: Trend::of(data_points.iter().map(|point| point.memory_usage_percent)),
        data_points,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::output::{render_json, render_text};
    use wiremock::MockServer;

    async fn serve_metrics(server: &MockServer, instances: i64, points: serde_json::Value) {
        serve(
            server,
            &format!("/api/v1/web-services/{SERVICE_ID}/metrics"),
            serde_json::json!({
                "cpu_usage_percent": 24.0, "memory_usage_bytes": 134217728, "memory_limit_bytes": 536870912,
                "memory_usage_percent": 25.0, "instance_count": instances
            }),
        )
        .await;
        serve(
            server,
            &format!("/api/v1/web-services/{SERVICE_ID}/metrics/history"),
            serde_json::json!({ "data_points": points, "period_seconds": 3600 }),
        )
        .await;
    }

    #[test]
    fn periods_accept_units_and_plain_seconds() {
        for (text, seconds) in [
            ("90s", 90),
            ("30m", 1800),
            ("1h", 3600),
            ("7d", 604_800),
            ("60", 60),
        ] {
            assert_eq!(parse_period(text), Ok(seconds));
        }
    }

    #[test]
    fn periods_outside_the_window_are_refused() {
        for text in [
            "",
            "h",
            "0h",
            "59s",
            "8d",
            "-1h",
            "1w",
            "99999999999d",
            "1ч",
        ] {
            assert!(parse_period(text).is_err(), "{text}");
        }
    }

    #[tokio::test]
    async fn shows_usage_and_trend() {
        let server = MockServer::start().await;
        serve_metrics(
            &server,
            2,
            serde_json::json!([
                { "timestamp": "2026-12-22T10:00:00Z", "cpu_usage_percent": 10.0, "memory_usage_percent": 20.0 },
                { "timestamp": "2026-12-22T10:01:00Z", "cpu_usage_percent": 30.0, "memory_usage_percent": 40.0 }
            ]),
        )
        .await;

        let report = show(&client_for(&server), Some(SERVICE_ID), 3600)
            .await
            .unwrap();

        let text = render_text(&report);
        assert!(text.contains("Instances: 2"));
        assert!(text.contains("128 of 512 MB"));
        assert!(text.contains("10.0% / 20.0% / 30.0%"));
        assert_eq!(render_json(&report)["cpu_percent"]["avg"], 20.0);
    }

    #[tokio::test]
    async fn a_stopped_service_says_nothing_is_running() {
        let server = MockServer::start().await;
        serve_metrics(&server, 0, serde_json::json!([])).await;

        let report = show(&client_for(&server), Some(SERVICE_ID), 3600)
            .await
            .unwrap();

        assert_eq!(
            render_text(&report),
            "No running instances.\nNo samples in this period.\n"
        );
    }
}
