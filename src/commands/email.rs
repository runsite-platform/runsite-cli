use crate::api::{ApiClient, Connection, EmailDomain, EmailService, EmailStats};
use crate::output::format::{format_time, or_placeholder};
use crate::output::{write_table, Report};
use anyhow::{anyhow, Result};
use serde::Serialize;
use std::io::{self, Write};
use tabled::Tabled;

fn mode_label(service: &EmailService) -> &'static str {
    if service.sandbox_mode {
        "sandbox"
    } else {
        "production"
    }
}

fn yes_or_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn domain_status_label(domain: &EmailDomain) -> String {
    if domain.suspended {
        format!("{}, on hold", domain.status)
    } else {
        domain.status.clone()
    }
}

/// One record per block, not a table: DKIM values are too long for a column
/// and have to be copied whole.
fn write_dns_records(out: &mut dyn Write, domain: &EmailDomain) -> io::Result<()> {
    for record in &domain.dns_records {
        let optional_note = if record.optional { " (optional)" } else { "" };
        writeln!(
            out,
            "  {} {}{optional_note}",
            record.record_type, record.name
        )?;
        writeln!(out, "    {}", record.value)?;
    }
    Ok(())
}

fn write_hold_hint(out: &mut dyn Write, domain: &EmailDomain) -> io::Result<()> {
    writeln!(
        out,
        "{} is on hold: it must be a verified custom domain of the linked service.",
        domain.name
    )
}

#[derive(Tabled)]
struct EmailServiceRow {
    #[tabled(rename = "NAME")]
    name: String,
    #[tabled(rename = "MODE")]
    mode: &'static str,
    #[tabled(rename = "ACTIVE")]
    active: &'static str,
    #[tabled(rename = "LIVE DOMAIN")]
    live_domain: &'static str,
    #[tabled(rename = "LINKED SERVICE")]
    linked_service: String,
    #[tabled(rename = "ID")]
    id: String,
}

