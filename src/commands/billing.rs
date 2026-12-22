use crate::api::{ApiClient, Balance, Invoice, SpendingLimit, SpendingLimitUpdate, Usage};
use crate::output::{write_table, Report};
use anyhow::{anyhow, bail, Result};
use colored::Colorize;
use dialoguer::Confirm;
use serde::Serialize;
use std::fs::OpenOptions;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use tabled::Tabled;

const LARGEST_LIMIT_CENTS: i64 = 10_000_000;

fn euros(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let magnitude = cents.unsigned_abs();
    format!("{sign}€{}.{:02}", magnitude / 100, magnitude % 100)
}

/// Whole euros or up to two decimals, read without floating point.
pub fn parse_euros(text: &str) -> Result<i64, String> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let is_number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !is_number(whole) || !is_number(fraction) || fraction.len() > 2 {
        return Err("expected an amount in euros, such as 50 or 12.50".to_string());
    }
    let cents = format!("{whole}{fraction:0<2}")
        .parse::<i64>()
        .unwrap_or(i64::MAX);
    match cents {
        0 => {
            Err("a limit of 0 would mean no limit; use `runsite billing limit disable`".to_string())
        }
        1..=LARGEST_LIMIT_CENTS => Ok(cents),
        _ => Err(format!(
            "the largest limit is {}",
            euros(LARGEST_LIMIT_CENTS)
        )),
    }
}

pub fn parse_month(text: &str) -> Result<String, String> {
    // chrono alone would accept a signed or space-padded year.
    let has_month_shape = text.len() == 7
        && text.bytes().enumerate().all(|(position, byte)| {
            if position == 4 {
                byte == b'-'
            } else {
                byte.is_ascii_digit()
            }
        });
    let is_month = has_month_shape
        && chrono::NaiveDate::parse_from_str(&format!("{text}-01"), "%Y-%m-%d").is_ok();
    if is_month {
        Ok(text.to_string())
    } else {
        Err("expected a month as YYYY-MM, such as 2026-11".to_string())
    }
}

impl Report for Balance {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Available:    {}", euros(self.available_cents))?;
        writeln!(out, "Balance:      {}", euros(self.balance_cents))?;
        if self.trial_credit_cents > 0 {
            let expiry = self
                .trial_expires_at
                .map(|moment| format!(" (expires {})", moment.format("%Y-%m-%d")))
                .unwrap_or_default();
            writeln!(
                out,
                "Trial credit: {}{expiry}",
                euros(self.trial_credit_cents)
            )?;
        }
        match self.estimated_days_left {
            Some(_) if self.available_cents <= 0 => writeln!(
                out,
                "Spending:     {} per day",
                euros(self.daily_burn_cents)
            )?,
            Some(days) => writeln!(
                out,
                "Spending:     {} per day, enough for about {days:.1} days",
                euros(self.daily_burn_cents)
            )?,
            None => writeln!(out, "Spending:     nothing paid is running")?,
        }
        if self.credit_line_cents > 0 {
            writeln!(
                out,
                "Credit line:  running services are kept until {}",
                euros(-self.credit_line_cents)
            )?;
        }
        if self.services_stopped {
            writeln!(
                out,
                "Paid services are stopped: the money ran out or the spending limit was reached."
            )?;
        } else if !self.can_start_paid_services {
            writeln!(
                out,
                "Not enough money to start a paid resource. Top up in the dashboard."
            )?;
        }
        Ok(())
    }
}

#[derive(Tabled)]
struct UsageRow {
    #[tabled(rename = "NAME")]
    name: String,
    #[tabled(rename = "TYPE")]
    resource_type: String,
    #[tabled(rename = "PLAN")]
    plan: String,
    #[tabled(rename = "RUNNING")]
    running: &'static str,
    #[tabled(rename = "HOURS")]
    hours: String,
    #[tabled(rename = "COST")]
    cost: String,
}

