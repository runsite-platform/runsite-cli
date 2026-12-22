use crate::api::{ApiClient, DiskDownload, DiskListing, DiskUpload};
use crate::error::ApiError;
use crate::output::format::format_age;
use crate::output::{write_table, Report};
use anyhow::{anyhow, bail, Context, Result};
use chrono::Utc;
use dialoguer::Confirm;
use indicatif::{HumanBytes, ProgressBar, ProgressStyle};
use serde::Serialize;
use std::io::{self, IsTerminal, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tabled::Tabled;
use tempfile::NamedTempFile;
use uuid::Uuid;

/// Limits of a transfer; tests shorten them.
pub struct TransferSettings {
    /// Files up to this size go through the API, larger ones through object storage.
    pub direct_limit_bytes: u64,
    pub resume_attempts: u32,
    pub resume_delay: Duration,
    pub poll_interval: Duration,
    /// The platform itself gives up on a transfer after three hours.
    pub give_up_after: Duration,
}

impl Default for TransferSettings {
    fn default() -> Self {
        Self {
            direct_limit_bytes: 25 * 1024 * 1024,
            resume_attempts: 3,
            resume_delay: Duration::from_secs(2),
            poll_interval: Duration::from_secs(3),
            give_up_after: Duration::from_secs(3 * 60 * 60 + 10 * 60),
        }
    }
}

#[derive(Tabled)]
struct EntryRow {
    #[tabled(rename = "NAME")]
    name: String,
    #[tabled(rename = "KIND")]
    kind: String,
    #[tabled(rename = "SIZE")]
    size: String,
    #[tabled(rename = "MODIFIED")]
    modified: String,
}

impl Report for DiskListing {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let rows = self
            .entries
            .iter()
            .map(|entry| EntryRow {
                name: entry.name.clone(),
                kind: entry.kind.clone(),
                size: match entry.kind.as_str() {
                    "file" => HumanBytes(entry.size).to_string(),
                    _ => String::new(),
                },
                modified: format_age(Utc::now(), entry.modified_at),
            })
            .collect();
        write_table(out, rows)
    }
}

#[derive(Debug, Serialize)]
pub struct FileDownloaded {
    pub path: String,
    pub file: PathBuf,
    pub size_bytes: u64,
}

impl Report for FileDownloaded {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let size = HumanBytes(self.size_bytes);
        writeln!(out, "Saved {} ({size})", self.file.display())
    }
}

#[derive(Debug, Serialize)]
pub struct FileUploaded {
    pub path: String,
    pub size_bytes: u64,
}

