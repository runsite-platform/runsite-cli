use crate::api::{
    ApiClient, Bucket, BucketCreate, BucketUpdate, Connection, StorageKey, StorageKeyCreate,
    StorageKeyCreated, StorageKeyPermissions,
};
use crate::output::format::{format_time, or_placeholder};
use crate::output::{write_table, Report};
use anyhow::{bail, Result};
use dialoguer::Confirm;
use indicatif::HumanBytes;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{self, IsTerminal, Write};
use tabled::Tabled;
use uuid::Uuid;

/// Checked before the name becomes part of a URL, by the API's own rule.
pub fn parse_bucket_name(raw: &str) -> Result<String, String> {
    let has_valid_length = (3..=63).contains(&raw.len());
    let has_valid_characters = raw
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    if !has_valid_length || !has_valid_characters || raw.starts_with('-') || raw.ends_with('-') {
        return Err(
            "use 3-63 lowercase letters, digits and hyphens, without a hyphen at either end"
                .to_string(),
        );
    }
    Ok(raw.to_string())
}

fn access_label(is_public: bool) -> &'static str {
    if is_public {
        "public"
    } else {
        "private"
    }
}

fn permissions_label(permissions: StorageKeyPermissions) -> String {
    [
        (permissions.read, "read"),
        (permissions.write, "write"),
        (permissions.delete, "delete"),
    ]
    .into_iter()
    .filter_map(|(is_allowed, label)| is_allowed.then_some(label))
    .collect::<Vec<_>>()
    .join(", ")
}

#[derive(Tabled)]
struct BucketRow {
    #[tabled(rename = "NAME")]
    name: String,
    #[tabled(rename = "ACCESS")]
    access: &'static str,
    #[tabled(rename = "SIZE")]
    size: String,
    #[tabled(rename = "OBJECTS")]
    objects: u64,
    #[tabled(rename = "CREATED")]
    created: String,
}

impl From<&Bucket> for BucketRow {
    fn from(bucket: &Bucket) -> Self {
        Self {
            name: bucket.name.clone(),
            access: access_label(bucket.is_public),
            size: HumanBytes(bucket.storage_bytes_used).to_string(),
            objects: bucket.object_count,
            created: format_time(&bucket.created_at),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Buckets(pub Vec<Bucket>);

impl Report for Buckets {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        write_table(out, self.0.iter().map(BucketRow::from).collect())
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct BucketDetails(pub Bucket);

impl Report for BucketDetails {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let bucket = &self.0;
        writeln!(out, "Name:    {}", bucket.name)?;
        writeln!(out, "ID:      {}", bucket.id)?;
        writeln!(out, "Access:  {}", access_label(bucket.is_public))?;
        writeln!(out, "Size:    {}", HumanBytes(bucket.storage_bytes_used))?;
        writeln!(out, "Objects: {}", bucket.object_count)?;
        writeln!(out, "Created: {}", format_time(&bucket.created_at))
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct BucketCreated(pub Bucket);

impl Report for BucketCreated {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Created {} bucket {}.",
            access_label(self.0.is_public),
            self.0.name
        )?;
        writeln!(
            out,
            "Get S3 credentials with: runsite bucket keys create {}",
            self.0.name
        )
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct BucketUpdated(pub Bucket);

impl Report for BucketUpdated {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Bucket {} is now {}.",
            self.0.name,
            access_label(self.0.is_public)
        )
    }
}

#[derive(Debug, Serialize)]
pub struct BucketDeleted {
    pub bucket_id: Uuid,
    pub action: &'static str,
    pub name: String,
}

impl Report for BucketDeleted {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(out, "Deleted bucket {}.", self.name)
    }
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct BucketConnected {
    pub connection: Connection,
    #[serde(skip)]
    pub bucket_name: String,
}

impl Report for BucketConnected {
    /// The API names only the first variable it saved.
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Connected bucket {}. Its S3 settings are saved as env vars, starting with {}.",
            self.bucket_name, self.connection.env_var_key
        )?;
        writeln!(
            out,
            "The key can read and write objects, not delete them. Deploy or restart the service to pick it up."
        )
    }
}

#[derive(Tabled)]
struct KeyRow {
    #[tabled(rename = "NAME")]
    name: String,
    #[tabled(rename = "ACCESS KEY")]
    access_key: String,
    #[tabled(rename = "BUCKET")]
    bucket: String,
    #[tabled(rename = "ALLOWS")]
    permissions: String,
    #[tabled(rename = "LAST USED")]
    last_used: String,
    #[tabled(rename = "ID")]
    id: String,
}

#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct AccessKeys {
    pub keys: Vec<StorageKey>,
    #[serde(skip)]
    pub bucket_names: HashMap<Uuid, String>,
}