impl Report for Usage {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let mut resources: Vec<_> = self
            .service_groups
            .iter()
            .flat_map(|group| &group.services)
            .collect();
        resources.sort_by_key(|resource| std::cmp::Reverse(resource.cost_cents));
        let rows = resources
            .into_iter()
            .map(|resource| UsageRow {
                name: resource.resource_name.clone(),
                resource_type: resource.resource_type.clone(),
                plan: resource.plan_name.clone(),
                running: if resource.is_active { "yes" } else { "no" },
                hours: format!("{:.1}", resource.hours_used),
                cost: euros(resource.cost_cents),
            })
            .collect();
        write_table(out, rows)?;
        writeln!(
            out,
            "Total since {}: {}",
            self.period_start.format("%Y-%m-%d"),
            euros(self.total_cost_cents)
        )
    }
}

#[derive(Tabled)]
struct InvoiceRow {
    #[tabled(rename = "MONTH")]
    month: String,
    #[tabled(rename = "CHARGES")]
    charges: String,
    #[tabled(rename = "TOP-UPS")]
    topups: String,
    #[tabled(rename = "REFUNDS")]
    refunds: String,
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Invoices(pub Vec<Invoice>);

impl Report for Invoices {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let rows = self
            .0
            .iter()
            .map(|invoice| InvoiceRow {
                month: if invoice.is_current {
                    format!("{} (in progress)", invoice.month_key)
                } else {
                    invoice.month_key.clone()
                },
                charges: euros(invoice.total_charges_cents.abs()),
                topups: euros(invoice.total_topups_cents),
                refunds: euros(invoice.total_refunds_cents.abs()),
            })
            .collect();
        write_table(out, rows)
    }
}

#[derive(Debug, Serialize)]
pub struct StatementSaved {
    pub month: String,
    pub file: PathBuf,
}

impl Report for StatementSaved {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Saved the {} statement to {}",
            self.month,
            self.file.display()
        )
    }
}

/// The limit in force; a stored amount of 0 limits nothing.
fn active_limit_cents(limit: &SpendingLimit) -> Option<i64> {
    (limit.spending_limit_enabled && limit.spending_limit_cents > 0)
        .then_some(limit.spending_limit_cents)
}

fn describe_limit_cents(limit_cents: Option<i64>) -> String {
    limit_cents.map_or_else(|| "off".to_string(), euros)
}

impl Report for SpendingLimit {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Monthly limit: {}",
            describe_limit_cents(active_limit_cents(self))
        )?;
        writeln!(
            out,
            "This month:    {}",
            euros(self.current_month_spend_cents)
        )?;
        writeln!(
            out,
            "Full month:    {} at the current rate",
            euros(self.monthly_forecast_cents)
        )?;
        if self.services_stopped_by_limit {
            writeln!(
                out,
                "Paid services are stopped: the money ran out or the spending limit was reached."
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RestartAdvice {
    StartServices,
    TopUpFirst,
}

#[derive(Debug, Serialize)]
pub struct LimitChanged {
    #[serde(flatten)]
    pub limit: SpendingLimit,
    /// `None` when there was no limit before.
    pub previous_limit_cents: Option<i64>,
    /// Set when the change released a stopped account.
    pub restart_advice: Option<RestartAdvice>,
}

impl Report for LimitChanged {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Previous limit: {}",
            describe_limit_cents(self.previous_limit_cents)
        )?;
        self.limit.write_text(out)?;
        match self.restart_advice {
            Some(RestartAdvice::StartServices) => writeln!(
                out,
                "Stopped services do not start by themselves. Use `runsite service start` and `runsite db start`."
            )?,
            Some(RestartAdvice::TopUpFirst) => writeln!(
                out,
                "There is not enough money to start the stopped services. A person must top up in the dashboard first."
            )?,
            None => {}
        }
        Ok(())
    }
}

pub async fn balance(client: &ApiClient) -> Result<Balance> {
    client.balance().await
}

pub async fn usage(client: &ApiClient) -> Result<Usage> {
    client.usage().await
}

pub async fn invoices(client: &ApiClient, limit: u8) -> Result<Invoices> {
    Ok(Invoices(client.invoices(limit).await?))
}