impl Report for FileUploaded {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        let size = HumanBytes(self.size_bytes);
        writeln!(out, "Uploaded {} ({size})", self.path)
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum DiskChanged {
    Created { path: String },
    Moved { path: String, destination: String },
    Deleted { path: String },
}

impl Report for DiskChanged {
    fn write_text(&self, out: &mut dyn Write) -> io::Result<()> {
        match self {
            Self::Created { path } => writeln!(out, "Created {path}"),
            Self::Moved { path, destination } => writeln!(out, "Moved {path} to {destination}"),
            Self::Deleted { path } => writeln!(out, "Deleted {path}"),
        }
    }
}

pub async fn list(client: &ApiClient, service: Option<&str>, path: &str) -> Result<DiskListing> {
    let service_id = client.resolve_service_id(service).await?;
    client.disk_files(service_id, path).await
}

pub async fn create_directory(
    client: &ApiClient,
    service: Option<&str>,
    path: &str,
) -> Result<DiskChanged> {
    let service_id = client.resolve_service_id(service).await?;
    client.create_disk_directory(service_id, path).await?;
    Ok(DiskChanged::Created {
        path: path.to_string(),
    })
}

pub async fn move_file(
    client: &ApiClient,
    service: Option<&str>,
    path: &str,
    destination: &str,
) -> Result<DiskChanged> {
    let service_id = client.resolve_service_id(service).await?;
    client.move_disk_file(service_id, path, destination).await?;
    Ok(DiskChanged::Moved {
        path: path.to_string(),
        destination: destination.to_string(),
    })
}

fn ensure_can_confirm(skip_confirmation: bool, has_terminal: bool) -> Result<()> {
    if skip_confirmation || has_terminal {
        return Ok(());
    }
    bail!("deleting from a disk needs confirmation; pass --yes to skip the prompt")
}

pub async fn delete(
    client: &ApiClient,
    service: Option<&str>,
    path: &str,
    recursive: bool,
    skip_confirmation: bool,
) -> Result<DiskChanged> {
    ensure_can_confirm(skip_confirmation, io::stdin().is_terminal())?;
    let service_id = client.resolve_service_id(service).await?;
    if !skip_confirmation {
        let contents = if recursive {
            " and everything in it"
        } else {
            ""
        };
        let confirmed = Confirm::new()
            .with_prompt(format!(
                "Delete {path}{contents} from the disk? This cannot be undone"
            ))
            .default(false)
            .interact()?;
        if !confirmed {
            bail!("aborted");
        }
    }
    client.delete_disk_file(service_id, path, recursive).await?;
    Ok(DiskChanged::Deleted {
        path: path.to_string(),
    })
}

/// indicatif draws on stderr and hides itself outside a terminal.
fn progress_bar(total_bytes: u64, message: &'static str) -> ProgressBar {
    let bar = ProgressBar::new(total_bytes);
    bar.set_style(
        ProgressStyle::default_bar()
            .template("{msg} [{bar:30.cyan}] {bytes}/{total_bytes} {eta}")
            .unwrap(),
    );
    bar.set_message(message);
    bar
}

/// A download that can be cut off and continued. The temporary file is removed
/// on drop unless it is saved.
struct PartialDownload {
    file: NamedTempFile,
    received_bytes: u64,
    etag: Option<String>,
    progress: ProgressBar,
}

impl PartialDownload {
    fn restart(&mut self) -> Result<()> {
        self.file.as_file_mut().set_len(0)?;
        self.file.as_file_mut().rewind()?;
        self.received_bytes = 0;
        self.progress.set_position(0);
        Ok(())
    }

    /// Open the rest of the file, or all of it when it changed since the last attempt.
    async fn open_rest(
        &mut self,
        client: &ApiClient,
        service_id: Uuid,
        path: &str,
    ) -> Result<DiskDownload> {
        let opened = client
            .open_disk_file(service_id, path, self.received_bytes)
            .await;
        if self.received_bytes == 0 {
            return opened;
        }
        match opened {
            Ok(rest) if rest.is_partial && rest.etag.is_some() && rest.etag == self.etag => {
                Ok(rest)
            }
            Err(error) if !has_shrunk(&error) => Err(error),
            _ => {
                self.restart()?;
                client.open_disk_file(service_id, path, 0).await
            }
        }
    }

    async fn receive_rest(
        &mut self,
        client: &ApiClient,
        service_id: Uuid,
        path: &str,
    ) -> Result<()> {
        let mut rest = self.open_rest(client, service_id, path).await?;
        self.etag = rest.etag.clone();
        let total_bytes = self.received_bytes + rest.remaining_bytes;
        self.progress.set_length(total_bytes);
        while let Some(chunk) = rest.next_chunk().await? {
            self.file
                .write_all(&chunk)
                .context("could not write the downloaded file")?;
            self.received_bytes += chunk.len() as u64;
            self.progress.set_position(self.received_bytes);
        }
        if self.received_bytes != total_bytes {
            bail!(
                "expected {total_bytes} bytes but received {}",
                self.received_bytes
            );
        }
        Ok(())
    }
}

/// 416: the file is now shorter than what was already received.
fn has_shrunk(error: &anyhow::Error) -> bool {
    matches!(
        error.downcast_ref(),
        Some(ApiError::Rejected { status: 416, .. })
    )
}

fn is_interruption(error: &anyhow::Error) -> bool {
    matches!(error.downcast_ref(), Some(ApiError::Offline { .. }))
}

fn file_name_of(path: &str) -> Result<&str> {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !matches!(*name, "" | "." | ".."))
        .ok_or_else(|| anyhow!("`{path}` does not name a file"))
}