impl AccessKeys {
    fn bucket_label(&self, key: &StorageKey) -> String {
        match key.bucket_id {
            None => "all buckets".to_string(),
            Some(bucket_id) => self
                .bucket_names
                .get(&bucket_id)
                .cloned()
                .unwrap_or_else(|| bucket_id.to_string()),
        }
    }
}

impl Report for AccessKeys {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let rows = self
            .keys
            .iter()
            .map(|key| KeyRow {
                name: or_placeholder(key.name.as_deref()),
                access_key: key.access_key.clone(),
                bucket: self.bucket_label(key),
                permissions: permissions_label(key.permissions),
                last_used: format_time(&key.last_used_at),
                id: key.id.to_string(),
            })
            .collect();
        write_table(out, rows)
    }
}

#[derive(Serialize)]
pub struct AccessKeyCreated {
    #[serde(flatten)]
    pub key: StorageKeyCreated,
    pub bucket: String,
}

impl Report for AccessKeyCreated {
    /// A valid `.env` file, so it can go straight to `runsite env set --from-file`.
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "# Key {} allows: {}. The secret is not shown again.",
            self.key.id,
            permissions_label(self.key.permissions)
        )?;
        writeln!(out, "S3_ACCESS_KEY_ID={}", self.key.access_key)?;
        writeln!(out, "S3_SECRET_ACCESS_KEY={}", self.key.secret_key)?;
        writeln!(out, "S3_ENDPOINT_URL={}", self.key.endpoint_url)?;
        writeln!(out, "S3_BUCKET={}", self.bucket)?;
        writeln!(out, "S3_REGION={}", self.key.region)
    }
}

#[derive(Debug, Serialize)]
pub struct AccessKeyDeleted {
    pub key_id: Uuid,
    pub action: &'static str,
}

impl Report for AccessKeyDeleted {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        writeln!(
            out,
            "Revoked key {}. It stops working within about 5 minutes.",
            self.key_id
        )
    }
}

fn confirm(prompt: String, skip_confirmation: bool) -> Result<()> {
    if skip_confirmation {
        return Ok(());
    }
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        bail!("this needs a confirmation; pass --yes to run it without a terminal");
    }
    if !Confirm::new()
        .with_prompt(prompt)
        .default(false)
        .interact()?
    {
        bail!("aborted");
    }
    Ok(())
}

pub async fn list(client: &ApiClient) -> Result<Buckets> {
    Ok(Buckets(client.buckets().await?))
}

pub async fn status(client: &ApiClient, name: &str) -> Result<BucketDetails> {
    Ok(BucketDetails(client.bucket(name).await?))
}

pub async fn create(client: &ApiClient, name: &str, is_public: bool) -> Result<BucketCreated> {
    let body = BucketCreate {
        name: name.to_string(),
        is_public,
    };
    Ok(BucketCreated(client.create_bucket(&body).await?))
}

pub async fn update(client: &ApiClient, name: &str, is_public: bool) -> Result<BucketUpdated> {
    Ok(BucketUpdated(
        client
            .update_bucket(name, &BucketUpdate { is_public })
            .await?,
    ))
}

pub async fn connect(
    client: &ApiClient,
    name: &str,
    service: Option<&str>,
) -> Result<BucketConnected> {
    let bucket = client.bucket(name).await?;
    let service_id = client.resolve_service_id(service).await?;
    Ok(BucketConnected {
        connection: client
            .connect_service(service_id, "storage_bucket", bucket.id)
            .await?,
        bucket_name: bucket.name,
    })
}

pub async fn delete(
    client: &ApiClient,
    name: &str,
    skip_confirmation: bool,
) -> Result<BucketDeleted> {
    let bucket = client.bucket(name).await?;
    confirm(
        format!(
            "Delete bucket {} and everything in it ({} objects, {})? This cannot be undone",
            bucket.name,
            bucket.object_count,
            HumanBytes(bucket.storage_bytes_used)
        ),
        skip_confirmation,
    )?;
    client.delete_bucket(&bucket.name).await?;
    Ok(BucketDeleted {
        bucket_id: bucket.id,
        action: "delete",
        name: bucket.name,
    })
}

