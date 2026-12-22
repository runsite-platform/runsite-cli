use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::status::{DatabaseStatus, DeploymentStatus, ServiceStatus};

// Account

/// `GET /users/me`.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    #[serde(alias = "name", default)]
    pub full_name: Option<String>,
}

/// `GET /users/me/api-key`: the key this client authenticates with.
#[derive(Debug, Deserialize, Clone, PartialEq)]
pub struct ApiKeyIdentity {
    pub id: Uuid,
    pub name: String,
    pub scope: String,
}

// Projects

#[derive(Debug, Deserialize, Serialize, Clone, Default, PartialEq)]
pub struct ServiceSummary {
    #[serde(default)]
    pub web_services: i64,
    #[serde(default)]
    pub postgresql: i64,
    #[serde(default)]
    pub redis: i64,
}

/// An item of `GET /projects`, and what `POST /projects` answers.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct Project {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub service_summary: ServiceSummary,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ProjectList {
    pub projects: Vec<Project>,
}

#[derive(Debug, Serialize)]
pub struct ProjectCreate {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

// Plans

#[derive(Debug, Deserialize, Serialize)]
pub struct ServicePlan {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub monthly_price_cents: i64,
    pub cpu_limit: Option<f64>,
    pub memory_limit_mb: Option<i64>,
    pub storage_limit_gb: Option<i64>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ServicePlanList {
    pub plans: Vec<ServicePlan>,
}

// Managed databases (Postgres and Valkey). The public API never returns credentials.

#[derive(Debug, Deserialize, Serialize)]
pub struct ManagedDatabase {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
    pub status: DatabaseStatus,
    pub plan_name: Option<String>,
    pub storage_limit_gb: Option<i64>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
}

/// The database a command acts on: enough to name it and to pick its routes.
#[derive(Debug, Clone, PartialEq)]
pub struct DatabaseTarget {
    pub id: Uuid,
    /// `postgresql` or `valkey`.
    pub kind: String,
    pub name: String,
}

impl DatabaseTarget {
    pub fn connection_kind(&self) -> ConnectionKind {
        if self.kind == "valkey" {
            ConnectionKind::Redis
        } else {
            ConnectionKind::Database
        }
    }
}

impl From<ManagedDatabase> for DatabaseTarget {
    fn from(database: ManagedDatabase) -> Self {
        Self {
            id: database.id,
            kind: database.kind,
            name: database.name,
        }
    }
}

impl From<DatabaseDetail> for DatabaseTarget {
    fn from(database: DatabaseDetail) -> Self {
        Self {
            id: database.id,
            kind: database.kind,
            name: database.name,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ManagedDatabaseList {
    pub databases: Vec<ManagedDatabase>,
    #[serde(default)]
    pub total: i64,
}

/// What `POST /databases/{id}/start|stop` answers.
#[derive(Debug, Deserialize, Serialize)]
pub struct DatabaseRuntimeStatus {
    pub id: Uuid,
    pub kind: String,
    pub status: DatabaseStatus,
}

#[derive(Debug, Serialize)]
pub struct DatabaseCreate {
    pub name: String,
    pub plan_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
}

/// What a service can be connected to, spelled as the API spells it.
#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    Database,
    Redis,
    StorageBucket,
    EmailService,
}

#[derive(Debug, Serialize)]
pub struct ConnectionCreate {
    pub target_type: ConnectionKind,
    pub target_id: Uuid,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Connection {
    pub id: Uuid,
    pub target_type: String,
    pub env_var_key: String,
}

// Web Services

/// A web service, static site or worker, as every service endpoint returns it.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct Service {
    pub id: Uuid,
    pub name: String,
    pub status: ServiceStatus,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub subdomain: Option<String>,
    #[serde(default)]
    pub project_id: Option<Uuid>,
    #[serde(default)]
    pub project_type: Option<String>,
    #[serde(default)]
    pub source_type: Option<String>,
    #[serde(default)]
    pub image_ref: Option<String>,
    #[serde(default)]
    pub github_branch: Option<String>,
    #[serde(default)]
    pub github_repo_full_name: Option<String>,
    #[serde(default)]
    pub min_instances: Option<i32>,
    #[serde(default)]
    pub max_instances: Option<i32>,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ServiceList {
    pub web_services: Vec<Service>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ContainerLogs {
    pub logs: String,
}

#[derive(Debug, Serialize)]
pub struct EnvVarCreate {
    pub key: String,
    pub value: String,
    pub is_secret: bool,
}

// Only fields the user chose are sent, so the API applies its own defaults
// (port 8080, one instance, branch `main`, ...) to everything else.
#[derive(Debug, Serialize, Default)]
pub struct WebServiceCreate {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git_repository_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github_branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dockerfile_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_directory: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_instances: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_instances: Option<u8>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_deploy: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env_vars: Vec<EnvVarCreate>,
}

// Deployments

/// One deployment. `build_logs` is only filled when a single deployment is read:
/// lists leave it null.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct Deployment {
    pub id: Uuid,
    pub status: DeploymentStatus,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub commit_sha: Option<String>,
    #[serde(default)]
    pub commit_message: Option<String>,
    #[serde(default)]
    pub image_ref: Option<String>,
    #[serde(default)]
    pub is_live: bool,
    #[serde(default)]
    pub trigger_type: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub rollback_from_deployment_id: Option<Uuid>,
    #[serde(default)]
    pub build_logs: Option<String>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
}

/// `GET …/deployments`, newest first.
#[derive(Debug, Deserialize, Serialize)]
pub struct DeploymentList {
    pub deployments: Vec<Deployment>,
    #[serde(default)]
    pub total: i64,
}

// Environment Variables

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct EnvVar {
    pub id: Uuid,
    pub key: String,
    pub value: Option<String>,
    #[serde(default)]
    pub is_secret: bool,
}

// The public API wraps env vars in `environment_variables`, not `env_vars`.
#[derive(Debug, Deserialize, Serialize)]
pub struct EnvVarList {
    pub environment_variables: Vec<EnvVar>,
}

// `id` must carry the existing variable's UUID: the API rejects an id-less item
// whose key already exists with 409 Conflict.
#[derive(Debug, Serialize, Default)]
pub struct BulkEnvVarItem {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Uuid>,
    pub key: String,
    /// Required unless the item deletes its variable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub is_secret: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

impl BulkEnvVarItem {
    pub fn deletion(variable: &EnvVar) -> Self {
        Self {
            id: Some(variable.id),
            key: variable.key.clone(),
            deleted: true,
            ..Self::default()
        }
    }
}

/// `PUT /env/bulk`: the service's variables after the change, values masked.
#[derive(Debug, Deserialize, Serialize)]
pub struct EnvVarBulkResult {
    pub environment_variables: Vec<EnvVar>,
    #[serde(default)]
    pub created: i64,
    #[serde(default)]
    pub updated: i64,
}

/// What `POST …/start|stop|restart` answers: the service's runtime status.
#[derive(Debug, Deserialize, Serialize)]
pub struct ServiceRuntimeStatus {
    pub status: ServiceStatus,
    #[serde(default)]
    pub message: Option<String>,
}

// PUT /env/bulk expects the list under `variables`.
#[derive(Debug, Serialize)]
pub struct BulkEnvVars {
    pub variables: Vec<BulkEnvVarItem>,
}

#[derive(Debug, Deserialize, Clone, PartialEq)]
/// A database in a project's detail, Postgres or Redis/Valkey alike.
pub struct DatabaseInProject {
    pub id: Uuid,
    pub name: String,
    pub status: DatabaseStatus,
    /// The API names this field after the engine.
    #[serde(alias = "postgres_version", alias = "redis_version")]
    pub version: Option<String>,
}

#[derive(Debug, Deserialize, Clone, PartialEq)]
pub struct ProjectDetail {
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub web_services_list: Vec<Service>,
    #[serde(default)]
    pub databases_list: Vec<DatabaseInProject>,
    #[serde(default)]
    pub redis_list: Vec<DatabaseInProject>,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct ResourceMetrics {
    pub cpu_usage_percent: f64,
    pub memory_usage_bytes: i64,
    pub memory_limit_bytes: i64,
    pub memory_usage_percent: f64,
    pub instance_count: i64,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct MetricsPoint {
    pub timestamp: DateTime<Utc>,
    pub cpu_usage_percent: f64,
    pub memory_usage_percent: f64,
}

#[derive(Debug, Deserialize)]
pub struct MetricsHistory {
    pub data_points: Vec<MetricsPoint>,
}

/// `GET /databases/{id}`: CPU and memory are only reported for Postgres.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct DatabaseDetail {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
    pub status: DatabaseStatus,
    pub plan_name: Option<String>,
    pub internal_hostname: Option<String>,
    pub external_hostname: Option<String>,
    pub cpu_usage_percent: Option<f64>,
    pub memory_usage_percent: Option<f64>,
}

// Billing

/// `GET /billing/balance`. Amounts are euro cents.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct Balance {
    pub currency: String,
    pub balance_cents: i64,
    pub trial_credit_cents: i64,
    pub trial_expires_at: Option<DateTime<Utc>>,
    pub available_cents: i64,
    /// How far below zero running services are kept alive.
    pub credit_line_cents: i64,
    pub daily_burn_cents: i64,
    /// `None` while nothing paid is running.
    pub estimated_days_left: Option<f64>,
    pub services_stopped: bool,
    pub can_start_paid_services: bool,
}

/// `GET /billing/spending-limit`, and what the `PUT` answers.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct SpendingLimit {
    pub spending_limit_cents: i64,
    pub spending_limit_enabled: bool,
    pub current_month_spend_cents: i64,
    pub percentage_used: f64,
    pub daily_burn_rate_cents: i64,
    pub monthly_forecast_cents: i64,
    pub services_stopped_by_limit: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct ResourceUsage {
    pub resource_type: String,
    pub resource_id: Uuid,
    pub resource_name: String,
    pub plan_name: String,
    pub hours_used: f64,
    pub cost_cents: i64,
    pub is_active: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct UsageGroup {
    pub category: String,
    pub services: Vec<ResourceUsage>,
    pub total_cost_cents: i64,
}

/// `GET /billing/usage`: the current month.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct Usage {
    pub period_start: DateTime<Utc>,
    pub period_end: DateTime<Utc>,
    pub service_groups: Vec<UsageGroup>,
    pub total_cost_cents: i64,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct Invoice {
    pub month_key: String,
    pub is_current: bool,
    pub total_charges_cents: i64,
    pub total_topups_cents: i64,
    pub total_refunds_cents: i64,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct InvoiceList {
    pub invoices: Vec<Invoice>,
}

#[derive(Debug, Serialize)]
pub struct SpendingLimitUpdate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spending_limit_cents: Option<i64>,
    pub spending_limit_enabled: bool,
}

// Object storage

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct Bucket {
    pub id: Uuid,
    pub name: String,
    pub is_public: bool,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub storage_bytes_used: u64,
    #[serde(default)]
    pub object_count: u64,
}

#[derive(Debug, Deserialize)]
pub struct BucketList {
    pub buckets: Vec<Bucket>,
}

#[derive(Debug, Serialize)]
pub struct BucketCreate {
    pub name: String,
    pub is_public: bool,
}

#[derive(Debug, Serialize)]
pub struct BucketUpdate {
    pub is_public: bool,
}

/// What an S3 access key may do with objects.
#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq)]
pub struct StorageKeyPermissions {
    pub read: bool,
    pub write: bool,
    pub delete: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct StorageKey {
    pub id: Uuid,
    pub access_key: String,
    #[serde(default)]
    pub name: Option<String>,
    pub permissions: StorageKeyPermissions,
    #[serde(default)]
    pub last_used_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
    /// `None` for a key that works on every bucket of the workspace.
    #[serde(default)]
    pub bucket_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
pub struct StorageKeyList {
    pub keys: Vec<StorageKey>,
    pub total: i64,
}

#[derive(Debug, Serialize)]
pub struct StorageKeyCreate {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub bucket_id: Uuid,
    pub permissions: StorageKeyPermissions,
}

/// The only answer that carries the secret key.
#[derive(Deserialize, Serialize)]
pub struct StorageKeyCreated {
    pub id: Uuid,
    pub access_key: String,
    pub secret_key: String,
    #[serde(default)]
    pub name: Option<String>,
    pub permissions: StorageKeyPermissions,
    pub endpoint_url: String,
    pub region: String,
}

// Email

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct EmailService {
    pub id: Uuid,
    pub name: String,
    pub is_active: bool,
    /// Emails reach only verified recipients until a sending domain is verified.
    pub sandbox_mode: bool,
    #[serde(default)]
    pub has_live_domain: bool,
    #[serde(default)]
    pub default_from: Option<String>,
    /// The service whose custom domains may be used for sending.
    #[serde(default)]
    pub web_service_id: Option<Uuid>,
    #[serde(default)]
    pub web_service_name: Option<String>,
    /// Created by Runsite for another resource, such as an auth pool.
    #[serde(default)]
    pub system_managed: bool,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Deserialize)]
pub struct EmailServiceList {
    pub email_services: Vec<EmailService>,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct EmailDnsRecord {
    #[serde(rename = "type")]
    pub record_type: String,
    pub name: String,
    pub value: String,
    #[serde(default)]
    pub purpose: Option<String>,
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct EmailDomain {
    pub id: Uuid,
    pub name: String,
    /// `pending` or `verified`.
    pub status: String,
    /// On hold: not a verified custom domain of the linked service.
    #[serde(default)]
    pub suspended: bool,
    #[serde(default)]
    pub dns_records: Vec<EmailDnsRecord>,
    #[serde(default)]
    pub created_at: Option<DateTime<Utc>>,
}

impl EmailDomain {
    pub fn is_verified(&self) -> bool {
        self.status == "verified"
    }
}

#[derive(Debug, Deserialize)]
pub struct EmailDomainList {
    pub domains: Vec<EmailDomain>,
}

/// The rates are percentages, 0 to 100.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct EmailStats {
    pub total_sent: i64,
    pub total_delivered: i64,
    pub total_bounced: i64,
    pub total_failed: i64,
    pub delivery_rate: f64,
    pub bounce_rate: f64,
    pub sent_today: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    // These payloads mirror the public API's response models. They exist because
    // the wrapper keys drifted once already: `environment_variables` was read as
    // `env_vars`, and the bulk body was sent as `env_vars` instead of `variables`.

    #[test]
    fn env_var_list_reads_the_environment_variables_key() {
        let json = r#"{
            "environment_variables": [
                {"id": "8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b", "web_service_id": "8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b",
                 "key": "DATABASE_URL", "value": "postgres://x", "is_secret": true,
                 "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"}
            ],
            "total": 1
        }"#;

        let parsed: EnvVarList = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.environment_variables.len(), 1);
        assert_eq!(parsed.environment_variables[0].key, "DATABASE_URL");
        assert!(parsed.environment_variables[0].is_secret);
    }

    #[test]
    fn bulk_body_wraps_items_in_variables() {
        let body = BulkEnvVars {
            variables: vec![BulkEnvVarItem {
                id: None,
                key: "PORT".to_string(),
                value: Some("8080".to_string()),
                is_secret: false,
                deleted: false,
            }],
        };

        let json: serde_json::Value = serde_json::to_value(&body).unwrap();
        assert!(json.get("variables").is_some());
        // An absent id means "create"; sending `null` would be rejected as a lookup.
        assert!(json["variables"][0].get("id").is_none());
    }

    #[test]
    fn bulk_body_keeps_the_id_of_an_existing_variable() {
        let id = Uuid::parse_str("8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b").unwrap();
        let body = BulkEnvVars {
            variables: vec![BulkEnvVarItem {
                id: Some(id),
                key: "PORT".to_string(),
                value: Some("8080".to_string()),
                is_secret: false,
                deleted: false,
            }],
        };

        let json: serde_json::Value = serde_json::to_value(&body).unwrap();
        assert_eq!(json["variables"][0]["id"], id.to_string());
    }

    #[test]
    fn database_create_omits_an_absent_project() {
        let body = DatabaseCreate {
            name: "main".to_string(),
            plan_id: Uuid::parse_str("8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b").unwrap(),
            project_id: None,
        };

        let json: serde_json::Value = serde_json::to_value(&body).unwrap();
        assert!(json.get("project_id").is_none());
    }

    #[test]
    fn database_list_reads_both_engines() {
        let json = r#"{
            "databases": [
                {"id": "8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b", "kind": "valkey", "name": "cache",
                 "status": "running", "plan_name": null, "storage_limit_gb": 0,
                 "created_at": "2026-01-01T00:00:00Z"}
            ],
            "total": 1
        }"#;

        let parsed: ManagedDatabaseList = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.databases[0].kind, "valkey");
    }

    #[test]
    fn user_response_accepts_the_name_field() {
        let json =
            r#"{"id": "8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b", "email": "a@b.c", "name": "Ada"}"#;
        let parsed: User = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.full_name.as_deref(), Some("Ada"));
    }

    #[test]
    fn web_service_list_tolerates_a_service_without_a_url() {
        let json = r#"{
            "web_services": [
                {"id": "8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b", "name": "api", "status": "stopped",
                 "url": null, "updated_at": "2026-01-01T00:00:00Z", "project_id": null}
            ],
            "total": 1
        }"#;

        let parsed: ServiceList = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.web_services[0].url, None);
    }