pub async fn download(
    client: &ApiClient,
    service: Option<&str>,
    path: &str,
    local: Option<&Path>,
    overwrite: bool,
    settings: &TransferSettings,
) -> Result<FileDownloaded> {
    let target = match local {
        Some(folder) if folder.is_dir() => folder.join(file_name_of(path)?),
        Some(file) => file.to_path_buf(),
        None => PathBuf::from(file_name_of(path)?),
    };
    let already_exists = || {
        anyhow!(
            "{} already exists; pass --force to replace it",
            target.display()
        )
    };
    if target.is_dir() {
        bail!("{} is a folder", target.display());
    }
    if target.exists() && !overwrite {
        return Err(already_exists());
    }
    let service_id = client.resolve_service_id(service).await?;

    let folder = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut partial = PartialDownload {
        file: NamedTempFile::new_in(folder)
            .with_context(|| format!("could not write to {}", folder.display()))?,
        received_bytes: 0,
        etag: None,
        progress: progress_bar(0, "Downloading"),
    };
    let mut resumes_left = settings.resume_attempts;
    while let Err(error) = partial.receive_rest(client, service_id, path).await {
        if resumes_left == 0 || !is_interruption(&error) {
            return Err(error);
        }
        resumes_left -= 1;
        tokio::time::sleep(settings.resume_delay).await;
    }
    partial.progress.finish_and_clear();

    let size_bytes = partial.received_bytes;
    if overwrite {
        partial.file.persist(&target)?;
    } else {
        partial.file.persist_noclobber(&target).map_err(|error| {
            if error.error.kind() == io::ErrorKind::AlreadyExists {
                already_exists()
            } else {
                error.into()
            }
        })?;
    }
    Ok(FileDownloaded {
        path: path.to_string(),
        file: target,
        size_bytes,
    })
}

pub async fn upload(
    client: &ApiClient,
    service: Option<&str>,
    local: &Path,
    remote: &str,
    settings: &TransferSettings,
) -> Result<FileUploaded> {
    let metadata =
        std::fs::metadata(local).with_context(|| format!("could not read {}", local.display()))?;
    if !metadata.is_file() {
        bail!("{} is not a file", local.display());
    }
    let size = metadata.len();
    let path = if remote.ends_with('/') {
        let name = local
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow!("{} has no usable file name", local.display()))?;
        format!("{remote}{name}")
    } else {
        remote.to_string()
    };
    let service_id = client.resolve_service_id(service).await?;

    let progress = progress_bar(size, "Uploading");
    if size <= settings.direct_limit_bytes {
        client
            .put_disk_file(service_id, &path, local, size, &progress)
            .await?;
    } else {
        upload_through_storage(client, service_id, local, &path, size, &progress, settings).await?;
    }
    progress.finish_and_clear();
    Ok(FileUploaded {
        path,
        size_bytes: size,
    })
}