pub async fn download_statement(
    client: &ApiClient,
    month: &str,
    file: Option<&Path>,
) -> Result<StatementSaved> {
    let target = file
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(format!("runsite-statement-{month}.pdf")));
    if target.exists() {
        bail!(
            "{} already exists; pass another path with --file",
            target.display()
        );
    }
    let statement = client.statement_pdf(month).await?;
    let could_not_write =
        |error: io::Error| anyhow!("could not write {}: {error}", target.display());
    let mut handle = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(could_not_write)?;
    if let Err(error) = handle.write_all(&statement) {
        // A partial file would block the next attempt.
        let _ = std::fs::remove_file(&target);
        return Err(could_not_write(error));
    }
    Ok(StatementSaved {
        month: month.to_string(),
        file: target,
    })
}

pub async fn show_limit(client: &ApiClient) -> Result<SpendingLimit> {
    client.spending_limit().await
}

/// `None` turns the limit off. An account that is already stopped has nothing left to stop.
fn stop_warning(current: &SpendingLimit, new_limit_cents: Option<i64>) -> Option<String> {
    if current.services_stopped_by_limit {
        return None;
    }
    new_limit_cents
        .filter(|cents| *cents <= current.current_month_spend_cents)
        .map(|_| {
            format!(
                "This month has already cost {}, so every paid service will be stopped within about 10 minutes.",
                euros(current.current_month_spend_cents)
            )
        })
}

/// Changing the limit releases the account even when it was stopped by an empty
/// balance. The limit is already changed here, so a failed request is not an error.
async fn restart_advice(client: &ApiClient) -> RestartAdvice {
    match client.balance().await {
        Ok(balance) if !balance.can_start_paid_services => RestartAdvice::TopUpFirst,
        _ => RestartAdvice::StartServices,
    }
}

fn ensure_can_confirm(skip_confirmation: bool, has_terminal: bool) -> Result<()> {
    if skip_confirmation || has_terminal {
        return Ok(());
    }
    bail!("changing the spending limit needs confirmation; pass --yes to skip the prompt")
}

