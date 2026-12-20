use super::parse_key_value;
use crate::api::{ApiClient, BulkEnvVarItem, BulkEnvVars, EnvVar};
use crate::output::{write_table, Report};
use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::io::{self, Write};
use std::path::Path;
use tabled::Tabled;
use uuid::Uuid;

#[derive(Tabled)]
struct EnvRow {
    #[tabled(rename = "KEY")]
    key: String,
    #[tabled(rename = "VALUE")]
    value: String,
}

impl From<&EnvVar> for EnvRow {
    fn from(variable: &EnvVar) -> Self {
        Self {
            key: variable.key.clone(),
            value: variable.value.clone().unwrap_or_else(|| "***".to_string()),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct EnvVars(pub Vec<EnvVar>);

impl Report for EnvVars {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        write_table(out, self.0.iter().map(EnvRow::from).collect())
    }
}

/// The service's variables after `env set`.
#[derive(Debug, Serialize)]
pub struct EnvVarsSet {
    #[serde(skip)]
    pub set_count: usize,
    pub variables: Vec<EnvVar>,
}

impl Report for EnvVarsSet {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "{} variable(s) set.", self.set_count)
    }
}

#[derive(Debug, Serialize)]
pub struct EnvVarsDeleted {
    pub service_id: Uuid,
    pub action: &'static str,
    pub keys: Vec<String>,
}

impl Report for EnvVarsDeleted {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        for key in &self.keys {
            writeln!(out, "Deleted: {}", key)?;
        }
        Ok(())
    }
}

pub async fn list(client: &ApiClient, service: Option<&str>) -> Result<EnvVars> {
    let id = client.resolve_service_id(service).await?;
    Ok(EnvVars(client.env_vars(id).await?))
}

/// Set `vars`, after every variable in `env_file` when one is given.
///
/// In a linked folder `runsite env set KEY=VALUE` names no service, so a
/// first argument holding `=` is a variable, not a service.
pub async fn set(
    client: &ApiClient,
    service: Option<&str>,
    vars: &[String],
    env_file: Option<&Path>,
) -> Result<EnvVarsSet> {
    let (service, vars) = match service {
        Some(first) if first.contains('=') => (
            None,
            std::iter::once(first.to_string())
                .chain(vars.iter().cloned())
                .collect(),
        ),
        _ => (service, vars.to_vec()),
    };
    let file_content = env_file
        .map(|path| {
            std::fs::read_to_string(path)
                .with_context(|| format!("failed to read {}", path.display()))
        })
        .transpose()?;
    let assignments = collect_assignments(file_content.as_deref(), &vars)?;
    if assignments.is_empty() {
        bail!("no variables to set");
    }

    let id = client.resolve_service_id(service).await?;
    let existing = client.env_vars(id).await?;
    let body = BulkEnvVars {
        variables: upsert_items(&existing, &assignments),
    };
    let result = client.set_env_vars(id, &body).await?;
    Ok(EnvVarsSet {
        set_count: assignments.len(),
        variables: result.environment_variables,
    })
}

/// The file's variables, then `vars`; a later value for the same key wins.
fn collect_assignments(env_file: Option<&str>, vars: &[String]) -> Result<Vec<(String, String)>> {
    let mut assignments = match env_file {
        Some(content) => parse_env_file(content)?,
        None => Vec::new(),
    };
    for raw in vars {
        let (key, value) = parse_key_value(raw)?;
        assignments.push((key.to_string(), value.to_string()));
    }
    let mut unique: Vec<(String, String)> = Vec::with_capacity(assignments.len());
    for (key, value) in assignments {
        match unique.iter_mut().find(|(existing, _)| *existing == key) {
            Some(slot) => slot.1 = value,
            None => unique.push((key, value)),
        }
    }
    Ok(unique)
}

/// `KEY=VALUE` lines as in a `.env` file: blank lines and `#` comments are
/// skipped, `export ` is allowed, and a quoted value keeps its spaces and `#`.
fn parse_env_file(content: &str) -> Result<Vec<(String, String)>> {
    let mut assignments = Vec::new();
    for (index, raw_line) in content.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else {
            bail!("line {}: expected KEY=VALUE", index + 1);
        };
        let key = key.trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            bail!("line {}: invalid variable name '{}'", index + 1, key);
        }
        assignments.push((key.to_string(), unquote(value.trim())));
    }
    Ok(assignments)
}