async fn upload_through_storage(
    client: &ApiClient,
    service_id: Uuid,
    local: &Path,
    path: &str,
    size: u64,
    progress: &ProgressBar,
    settings: &TransferSettings,
) -> Result<()> {
    let reserved = client.reserve_disk_upload(service_id, path, size).await?;
    let upload_id = reserved.upload.id;
    if let Err(error) = client
        .send_to_storage(&reserved.upload_url, local, size, progress)
        .await
    {
        // The upload expires by itself if this fails too.
        let _ = client.cancel_disk_upload(service_id, upload_id).await;
        return Err(error);
    }

    progress.set_message("Writing to disk");
    progress.set_position(0);
    let mut upload = client.start_disk_transfer(service_id, upload_id).await?;
    let deadline = Instant::now() + settings.give_up_after;
    while !is_finished(&upload)? {
        if Instant::now() >= deadline {
            bail!("the transfer to the disk is taking too long; check the file later with `runsite disk ls`");
        }
        tokio::time::sleep(settings.poll_interval).await;
        upload = match client.disk_upload(service_id, upload_id).await {
            Err(error) if ApiError::classify(&error).backs_off() => continue,
            answer => answer?,
        };
        progress.set_position(upload.transferred_bytes);
    }
    Ok(())
}

fn is_finished(upload: &DiskUpload) -> Result<bool> {
    match upload.status.as_str() {
        "completed" => Ok(true),
        "failed" => bail!(
            "the file could not be written to the disk: {}",
            upload.error_message.as_deref().unwrap_or("unknown error")
        ),
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::test_support::*;
    use crate::output::{render_json, render_text};
    use serde_json::json;
    use wiremock::matchers::{body_bytes, body_json, header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const UPLOAD_ID: &str = "3f2a1b4c-0000-4000-8000-0000000000d1";

    fn files_path(suffix: &str) -> String {
        format!("/api/v1/web-services/{SERVICE_ID}/disk/files{suffix}")
    }

    fn quick_settings() -> TransferSettings {
        TransferSettings {
            direct_limit_bytes: 8,
            resume_attempts: 3,
            resume_delay: Duration::ZERO,
            poll_interval: Duration::from_millis(1),
            give_up_after: Duration::from_secs(5),
        }
    }

    fn upload_json(status: &str) -> serde_json::Value {
        json!({"id": UPLOAD_ID, "target_path": "/big.bin", "size_bytes": 9, "transferred_bytes": 0,
               "status": status, "error_message": (status == "failed").then_some("Disk is full"),
               "created_at": "2026-12-22T10:00:00Z"})
    }

    fn local_file(content: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("big.bin");
        std::fs::write(&file, content).unwrap();
        (folder, file)
    }

    fn files_in(folder: &Path) -> usize {
        std::fs::read_dir(folder).unwrap().count()
    }

    async fn download_to(
        client: &ApiClient,
        target: &Path,
        overwrite: bool,
    ) -> Result<FileDownloaded> {
        let settings = quick_settings();
        download(
            client,
            Some(SERVICE_ID),
            "/notes.txt",
            Some(target),
            overwrite,
            &settings,
        )
        .await
    }

    #[tokio::test]
    async fn listing_shows_sizes_of_files_only() {
        let server = MockServer::start().await;
        let entry = |name: &str, kind: &str, size: u64| {
            json!({"name": name, "path": format!("/{name}"), "kind": kind, "size": size,
                   "modified_at": "2026-12-22T10:00:00Z"})
        };
        serve(
            &server,
            &files_path(""),
            json!({"path": "/", "mount_path": "/data",
                   "entries": [entry("uploads", "directory", 4096), entry("app.db", "file", 2048)]}),
        )
        .await;

        let listing = list(&client_for(&server), Some(SERVICE_ID), "/")
            .await
            .unwrap();

        let text = render_text(&listing);
        assert!(text.contains("2.00 KiB"));
        assert!(!text.contains("4.00 KiB"));
        assert_eq!(render_json(&listing)["entries"][0]["size"], 4096);
    }

    #[tokio::test]
    async fn a_download_is_saved_and_not_replaced_without_force() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path(files_path("/content")))
            .and(query_param("path", "/notes.txt"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"0123456789".to_vec()))
            .expect(2)
            .mount(&server)
            .await;
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("notes.txt");
        let client = client_for(&server);

        let saved = download_to(&client, folder.path(), false).await.unwrap();
        assert_eq!(saved.file, target);
        assert_eq!(std::fs::read(&target).unwrap(), b"0123456789");

        std::fs::write(&target, b"mine").unwrap();
        let refused = download_to(&client, &target, false).await.unwrap_err();
        assert!(refused.to_string().contains("--force"));
        assert_eq!(std::fs::read(&target).unwrap(), b"mine");

        download_to(&client, &target, true).await.unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"0123456789");
        assert_eq!(files_in(folder.path()), 1);
    }

    #[tokio::test]
    async fn a_cut_download_continues_where_it_stopped() {
        let server = ScriptedServer::start(vec![
            "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: 10\r\n\r\n0123",
            "HTTP/1.1 206 Partial Content\r\nETag: \"v1\"\r\nContent-Length: 6\r\n\r\n456789",
        ])
        .await;
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("notes.txt");

        let saved = download_to(&client_at(&server.uri), &target, false)
            .await
            .unwrap();

        assert_eq!(saved.size_bytes, 10);
        assert_eq!(std::fs::read(&target).unwrap(), b"0123456789");
        let requests = server.requests().await;
        assert!(!requests[0].contains("range:"));
        assert!(requests[1].contains("range: bytes=4-"));
    }

    #[tokio::test]
    async fn a_file_that_changed_is_downloaded_from_the_start() {
        let server = ScriptedServer::start(vec![
            "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: 10\r\n\r\n0123",
            "HTTP/1.1 206 Partial Content\r\nETag: \"v2\"\r\nContent-Length: 2\r\n\r\nef",
            "HTTP/1.1 200 OK\r\nETag: \"v2\"\r\nContent-Length: 6\r\n\r\nabcdef",
        ])
        .await;
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("notes.txt");

        download_to(&client_at(&server.uri), &target, false)
            .await
            .unwrap();

        assert_eq!(std::fs::read(&target).unwrap(), b"abcdef");
        assert!(!server.requests().await[2].contains("range:"));
    }

    #[tokio::test]
    async fn a_download_that_keeps_breaking_leaves_nothing_behind() {
        let cut = "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: 10\r\n\r\n";
        let server = ScriptedServer::start(vec![cut; 4]).await;
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("notes.txt");

        let error = download_to(&client_at(&server.uri), &target, false)
            .await
            .unwrap_err();

        assert!(is_interruption(&error));
        assert_eq!(server.requests().await.len(), 4);
        assert_eq!(files_in(folder.path()), 0);
    }

    #[test]
    fn only_files_over_25_mb_go_through_storage() {
        assert_eq!(TransferSettings::default().direct_limit_bytes, 26_214_400);
    }

    #[tokio::test]
    async fn a_file_at_the_limit_is_sent_in_one_request() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path(files_path("/content")))
            .and(query_param("path", "/backup/big.bin"))
            .and(header("content-length", "8"))
            .and(body_bytes(b"12345678".to_vec()))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let (_folder, file) = local_file(b"12345678");

        let uploaded = upload(
            &client_for(&server),
            Some(SERVICE_ID),
            &file,
            "/backup/",
            &quick_settings(),
        )
        .await
        .unwrap();

        assert_eq!(uploaded.path, "/backup/big.bin");
    }

    async fn reserve_with_storage_status(server: &MockServer, storage_status: u16) {
        Mock::given(method("POST"))
            .and(path(files_path("/uploads")))
            .and(body_json(json!({"path": "/big.bin", "size": 9})))
            .respond_with(ResponseTemplate::new(201).set_body_json(json!({
                "upload": upload_json("pending"),
                "upload_url": format!("{}/storage/key?signature=secret", server.uri())
            })))
            .expect(1)
            .mount(server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/storage/key"))
            .and(body_bytes(b"123456789".to_vec()))
            .respond_with(ResponseTemplate::new(storage_status))
            .expect(1)
            .mount(server)
            .await;
    }

    async fn upload_large(server: &MockServer) -> Result<FileUploaded> {
        let (_folder, file) = local_file(b"123456789");
        let settings = quick_settings();
        upload(
            &client_for(server),
            Some(SERVICE_ID),
            &file,
            "/big.bin",
            &settings,
        )
        .await
    }

    #[tokio::test]
    async fn a_larger_file_goes_through_storage_without_the_api_key() {
        let server = MockServer::start().await;
        reserve_with_storage_status(&server, 200).await;
        expect_request(
            &server,
            "POST",
            &files_path(&format!("/uploads/{UPLOAD_ID}/transfer")),
            200,
            upload_json("transferring"),
        )
        .await;
        expect_request(
            &server,
            "GET",
            &files_path(&format!("/uploads/{UPLOAD_ID}")),
            200,
            upload_json("completed"),
        )
        .await;

        upload_large(&server).await.unwrap();

        let requests = server.received_requests().await.unwrap();
        let to_storage = requests
            .iter()
            .find(|request| request.url.path() == "/storage/key")
            .unwrap();
        assert!(!to_storage.headers.contains_key("authorization"));
        assert!(!to_storage.headers.contains_key("transfer-encoding"));
    }

    #[tokio::test]
    async fn a_failed_transfer_says_why() {
        let server = MockServer::start().await;
        reserve_with_storage_status(&server, 200).await;
        expect_request(
            &server,
            "POST",
            &files_path(&format!("/uploads/{UPLOAD_ID}/transfer")),
            200,
            upload_json("failed"),
        )
        .await;

        let error = upload_large(&server).await.unwrap_err();

        assert!(error.to_string().contains("Disk is full"));
    }

    #[tokio::test]
    async fn an_upload_that_storage_refuses_is_cancelled() {
        let server = MockServer::start().await;
        reserve_with_storage_status(&server, 403).await;
        Mock::given(method("DELETE"))
            .and(path(files_path(&format!("/uploads/{UPLOAD_ID}"))))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;

        let error = upload_large(&server).await.unwrap_err().to_string();

        assert!(error.contains("object storage refused"));
        assert!(!error.contains("signature"));
    }

    #[tokio::test]
    async fn directories_are_created_and_files_moved() {
        let server = MockServer::start().await;
        let expect_change = |suffix: &str, body: serde_json::Value| {
            Mock::given(method("POST"))
                .and(path(files_path(suffix)))
                .and(body_json(body))
                .respond_with(ResponseTemplate::new(204))
                .expect(1)
                .mount(&server)
        };
        expect_change("/directory", json!({"path": "/logs"})).await;
        expect_change("/move", json!({"path": "/a", "destination": "/logs/a"})).await;
        let client = client_for(&server);

        let created = create_directory(&client, Some(SERVICE_ID), "/logs").await;
        let moved = move_file(&client, Some(SERVICE_ID), "/a", "/logs/a").await;

        assert_eq!(render_text(&created.unwrap()), "Created /logs\n");
        assert_eq!(render_json(&moved.unwrap())["action"], "moved");
    }

    #[tokio::test]
    async fn deleting_passes_the_recursive_flag() {
        let server = MockServer::start().await;
        Mock::given(method("DELETE"))
            .and(path(files_path("")))
            .and(query_param("path", "/cache"))
            .and(query_param("recursive", "true"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;

        delete(&client_for(&server), Some(SERVICE_ID), "/cache", true, true)
            .await
            .unwrap();
    }

    #[test]
    fn deleting_without_a_terminal_needs_yes() {
        assert!(ensure_can_confirm(false, false)
            .unwrap_err()
            .to_string()
            .contains("--yes"));
        assert!(ensure_can_confirm(true, false).is_ok());
        assert!(ensure_can_confirm(false, true).is_ok());
    }

    #[test]
    fn a_path_without_a_file_name_is_refused() {
        assert_eq!(file_name_of("/logs/app.log").unwrap(), "app.log");
        assert!(file_name_of("/").is_err());
        assert!(file_name_of("/logs/..").is_err());
    }
}