/// Keys for the whole workspace work on every bucket, so `bucket` keeps them.
pub async fn list_keys(client: &ApiClient, bucket: Option<&str>) -> Result<AccessKeys> {
    let buckets = match bucket {
        Some(name) => vec![client.bucket(name).await?],
        None => client.buckets().await?,
    };
    let bucket_names: HashMap<Uuid, String> = buckets
        .into_iter()
        .map(|bucket| (bucket.id, bucket.name))
        .collect();
    let mut keys = client.storage_keys().await?;
    if bucket.is_some() {
        keys.retain(|key| {
            key.bucket_id
                .is_none_or(|bucket_id| bucket_names.contains_key(&bucket_id))
        });
    }
    Ok(AccessKeys { keys, bucket_names })
}

pub async fn create_key(
    client: &ApiClient,
    bucket: &str,
    key_name: Option<String>,
    permissions: StorageKeyPermissions,
) -> Result<AccessKeyCreated> {
    let bucket = client.bucket(bucket).await?;
    let body = StorageKeyCreate {
        name: key_name,
        bucket_id: bucket.id,
        permissions,
    };
    Ok(AccessKeyCreated {
        key: client.create_storage_key(&body).await?,
        bucket: bucket.name,
    })
}

pub async fn delete_key(
    client: &ApiClient,
    key_id: Uuid,
    skip_confirmation: bool,
) -> Result<AccessKeyDeleted> {
    confirm(
        format!("Revoke key {key_id}? Apps that use it will lose access to storage"),
        skip_confirmation,
    )?;
    client.delete_storage_key(key_id).await?;
    Ok(AccessKeyDeleted {
        key_id,
        action: "delete",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::cli::Cli;
    use crate::output::{render_json, render_text};
    use clap::Parser;
    use serde_json::json;
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const BUCKET_ID: &str = "3f2a1b4c-0000-4000-8000-00000000000a";
    const OTHER_BUCKET_ID: &str = "3f2a1b4c-0000-4000-8000-00000000000b";
    const KEY_ID: &str = "3f2a1b4c-0000-4000-8000-00000000000c";
    const BUCKET_ROUTE: &str = "/api/v1/storage/buckets/avatars";

    fn bucket_json(is_public: bool) -> serde_json::Value {
        json!({
            "id": BUCKET_ID, "name": "avatars", "is_public": is_public,
            "created_at": "2026-12-22T10:00:00+00:00", "storage_bytes_used": 2048, "object_count": 3
        })
    }

    fn key_json(access_key: &str, bucket_id: Option<&str>) -> serde_json::Value {
        json!({
            "id": KEY_ID, "access_key": access_key, "name": null, "is_active": true,
            "permissions": {"read": true, "write": true, "delete": false, "admin": false},
            "last_used_at": null, "created_at": "2026-12-22T10:00:00+00:00", "bucket_id": bucket_id
        })
    }

    async fn expect_body(
        server: &MockServer,
        http_method: &str,
        route: &str,
        body: serde_json::Value,
        answer: serde_json::Value,
    ) {
        Mock::given(method(http_method))
            .and(path(route))
            .and(body_json(body))
            .respond_with(ResponseTemplate::new(200).set_body_json(answer))
            .expect(1)
            .mount(server)
            .await;
    }

    #[test]
    fn names_that_would_change_the_url_are_refused() {
        assert_eq!(parse_bucket_name("my-uploads-2").unwrap(), "my-uploads-2");
        for name in [
            "", "ab", "-abc", "abc-", "Avatars", "a/../b", "abc?x", "abc#x", "фото",
        ] {
            assert!(parse_bucket_name(name).is_err(), "{name}");
        }
        assert!(parse_bucket_name(&"a".repeat(64)).is_err());
    }

    #[test]
    fn update_takes_exactly_one_access_flag() {
        let parses = |flags: &[&str]| {
            let arguments = ["runsite", "bucket", "update", "avatars"];
            Cli::try_parse_from(arguments.iter().chain(flags)).is_ok()
        };
        assert!(parses(&["--public"]));
        assert!(parses(&["--private"]));
        assert!(!parses(&[]));
        assert!(!parses(&["--public", "--private"]));
    }

    #[tokio::test]
    async fn list_shows_access_and_size() {
        let server = MockServer::start().await;
        serve(
            &server,
            "/api/v1/storage/buckets",
            json!({"buckets": [bucket_json(false)], "total": 1}),
        )
        .await;

        let report = list(&client_for(&server)).await.unwrap();

        let text = render_text(&report);
        assert!(text.contains("avatars"));
        assert!(text.contains("private"));
        assert!(text.contains("2.00 KiB"));
        assert_eq!(render_json(&report)[0]["object_count"], 3);
    }

    #[tokio::test]
    async fn create_and_update_send_the_access() {
        let server = MockServer::start().await;
        expect_body(
            &server,
            "POST",
            "/api/v1/storage/buckets",
            json!({"name": "avatars", "is_public": false}),
            bucket_json(false),
        )
        .await;
        expect_body(
            &server,
            "PATCH",
            BUCKET_ROUTE,
            json!({"is_public": true}),
            bucket_json(true),
        )
        .await;
        let client = client_for(&server);

        let created = create(&client, "avatars", false).await.unwrap();
        let updated = update(&client, "avatars", true).await.unwrap();

        assert!(render_text(&created).starts_with("Created private bucket avatars."));
        assert_eq!(render_text(&updated), "Bucket avatars is now public.\n");
    }

    #[tokio::test]
    async fn connect_sends_the_bucket_id_and_names_the_saved_key() {
        let server = MockServer::start().await;
        serve(&server, BUCKET_ROUTE, bucket_json(false)).await;
        expect_body(
            &server,
            "POST",
            &format!("/api/v1/web-services/{SERVICE_ID}/connections"),
            json!({"target_type": "storage_bucket", "target_id": BUCKET_ID}),
            json!({
                "id": KEY_ID, "target_type": "storage_bucket", "env_var_key": "S3_ACCESS_KEY_ID_2"
            }),
        )
        .await;

        let report = connect(&client_for(&server), "avatars", Some(SERVICE_ID))
            .await
            .unwrap();

        assert!(render_text(&report).contains("starting with S3_ACCESS_KEY_ID_2."));
        assert_eq!(render_json(&report)["target_type"], "storage_bucket");
    }

    #[tokio::test]
    async fn delete_reports_what_was_deleted() {
        let server = MockServer::start().await;
        serve(&server, BUCKET_ROUTE, bucket_json(false)).await;
        expect_request(&server, "DELETE", BUCKET_ROUTE, 204, json!({})).await;

        let report = delete(&client_for(&server), "avatars", true).await.unwrap();

        assert_eq!(
            render_json(&report),
            json!({"bucket_id": BUCKET_ID, "action": "delete", "name": "avatars"})
        );
    }

    #[tokio::test]
    async fn keys_of_a_bucket_include_workspace_wide_ones() {
        let server = MockServer::start().await;
        serve(&server, BUCKET_ROUTE, bucket_json(false)).await;
        serve(
            &server,
            "/api/v1/storage/keys",
            json!({"keys": [
                key_json("AK_OWN", Some(BUCKET_ID)),
                key_json("AK_OTHER", Some(OTHER_BUCKET_ID)),
                key_json("AK_WIDE", None)
            ], "total": 3, "page": 1, "size": 100}),
        )
        .await;

        let text = render_text(
            &list_keys(&client_for(&server), Some("avatars"))
                .await
                .unwrap(),
        );

        assert!(text.contains("AK_OWN") && text.contains("avatars"));
        assert!(text.contains("AK_WIDE") && text.contains("all buckets"));
        assert!(!text.contains("AK_OTHER"));
    }

    #[tokio::test]
    async fn a_new_key_is_printed_as_an_env_file() {
        let server = MockServer::start().await;
        serve(&server, BUCKET_ROUTE, bucket_json(false)).await;
        let permissions = json!({"read": true, "write": true, "delete": false});
        expect_body(
            &server,
            "POST",
            "/api/v1/storage/keys",
            json!({"bucket_id": BUCKET_ID, "permissions": permissions}),
            json!({
                "id": KEY_ID, "access_key": "AK", "secret_key": "SECRET", "name": null,
                "permissions": permissions, "bucket_id": BUCKET_ID,
                "endpoint_url": "https://s3.example.com", "region": "eu-central"
            }),
        )
        .await;

        let report = create_key(
            &client_for(&server),
            "avatars",
            None,
            StorageKeyPermissions {
                read: true,
                write: true,
                delete: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(
            render_text(&report),
            format!(
                "# Key {KEY_ID} allows: read, write. The secret is not shown again.\n\
                 S3_ACCESS_KEY_ID=AK\nS3_SECRET_ACCESS_KEY=SECRET\n\
                 S3_ENDPOINT_URL=https://s3.example.com\nS3_BUCKET=avatars\nS3_REGION=eu-central\n"
            )
        );
        assert_eq!(render_json(&report)["bucket"], "avatars");
    }

    #[tokio::test]
    async fn revoking_a_key_reports_its_id() {
        let server = MockServer::start().await;
        expect_request(
            &server,
            "DELETE",
            &format!("/api/v1/storage/keys/{KEY_ID}"),
            204,
            json!({}),
        )
        .await;

        let report = delete_key(&client_for(&server), uuid(KEY_ID), true)
            .await
            .unwrap();

        assert_eq!(
            render_json(&report),
            json!({"key_id": KEY_ID, "action": "delete"})
        );
    }
}