impl From<&EmailService> for EmailServiceRow {
    fn from(service: &EmailService) -> Self {
        Self {
            name: service.name.clone(),
            mode: mode_label(service),
            active: yes_or_no(service.is_active),
            live_domain: yes_or_no(service.has_live_domain),
            linked_service: or_placeholder(service.web_service_name.as_deref()),
            id: service.id.to_string(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct EmailServices(pub Vec<EmailService>);

impl Report for EmailServices {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        write_table(out, self.0.iter().map(EmailServiceRow::from).collect())
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct EmailServiceDetails(pub EmailService);

impl Report for EmailServiceDetails {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let service = &self.0;
        writeln!(out, "Name:           {}", service.name)?;
        writeln!(out, "ID:             {}", service.id)?;
        writeln!(out, "Mode:           {}", mode_label(service))?;
        writeln!(out, "Active:         {}", yes_or_no(service.is_active))?;
        writeln!(
            out,
            "Live domain:    {}",
            yes_or_no(service.has_live_domain)
        )?;
        writeln!(
            out,
            "Default sender: {}",
            or_placeholder(service.default_from.as_deref())
        )?;
        writeln!(
            out,
            "Linked service: {}",
            or_placeholder(service.web_service_name.as_deref())
        )?;
        writeln!(out, "Created:        {}", format_time(&service.created_at))?;
        if service.sandbox_mode {
            writeln!(
                out,
                "\nIn sandbox mode emails reach only verified recipients. Verify a sending domain to leave it."
            )?;
        }
        Ok(())
    }
}

#[derive(Tabled)]
struct EmailDomainRow {
    #[tabled(rename = "DOMAIN")]
    name: String,
    #[tabled(rename = "STATUS")]
    status: String,
    #[tabled(rename = "CREATED")]
    created: String,
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct EmailDomains(pub Vec<EmailDomain>);

impl Report for EmailDomains {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        if self.0.is_empty() {
            return writeln!(out, "No sending domains. Add one in the dashboard.");
        }
        let rows = self
            .0
            .iter()
            .map(|domain| EmailDomainRow {
                name: domain.name.clone(),
                status: domain_status_label(domain),
                created: format_time(&domain.created_at),
            })
            .collect();
        write_table(out, rows)?;
        for domain in &self.0 {
            if domain.suspended {
                writeln!(out)?;
                write_hold_hint(out, domain)?;
            }
            if !domain.is_verified() && !domain.dns_records.is_empty() {
                writeln!(out, "\nDNS records for {}:", domain.name)?;
                write_dns_records(out, domain)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct EmailDomainChecked(pub EmailDomain);

impl Report for EmailDomainChecked {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let domain = &self.0;
        if domain.is_verified() {
            writeln!(out, "Domain {} is verified.", domain.name)?;
        } else {
            writeln!(
                out,
                "Domain {} is still {}. New DNS records can take a while to become visible.",
                domain.name, domain.status
            )?;
            if !domain.dns_records.is_empty() {
                writeln!(out, "These records must exist:")?;
                write_dns_records(out, domain)?;
            }
        }
        if domain.suspended {
            write_hold_hint(out, domain)?;
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct EmailStatistics(pub EmailStats);

impl Report for EmailStatistics {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let stats = &self.0;
        writeln!(
            out,
            "Sent:      {} ({} today)",
            stats.total_sent, stats.sent_today
        )?;
        writeln!(
            out,
            "Delivered: {} ({:.1}%)",
            stats.total_delivered, stats.delivery_rate
        )?;
        writeln!(
            out,
            "Bounced:   {} ({:.1}%)",
            stats.total_bounced, stats.bounce_rate
        )?;
        writeln!(out, "Failed:    {}", stats.total_failed)
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct EmailConnected {
    pub connection: Connection,
    #[serde(skip)]
    pub email_service_name: String,
}

impl Report for EmailConnected {
    /// The API names only the variable that holds the key.
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Connected email service {}. The sending key is saved as {}, with the API URL next to it.",
            self.email_service_name, self.connection.env_var_key
        )?;
        writeln!(out, "Deploy or restart the service to pick it up.")
    }
}

pub async fn list(client: &ApiClient) -> Result<EmailServices> {
    Ok(EmailServices(client.email_services().await?))
}

pub async fn status(client: &ApiClient, email_service: &str) -> Result<EmailServiceDetails> {
    Ok(EmailServiceDetails(
        client.resolve_email_service(email_service).await?,
    ))
}

pub async fn domains(client: &ApiClient, email_service: &str) -> Result<EmailDomains> {
    let target = client.resolve_email_service(email_service).await?;
    Ok(EmailDomains(client.email_domains(target.id).await?))
}

pub async fn verify(
    client: &ApiClient,
    email_service: &str,
    domain: &str,
) -> Result<EmailDomainChecked> {
    let target = client.resolve_email_service(email_service).await?;
    let domains = client.email_domains(target.id).await?;
    let domain_id = domains
        .iter()
        .find(|candidate| {
            candidate.name.eq_ignore_ascii_case(domain) || candidate.id.to_string() == domain
        })
        .map(|found| found.id)
        .ok_or_else(|| unknown_domain(&target.name, domain, &domains))?;
    Ok(EmailDomainChecked(
        client.verify_email_domain(target.id, domain_id).await?,
    ))
}

fn unknown_domain(email_service: &str, domain: &str, domains: &[EmailDomain]) -> anyhow::Error {
    if domains.is_empty() {
        return anyhow!(
            "email service '{email_service}' has no sending domains. Add one in the dashboard"
        );
    }
    let known: Vec<_> = domains.iter().map(|known| known.name.as_str()).collect();
    anyhow!(
        "domain '{domain}' not found in email service '{email_service}'. Available: {}",
        known.join(", ")
    )
}

pub async fn stats(client: &ApiClient, email_service: &str) -> Result<EmailStatistics> {
    let target = client.resolve_email_service(email_service).await?;
    Ok(EmailStatistics(client.email_stats(target.id).await?))
}

pub async fn connect(
    client: &ApiClient,
    email_service: &str,
    service: Option<&str>,
) -> Result<EmailConnected> {
    let target = client.resolve_email_service(email_service).await?;
    let service_id = client.resolve_service_id(service).await?;
    Ok(EmailConnected {
        connection: client
            .connect_service(service_id, "email_service", target.id)
            .await?,
        email_service_name: target.name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::output::{render_json, render_text};
    use serde_json::{json, Value};
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const EMAIL_ID: &str = "3f2a1b4c-0000-4000-8000-00000000000a";
    const OTHER_EMAIL_ID: &str = "3f2a1b4c-0000-4000-8000-00000000000b";
    const DOMAIN_ID: &str = "3f2a1b4c-0000-4000-8000-00000000000c";
    const LIST_ROUTE: &str = "/api/v1/email/services";

    fn email_route(suffix: &str) -> String {
        format!("{LIST_ROUTE}/{EMAIL_ID}{suffix}")
    }

    fn service_json(id: &str, sandbox_mode: bool) -> Value {
        json!({
            "id": id, "name": "shop-mail", "is_active": true, "sandbox_mode": sandbox_mode,
            "has_live_domain": !sandbox_mode, "default_from": null, "web_service_id": SERVICE_ID,
            "web_service_name": "shop-api", "system_managed": false,
            "created_at": "2026-12-22T10:00:00Z"
        })
    }

    fn domain_json(status: &str, suspended: bool) -> Value {
        json!({
            "id": DOMAIN_ID, "name": "example.com", "status": status, "suspended": suspended,
            "dns_records": [
                {"type": "TXT", "name": "mail._domainkey", "value": "v=DKIM1; p=KEY",
                 "purpose": "dkim", "optional": false},
                {"type": "TXT", "name": "_dmarc", "value": "v=DMARC1; p=none",
                 "purpose": "dmarc", "optional": true}
            ],
            "created_at": "2026-12-22T10:00:00Z"
        })
    }

    async fn serve_services(server: &MockServer, services: Vec<Value>) {
        let total = services.len();
        serve(
            server,
            LIST_ROUTE,
            json!({"email_services": services, "total": total}),
        )
        .await;
    }

    async fn serve_domain(server: &MockServer, domain: Value) {
        serve(
            server,
            &email_route("/domains"),
            json!({"domains": [domain], "total": 1}),
        )
        .await;
    }

    #[tokio::test]
    async fn list_shows_mode_and_linked_service() {
        let server = MockServer::start().await;
        serve_services(&server, vec![service_json(EMAIL_ID, true)]).await;

        let report = list(&client_for(&server)).await.unwrap();

        let text = render_text(&report);
        assert!(text.contains("shop-mail") && text.contains("sandbox"));
        assert!(text.contains("shop-api") && text.contains(EMAIL_ID));
        assert_eq!(render_json(&report)[0]["sandbox_mode"], true);
    }

    #[tokio::test]
    async fn status_finds_a_name_even_with_a_project_selected() {
        let server = MockServer::start().await;
        serve_services(&server, vec![service_json(EMAIL_ID, true)]).await;

        let report = status(&client_in_project(&server, Some(PROJECT_ID)), "shop-mail")
            .await
            .unwrap();

        assert!(render_text(&report).contains("reach only verified recipients"));
    }

    #[tokio::test]
    async fn status_reads_an_id_directly() {
        let server = MockServer::start().await;
        serve(&server, &email_route(""), service_json(EMAIL_ID, false)).await;

        let report = status(&client_for(&server), EMAIL_ID).await.unwrap();

        let text = render_text(&report);
        assert!(text.contains("production"));
        assert!(!text.contains("sandbox"));
    }

    #[tokio::test]
    async fn a_name_shared_by_two_email_services_asks_for_the_id() {
        let server = MockServer::start().await;
        let services = [EMAIL_ID, OTHER_EMAIL_ID].map(|id| service_json(id, false));
        serve_services(&server, services.to_vec()).await;

        let error = stats(&client_for(&server), "shop-mail").await.unwrap_err();

        assert!(error
            .to_string()
            .starts_with("multiple email services named 'shop-mail'. Use the ID instead:"));
    }

    #[tokio::test]
    async fn domains_print_dns_records_only_until_verified() {
        for (domain_status, shows_records) in [("pending", true), ("verified", false)] {
            let server = MockServer::start().await;
            serve_services(&server, vec![service_json(EMAIL_ID, true)]).await;
            serve_domain(&server, domain_json(domain_status, false)).await;

            let report = domains(&client_for(&server), "shop-mail").await.unwrap();

            let text = render_text(&report);
            assert!(text.contains(domain_status));
            assert_eq!(text.contains("v=DKIM1; p=KEY"), shows_records);
            assert_eq!(text.contains("TXT _dmarc (optional)"), shows_records);
            assert_eq!(render_json(&report)[0]["dns_records"][0]["type"], "TXT");
        }
    }

    #[tokio::test]
    async fn missing_dns_records_are_an_empty_list() {
        let server = MockServer::start().await;
        serve_services(&server, vec![service_json(EMAIL_ID, true)]).await;
        let mut domain = domain_json("verified", true);
        domain.as_object_mut().unwrap().remove("dns_records");
        serve_domain(&server, domain).await;

        let report = domains(&client_for(&server), "shop-mail").await.unwrap();

        assert!(render_text(&report).contains("verified, on hold"));
        assert_eq!(render_json(&report)[0]["dns_records"], json!([]));
    }

    #[tokio::test]
    async fn verify_looks_the_domain_up_by_name() {
        for (domain_status, expected) in [
            ("verified", "Domain example.com is verified.\n"),
            ("pending", "Domain example.com is still pending."),
        ] {
            let server = MockServer::start().await;
            serve_services(&server, vec![service_json(EMAIL_ID, true)]).await;
            serve_domain(&server, domain_json("pending", false)).await;
            expect_request(
                &server,
                "POST",
                &email_route(&format!("/domains/{DOMAIN_ID}/verify")),
                200,
                domain_json(domain_status, false),
            )
            .await;

            let report = verify(&client_for(&server), "shop-mail", "Example.com")
                .await
                .unwrap();

            assert!(render_text(&report).starts_with(expected));
            assert_eq!(render_json(&report)["status"], domain_status);
        }
    }

    #[tokio::test]
    async fn verify_names_the_known_domains_when_one_is_unknown() {
        let server = MockServer::start().await;
        serve_services(&server, vec![service_json(EMAIL_ID, true)]).await;
        serve_domain(&server, domain_json("pending", false)).await;

        let error = verify(&client_for(&server), "shop-mail", "example.org")
            .await
            .unwrap_err();

        assert_eq!(
            error.to_string(),
            "domain 'example.org' not found in email service 'shop-mail'. Available: example.com"
        );
    }

    #[tokio::test]
    async fn stats_show_the_rates_as_percentages() {
        let server = MockServer::start().await;
        serve_services(&server, vec![service_json(EMAIL_ID, false)]).await;
        serve(
            &server,
            &email_route("/stats"),
            json!({
                "total_sent": 10, "total_delivered": 9, "total_bounced": 1, "total_failed": 0,
                "delivery_rate": 90.0, "bounce_rate": 10.0, "sent_today": 2
            }),
        )
        .await;

        let report = stats(&client_for(&server), "shop-mail").await.unwrap();

        assert_eq!(
            render_text(&report),
            "Sent:      10 (2 today)\nDelivered: 9 (90.0%)\nBounced:   1 (10.0%)\nFailed:    0\n"
        );
    }

    #[tokio::test]
    async fn connect_sends_the_email_service_id_and_names_the_saved_key() {
        let server = MockServer::start().await;
        serve_services(&server, vec![service_json(EMAIL_ID, false)]).await;
        Mock::given(method("POST"))
            .and(path(format!(
                "/api/v1/web-services/{SERVICE_ID}/connections"
            )))
            .and(body_json(
                json!({"target_type": "email_service", "target_id": EMAIL_ID}),
            ))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "id": DOMAIN_ID, "target_type": "email_service", "env_var_key": "EMAIL_API_KEY"
            })))
            .expect(1)
            .mount(&server)
            .await;

        let report = connect(&client_for(&server), "shop-mail", Some(SERVICE_ID))
            .await
            .unwrap();

        assert!(render_text(&report).contains("saved as EMAIL_API_KEY"));
        assert_eq!(render_json(&report)["target_type"], "email_service");
    }
}