pub async fn change_limit(
    client: &ApiClient,
    new_limit_cents: Option<i64>,
    skip_confirmation: bool,
) -> Result<LimitChanged> {
    ensure_can_confirm(skip_confirmation, io::stdin().is_terminal())?;
    let current = client.spending_limit().await?;
    let previous_limit_cents = active_limit_cents(&current);
    if let Some(warning) = stop_warning(&current, new_limit_cents) {
        eprintln!("{}: {warning}", "warning".yellow());
    }
    if !skip_confirmation {
        let new_limit = describe_limit_cents(new_limit_cents);
        let confirmed = Confirm::new()
            .with_prompt(format!(
                "Change the monthly spending limit from {} to {new_limit}?",
                describe_limit_cents(previous_limit_cents)
            ))
            .default(false)
            .interact()?;
        if !confirmed {
            bail!("aborted");
        }
    }
    let limit = client
        .update_spending_limit(&SpendingLimitUpdate {
            spending_limit_cents: new_limit_cents,
            spending_limit_enabled: new_limit_cents.is_some(),
        })
        .await?;
    let was_released = current.services_stopped_by_limit && !limit.services_stopped_by_limit;
    let restart_advice = if was_released {
        Some(restart_advice(client).await)
    } else {
        None
    };
    Ok(LimitChanged {
        limit,
        previous_limit_cents,
        restart_advice,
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

    const BALANCE_PATH: &str = "/api/v1/billing/balance";
    const LIMIT_PATH: &str = "/api/v1/billing/spending-limit";

    fn limit_json(cents: i64, enabled: bool, spend: i64, stopped: bool) -> serde_json::Value {
        json!({
            "spending_limit_cents": cents, "spending_limit_enabled": enabled,
            "current_month_spend_cents": spend, "percentage_used": 25.0, "daily_burn_rate_cents": 100,
            "monthly_forecast_cents": 3100, "services_stopped_by_limit": stopped
        })
    }

    fn balance_json(days_left: Option<f64>, can_start: bool) -> serde_json::Value {
        json!({
            "currency": "EUR", "balance_cents": 1200, "trial_credit_cents": 300,
            "trial_expires_at": "2026-12-30T00:00:00Z", "available_cents": 1500, "credit_line_cents": 1000,
            "daily_burn_cents": 100, "estimated_days_left": days_left, "services_stopped": false, "can_start_paid_services": can_start
        })
    }

    #[test]
    fn euros_are_parsed_exactly() {
        for (text, cents) in [
            ("50", 5000),
            ("12.5", 1250),
            ("12.05", 1205),
            ("0.01", 1),
            ("100000", 10_000_000),
        ] {
            assert_eq!(parse_euros(text), Ok(cents), "{text}");
        }
        for text in [
            "",
            "0",
            "0.00",
            "-5",
            "1.234",
            "1.",
            ".5",
            "1e3",
            "100000.01",
            "99999999999999999999",
        ] {
            assert!(parse_euros(text).is_err(), "{text}");
        }
    }

    #[test]
    fn months_are_checked() {
        assert!(parse_month("2026-11").is_ok());
        for text in [
            "2026-13", "2026-1", "26-11", "../../x", "+026-11", " 026-11", "-026-11", "2026- 1",
        ] {
            assert!(parse_month(text).is_err(), "{text}");
        }
    }

    #[test]
    fn negative_amounts_keep_the_sign_in_front() {
        assert_eq!(euros(-5), "-€0.05");
        assert_eq!(euros(123_456), "€1234.56");
    }

    #[tokio::test]
    async fn balance_shows_runway_and_keeps_cents_in_json() {
        let server = MockServer::start().await;
        serve(&server, BALANCE_PATH, balance_json(Some(15.0), true)).await;

        let report = balance(&client_for(&server)).await.unwrap();

        let text = render_text(&report);
        assert!(text.contains("Available:    €15.00"));
        assert!(text.contains("about 15.0 days"));
        assert!(text.contains("expires 2026-12-30"));
        assert!(text.contains("until -€10.00"));
        assert_eq!(render_json(&report)["available_cents"], 1500);
    }

    #[tokio::test]
    async fn balance_in_debt_shows_spending_without_days_left() {
        let server = MockServer::start().await;
        let mut body = balance_json(Some(0.0), true);
        body["balance_cents"] = json!(-320);
        body["trial_credit_cents"] = json!(0);
        body["available_cents"] = json!(-320);
        serve(&server, BALANCE_PATH, body).await;

        let text = render_text(&balance(&client_for(&server)).await.unwrap());

        assert!(text.contains("Available:    -€3.20"));
        assert!(text.contains("Spending:     €1.00 per day\n"));
        assert!(!text.contains("days"));
    }

    #[tokio::test]
    async fn balance_says_when_nothing_can_be_started() {
        let server = MockServer::start().await;
        serve(&server, BALANCE_PATH, balance_json(None, false)).await;

        let text = render_text(&balance(&client_for(&server)).await.unwrap());

        assert!(text.contains("nothing paid is running"));
        assert!(text.contains("Not enough money"));
    }

    #[tokio::test]
    async fn an_older_server_is_explained() {
        let server = MockServer::start().await;
        expect_request(
            &server,
            "GET",
            BALANCE_PATH,
            404,
            json!({"detail": "Not Found"}),
        )
        .await;

        let error = balance(&client_for(&server)).await.unwrap_err();

        assert!(error.to_string().contains("does not support billing"));
    }

    #[tokio::test]
    async fn usage_lists_the_most_expensive_first() {
        let server = MockServer::start().await;
        let resource = |name: &str, cost: i64| {
            json!({"resource_type": "web_service", "resource_id": SERVICE_ID, "resource_name": name,
                   "plan_name": "Starter", "hours_used": 10.0, "cost_cents": cost, "is_active": true})
        };
        serve(
            &server,
            "/api/v1/billing/usage",
            json!({"period_start": "2026-12-01T00:00:00Z", "period_end": "2026-12-31T23:59:59Z",
                   "total_cost_cents": 500, "service_groups": [
                       {"category": "Web", "total_cost_cents": 500,
                        "services": [resource("cheap", 100), resource("costly", 400)]}]}),
        )
        .await;

        let text = render_text(&usage(&client_for(&server)).await.unwrap());

        assert!(text.find("costly") < text.find("cheap"));
        assert!(text.contains("Total since 2026-12-01: €5.00"));
    }

    #[tokio::test]
    async fn invoices_mark_the_month_in_progress() {
        let server = MockServer::start().await;
        serve(
            &server,
            "/api/v1/billing/invoices",
            json!({"invoices": [{"month_key": "2026-12", "is_current": true, "total_charges_cents": -900,
                                 "total_topups_cents": 1000, "total_refunds_cents": 0}]}),
        )
        .await;

        let text = render_text(&invoices(&client_for(&server), 12).await.unwrap());

        assert!(text.contains("2026-12 (in progress)"));
        assert!(text.contains("€9.00"));
    }

    #[tokio::test]
    async fn a_statement_is_saved_once_and_never_overwritten() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/billing/invoices/2026-11/pdf"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF-test".to_vec()))
            .expect(1)
            .mount(&server)
            .await;
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("november.pdf");
        let client = client_for(&server);

        download_statement(&client, "2026-11", Some(&target))
            .await
            .unwrap();
        let second = download_statement(&client, "2026-11", Some(&target)).await;

        assert_eq!(std::fs::read(&target).unwrap(), b"%PDF-test");
        assert!(second.unwrap_err().to_string().contains("already exists"));
    }

    #[tokio::test]
    async fn an_unwritable_target_says_why() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/billing/invoices/2026-11/pdf"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"%PDF-test".to_vec()))
            .mount(&server)
            .await;
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("missing").join("november.pdf");

        let error = download_statement(&client_for(&server), "2026-11", Some(&target))
            .await
            .unwrap_err()
            .to_string();

        let prefix = format!("could not write {}: ", target.display());
        assert!(error.len() > prefix.len() && error.starts_with(&prefix));
    }

    #[tokio::test]
    async fn a_month_without_activity_leaves_no_file() {
        let server = MockServer::start().await;
        expect_request(
            &server,
            "GET",
            "/api/v1/billing/invoices/2020-01/pdf",
            404,
            json!({"detail": "No billing activity in this month"}),
        )
        .await;
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("empty.pdf");

        let error = download_statement(&client_for(&server), "2020-01", Some(&target))
            .await
            .unwrap_err();

        assert_eq!(error.to_string(), "No billing activity in this month");
        assert!(!target.exists());
    }

    async fn expect_limit_update(
        server: &MockServer,
        body: serde_json::Value,
        answer: serde_json::Value,
    ) {
        Mock::given(method("PUT"))
            .and(path(LIMIT_PATH))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .expect(1)
            .mount(server)
            .await;
    }

    fn raised_limit_json(restart_advice: &str) -> serde_json::Value {
        let mut expected = limit_json(5000, true, 2000, false);
        expected["previous_limit_cents"] = json!(2000);
        expected["restart_advice"] = json!(restart_advice);
        expected
    }

    /// Raises the limit of a stopped account; the update answers `still_stopped`.
    async fn raise_limit_of_stopped_account(
        server: &MockServer,
        still_stopped: bool,
    ) -> LimitChanged {
        serve(server, LIMIT_PATH, limit_json(2000, true, 2000, true)).await;
        expect_limit_update(
            server,
            json!({"spending_limit_cents": 5000, "spending_limit_enabled": true}),
            limit_json(5000, true, 2000, still_stopped),
        )
        .await;
        change_limit(&client_for(server), Some(5000), true)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn releasing_a_funded_account_says_how_to_start_services() {
        let server = MockServer::start().await;
        expect_request(&server, "GET", BALANCE_PATH, 200, balance_json(None, true)).await;

        let report = raise_limit_of_stopped_account(&server, false).await;

        let text = render_text(&report);
        assert!(text.contains("Previous limit: €20.00"));
        assert!(text.contains("Monthly limit: €50.00"));
        assert!(text.contains("runsite service start"));
        assert!(text.contains("runsite db start"));
        assert_eq!(render_json(&report), raised_limit_json("start_services"));
    }

    #[tokio::test]
    async fn releasing_an_account_without_money_asks_for_a_top_up() {
        let server = MockServer::start().await;
        expect_request(&server, "GET", BALANCE_PATH, 200, balance_json(None, false)).await;

        let report = raise_limit_of_stopped_account(&server, false).await;

        let text = render_text(&report);
        assert!(text.contains("not enough money"));
        assert!(text.contains("top up in the dashboard"));
        assert!(!text.contains("runsite service start"));
        assert_eq!(render_json(&report), raised_limit_json("top_up_first"));
    }

    #[tokio::test]
    async fn a_failed_balance_request_keeps_the_plain_hint() {
        let server = MockServer::start().await;
        expect_request(&server, "GET", BALANCE_PATH, 500, json!({"detail": "boom"})).await;

        let report = raise_limit_of_stopped_account(&server, false).await;

        assert!(render_text(&report).contains("runsite service start"));
        assert_eq!(render_json(&report), raised_limit_json("start_services"));
    }

    #[tokio::test]
    async fn an_account_that_stays_stopped_gets_no_start_hint() {
        let server = MockServer::start().await;

        let report = raise_limit_of_stopped_account(&server, true).await;

        assert_eq!(report.restart_advice, None);
        assert!(render_text(&report).contains("Paid services are stopped"));
    }

    #[test]
    fn a_change_without_a_terminal_needs_yes() {
        assert!(ensure_can_confirm(false, false).is_err());
        assert!(ensure_can_confirm(true, false).is_ok());
        assert!(ensure_can_confirm(false, true).is_ok());
    }

    #[tokio::test]
    async fn a_debt_is_shown_with_its_minus() {
        let server = MockServer::start().await;
        let mut debt = balance_json(Some(0.0), false);
        debt["balance_cents"] = json!(-450);
        debt["available_cents"] = json!(-450);
        debt["trial_credit_cents"] = json!(0);
        serve(&server, BALANCE_PATH, debt).await;

        let report = balance(&client_for(&server)).await.unwrap();

        let text = render_text(&report);
        assert!(text.contains("Available:    -€4.50"));
        assert!(text.contains("Balance:      -€4.50"));
        assert!(!text.contains("Trial credit"));
        assert_eq!(render_json(&report)["available_cents"], -450);
    }

    #[test]
    fn invoice_options_are_checked_while_parsing() {
        use clap::Parser;
        let accepts = |arguments: &[&str]| {
            let command = ["runsite", "billing"].iter().chain(arguments);
            crate::cli::Cli::try_parse_from(command).is_ok()
        };
        assert!(accepts(&["invoices", "--download", "2026-11"]));
        assert!(accepts(&[
            "invoices",
            "--download",
            "2026-11",
            "--file",
            "x.pdf"
        ]));
        assert!(!accepts(&["invoices", "--file", "x.pdf"]));
        assert!(!accepts(&[
            "invoices",
            "--download",
            "2026-11",
            "--limit",
            "3"
        ]));
        assert!(accepts(&["limit"]));
        assert!(accepts(&["limit", "set", "12.50"]));
        assert!(!accepts(&["limit", "set", "0"]));
    }

    #[tokio::test]
    async fn disabling_sends_no_amount() {
        let server = MockServer::start().await;
        serve(&server, LIMIT_PATH, limit_json(2000, true, 500, false)).await;
        expect_limit_update(
            &server,
            json!({"spending_limit_enabled": false}),
            limit_json(2000, false, 500, false),
        )
        .await;

        let report = change_limit(&client_for(&server), None, true)
            .await
            .unwrap();

        assert!(render_text(&report).contains("Monthly limit: off"));
        assert_eq!(report.restart_advice, None);
    }

    #[test]
    fn a_limit_at_or_below_the_spend_warns() {
        let current: SpendingLimit =
            serde_json::from_value(limit_json(2000, true, 1000, false)).unwrap();
        assert!(stop_warning(&current, Some(1000)).is_some());
        assert!(stop_warning(&current, Some(1001)).is_none());
        assert!(stop_warning(&current, None).is_none());

        let stopped: SpendingLimit =
            serde_json::from_value(limit_json(2000, true, 3000, true)).unwrap();
        assert!(stop_warning(&stopped, Some(2500)).is_none());
    }
}