    #[test]
    fn deployment_list_reads_the_deployments_key() {
        let json = r#"{
            "deployments": [
                {"id": "8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b", "web_service_id": "8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b",
                 "commit_sha": "a1b2c3d4e5f6", "commit_message": "fix: login", "branch": "main",
                 "status": "running", "is_live": true, "build_logs": null, "error_message": null,
                 "started_at": null, "finished_at": null, "trigger_type": "manual",
                 "created_at": "2026-01-01T00:00:00Z"}
            ],
            "total": 1
        }"#;

        let parsed: DeploymentList = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.total, 1);
        assert!(parsed.deployments[0].is_live);
        assert_eq!(parsed.deployments[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn a_minimal_create_body_sends_only_the_name() {
        let body = WebServiceCreate {
            name: "api".to_string(),
            ..Default::default()
        };

        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json, serde_json::json!({ "name": "api" }));
    }

    #[test]
    fn a_create_body_carries_the_chosen_fields() {
        let body = WebServiceCreate {
            name: "api".to_string(),
            git_repository_url: Some("https://github.com/me/api".to_string()),
            port: Some(3000),
            auto_deploy: true,
            env_vars: vec![EnvVarCreate {
                key: "PORT".to_string(),
                value: "3000".to_string(),
                is_secret: true,
            }],
            ..Default::default()
        };

        let json = serde_json::to_value(&body).unwrap();
        assert_eq!(json["port"], 3000);
        assert_eq!(json["auto_deploy"], true);
        assert_eq!(json["env_vars"][0]["key"], "PORT");
        assert!(json.get("image_ref").is_none());
    }

    #[test]
    fn web_service_detail_reads_the_full_response() {
        let json = r#"{
            "id": "8f14e45f-ceea-467a-9f0a-1c2d3e4f5a6b", "name": "api", "status": "running",
            "url": "https://api-x.runsite.app", "subdomain": "api-x", "project_type": "web_service",
            "github_branch": "main", "github_repo_full_name": "me/api",
            "min_instances": 1, "max_instances": 3, "updated_at": "2026-01-01T00:00:00Z"
        }"#;

        let parsed: Service = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.status, ServiceStatus::Running);
        assert_eq!(parsed.max_instances, Some(3));
    }

    #[test]
    fn worker_without_subdomain_or_url_deserializes() {
        let json = r#"{
            "id": "00000000-0000-0000-0000-000000000001", "name": "queue", "status": "running",
            "url": null, "subdomain": null, "project_type": "worker"
        }"#;

        let parsed: Service = serde_json::from_str(json).expect("worker should deserialize");
        assert!(parsed.subdomain.is_none());
        assert!(parsed.url.is_none());
    }
}