fn unquote(value: &str) -> String {
    for quote in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(quote) && value.ends_with(quote) {
            let inner = &value[1..value.len() - 1];
            return if quote == '"' {
                inner.replace("\\n", "\n")
            } else {
                inner.to_string()
            };
        }
    }
    match value.find(" #") {
        Some(comment_start) => value[..comment_start].trim_end().to_string(),
        None => value.to_string(),
    }
}

/// An existing key keeps its id and secrecy; a new key is secret by default.
fn upsert_items(existing: &[EnvVar], assignments: &[(String, String)]) -> Vec<BulkEnvVarItem> {
    assignments
        .iter()
        .map(|(key, value)| {
            let current = existing.iter().find(|variable| &variable.key == key);
            BulkEnvVarItem {
                id: current.map(|variable| variable.id),
                key: key.clone(),
                value: Some(value.clone()),
                is_secret: current.map(|variable| variable.is_secret).unwrap_or(true),
                deleted: false,
            }
        })
        .collect()
}

/// Every key is checked first, then all are deleted in one request: a typo or
/// a failure deletes nothing.
pub async fn delete(
    client: &ApiClient,
    service: Option<&str>,
    keys: &[String],
) -> Result<EnvVarsDeleted> {
    let id = client.resolve_service_id(service).await?;
    let existing = client.env_vars(id).await?;

    let missing: Vec<&str> = keys
        .iter()
        .filter(|key| !existing.iter().any(|variable| &variable.key == *key))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        bail!(
            "variable(s) not found: {}; nothing was deleted",
            missing.join(", ")
        );
    }

    let body = BulkEnvVars {
        variables: existing
            .iter()
            .filter(|variable| keys.contains(&variable.key))
            .map(BulkEnvVarItem::deletion)
            .collect(),
    };
    client.set_env_vars(id, &body).await?;

    Ok(EnvVarsDeleted {
        service_id: id,
        action: "delete",
        keys: keys.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::output::{render_json, render_text};
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const VARIABLE_ID: &str = "3f2a1b4c-0000-4000-8000-0000000000e1";

    fn env_route() -> String {
        format!("/api/v1/web-services/{SERVICE_ID}/env")
    }

    async fn serve_existing(server: &MockServer) {
        serve(
            server,
            &env_route(),
            serde_json::json!({"environment_variables": [
                {"id": VARIABLE_ID, "key": "PORT", "value": "8080", "is_secret": false}
            ]}),
        )
        .await;
    }

    fn variable(key: &str, is_secret: bool) -> EnvVar {
        EnvVar {
            id: uuid(VARIABLE_ID),
            key: key.to_string(),
            value: None,
            is_secret,
        }
    }

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    #[test]
    fn an_existing_key_keeps_its_id_and_secrecy() {
        let items = upsert_items(&[variable("PORT", false)], &[pair("PORT", "9090")]);
        assert_eq!(items[0].id, Some(uuid(VARIABLE_ID)));
        assert!(!items[0].is_secret);
    }

    #[test]
    fn a_new_key_is_secret() {
        let assignments = collect_assignments(None, &["TOKEN=abc=def".to_string()]).unwrap();
        let items = upsert_items(&[], &assignments);
        assert_eq!(items[0].id, None);
        assert_eq!(items[0].value.as_deref(), Some("abc=def"));
        assert!(items[0].is_secret);
    }

    #[test]
    fn a_value_without_equals_is_rejected() {
        assert!(collect_assignments(None, &["TOKEN".to_string()]).is_err());
    }

    #[test]
    fn an_env_file_reads_like_dotenv() {
        let content = "# database\n\nexport DATABASE_URL=postgres://db/app\nGREETING=\"hello # world\"\nRAW='a\\nb'\nLINES=\"one\\ntwo\"\nPORT=8080 # default\n";
        assert_eq!(
            parse_env_file(content).unwrap(),
            [
                pair("DATABASE_URL", "postgres://db/app"),
                pair("GREETING", "hello # world"),
                pair("RAW", "a\\nb"),
                pair("LINES", "one\ntwo"),
                pair("PORT", "8080"),
            ]
        );
    }

    #[test]
    fn a_bad_env_file_line_is_named() {
        let error = parse_env_file("PORT=8080\nnot a variable\n").unwrap_err();
        assert_eq!(error.to_string(), "line 2: expected KEY=VALUE");
    }

    #[test]
    fn arguments_win_over_the_file_and_keys_are_set_once() {
        let assignments = collect_assignments(
            Some("PORT=8080\nDEBUG=0\nPORT=8081\n"),
            &["DEBUG=1".to_string()],
        )
        .unwrap();
        assert_eq!(assignments, [pair("PORT", "8081"), pair("DEBUG", "1")]);
    }

    #[tokio::test]
    async fn set_reports_the_variables_after_the_change() {
        let server = MockServer::start().await;
        serve_existing(&server).await;
        expect_request(
            &server,
            "PUT",
            &format!("{}/bulk", env_route()),
            200,
            serde_json::json!({
                "environment_variables": [
                    {"id": VARIABLE_ID, "key": "PORT", "value": null, "is_secret": false}
                ],
                "total": 1, "created": 0, "updated": 1, "deleted": 0
            }),
        )
        .await;

        let report = set(
            &client_for(&server),
            Some(SERVICE_ID),
            &["PORT=9090".to_string()],
            None,
        )
        .await
        .unwrap();

        assert_eq!(render_json(&report)["variables"][0]["key"], "PORT");
        assert_eq!(render_text(&report), "1 variable(s) set.\n");
    }

    #[tokio::test]
    async fn in_a_linked_folder_the_first_variable_is_not_a_service_name() {
        let server = MockServer::start().await;
        serve_existing(&server).await;
        Mock::given(method("PUT"))
            .and(path(format!("{}/bulk", env_route())))
            .and(body_json(serde_json::json!({"variables": [
                {"id": VARIABLE_ID, "key": "PORT", "value": "9090", "is_secret": false},
                {"key": "DEBUG", "value": "1", "is_secret": true}
            ]})))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "environment_variables": [], "total": 0, "created": 1, "updated": 1, "deleted": 0
            })))
            .expect(1)
            .mount(&server)
            .await;
        let client = client_for(&server).with_linked_service(Some(uuid(SERVICE_ID)));

        let report = set(&client, Some("PORT=9090"), &["DEBUG=1".to_string()], None)
            .await
            .unwrap();

        assert_eq!(report.set_count, 2);
    }

    #[tokio::test]
    async fn delete_with_an_unknown_key_deletes_nothing() {
        let server = MockServer::start().await;
        serve_existing(&server).await;
        Mock::given(method("PUT"))
            .and(path(format!("{}/bulk", env_route())))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;

        let error = delete(
            &client_for(&server),
            Some(SERVICE_ID),
            &["PORT".to_string(), "MISSING".to_string()],
        )
        .await
        .unwrap_err();

        assert!(error.to_string().contains("MISSING"));
    }

    #[tokio::test]
    async fn delete_reports_the_deleted_keys() {
        let server = MockServer::start().await;
        serve_existing(&server).await;
        Mock::given(method("PUT"))
            .and(path(format!("{}/bulk", env_route())))
            .and(body_json(serde_json::json!({
                "variables": [
                    {"id": VARIABLE_ID, "key": "PORT", "is_secret": false, "deleted": true}
                ]
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "environment_variables": [], "total": 0, "created": 0, "updated": 0, "deleted": 1
            })))
            .expect(1)
            .mount(&server)
            .await;

        let report = delete(
            &client_for(&server),
            Some(SERVICE_ID),
            &["PORT".to_string()],
        )
        .await
        .unwrap();

        assert_eq!(
            render_json(&report),
            serde_json::json!({"service_id": SERVICE_ID, "action": "delete", "keys": ["PORT"]})
        );
        assert_eq!(render_text(&report), "Deleted: PORT\n");
    }
}
