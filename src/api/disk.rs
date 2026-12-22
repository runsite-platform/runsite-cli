//! Files on the persistent disk of a service. Transfers use an HTTP client
//! without a total timeout and give up only when no bytes move.

use super::ApiClient;
use crate::error::ApiError;
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use futures_util::stream;
use indicatif::ProgressBar;
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, ETAG, RANGE};
use reqwest::{Body, Method, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use uuid::Uuid;

/// A transfer that moves no bytes for this long has failed.
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const SEND_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct DiskEntry {
    pub name: String,
    pub path: String,
    /// `file`, `directory`, `symlink` or `other`.
    pub kind: String,
    pub size: u64,
    pub modified_at: DateTime<Utc>,
}

/// `GET /web-services/{id}/disk/files`.
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub struct DiskListing {
    pub path: String,
    pub mount_path: String,
    pub entries: Vec<DiskEntry>,
}

/// A large file on its way to the disk through object storage.
#[derive(Debug, Deserialize, Clone, PartialEq)]
pub struct DiskUpload {
    pub id: Uuid,
    pub transferred_bytes: u64,
    /// `pending`, `transferring`, `completed` or `failed`.
    pub status: String,
    pub error_message: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ReservedUpload {
    pub upload: DiskUpload,
    pub upload_url: String,
}

/// The body of a file from some offset to its end.
#[derive(Debug)]
pub struct DiskDownload {
    response: Response,
    pub remaining_bytes: u64,
    pub etag: Option<String>,
    /// The server honoured the offset instead of sending the whole file.
    pub is_partial: bool,
}

impl DiskDownload {
    /// `None` once the whole body has arrived.
    pub async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>> {
        let chunk = within_idle_timeout(self.response.chunk()).await?;
        Ok(chunk.map(|bytes| bytes.to_vec()))
    }
}

async fn within_idle_timeout<T>(
    operation: impl std::future::Future<Output = reqwest::Result<T>>,
) -> Result<T> {
    match tokio::time::timeout(IDLE_TIMEOUT, operation).await {
        Ok(result) => Ok(result.map_err(network_error)?),
        Err(_) => Err(stalled_error().into()),
    }
}

/// The URL is left out because a storage URL carries its own signature.
fn network_error(error: reqwest::Error) -> ApiError {
    ApiError::network(&error.without_url())
}

fn stalled_error() -> ApiError {
    ApiError::Offline {
        message: format!(
            "The transfer stalled: no data moved for {} seconds",
            IDLE_TIMEOUT.as_secs()
        ),
    }
}

fn files_route(service_id: Uuid, suffix: &str) -> String {
    format!("/api/v1/web-services/{service_id}/disk/files{suffix}")
}

/// Returns when `sent_bytes` has not grown for a whole idle timeout.
async fn wait_for_stall(sent_bytes: &AtomicU64) {
    let mut previous = sent_bytes.load(Ordering::Relaxed);
    loop {
        tokio::time::sleep(IDLE_TIMEOUT).await;
        let current = sent_bytes.load(Ordering::Relaxed);
        if current == previous {
            return;
        }
        previous = current;
    }
}

/// Streams `file` as the request body without holding it in memory.
async fn send_file(
    request: RequestBuilder,
    file: &Path,
    size: u64,
    progress: &ProgressBar,
) -> Result<Response> {
    let source = tokio::fs::File::open(file)
        .await
        .with_context(|| format!("could not read {}", file.display()))?;
    let sent_bytes = Arc::new(AtomicU64::new(0));
    let (counter, bar) = (sent_bytes.clone(), progress.clone());
    let body = stream::try_unfold(source, move |mut source| {
        let (counter, bar) = (counter.clone(), bar.clone());
        async move {
            let mut buffer = vec![0; SEND_CHUNK_BYTES];
            let count = source.read(&mut buffer).await?;
            if count == 0 {
                return Ok::<_, io::Error>(None);
            }
            buffer.truncate(count);
            counter.fetch_add(count as u64, Ordering::Relaxed);
            bar.inc(count as u64);
            Ok(Some((buffer, source)))
        }
    });
    // Storage refuses a chunked body, so the length is always declared.
    let request = request
        .header(CONTENT_LENGTH, size)
        .body(Body::wrap_stream(body));
    tokio::select! {
        response = request.send() => Ok(response.map_err(network_error)?),
        () = wait_for_stall(&sent_bytes) => Err(stalled_error().into()),
    }
}

impl ApiClient {
    pub async fn disk_files(&self, service_id: Uuid, path: &str) -> Result<DiskListing> {
        self.get_with_query(&files_route(service_id, ""), &[("path", path.to_string())])
            .await
    }

    /// Open a file from byte `offset` to its end.
    pub async fn open_disk_file(
        &self,
        service_id: Uuid,
        path: &str,
        offset: u64,
    ) -> Result<DiskDownload> {
        let mut request = self
            .authorized_transfer(Method::GET, &files_route(service_id, "/content"))?
            .query(&[("path", path)]);
        if offset > 0 {
            request = request.header(RANGE, format!("bytes={offset}-"));
        }
        let response = within_idle_timeout(request.send()).await?;
        let response = self.ensure_success(response).await?;
        let header = |name| {
            let value = response.headers().get(name)?;
            value.to_str().ok().map(str::to_string)
        };
        let Some(remaining_bytes) = header(CONTENT_LENGTH).and_then(|size| size.parse().ok())
        else {
            bail!("the server did not say how large the file is");
        };
        Ok(DiskDownload {
            remaining_bytes,
            etag: header(ETAG),
            is_partial: response.status() == StatusCode::PARTIAL_CONTENT,
            response,
        })
    }

    /// Send a file in one request; the API takes up to 25 MB this way.
    pub async fn put_disk_file(
        &self,
        service_id: Uuid,
        path: &str,
        file: &Path,
        size: u64,
        progress: &ProgressBar,
    ) -> Result<()> {
        let request = self
            .authorized_transfer(Method::PUT, &files_route(service_id, "/content"))?
            .query(&[("path", path)])
            .header(CONTENT_TYPE, "application/octet-stream");
        let response = send_file(request, file, size, progress).await?;
        self.ensure_success(response).await.map(drop)
    }

    pub async fn reserve_disk_upload(
        &self,
        service_id: Uuid,
        path: &str,
        size: u64,
    ) -> Result<ReservedUpload> {
        self.post(
            &files_route(service_id, "/uploads"),
            &json!({"path": path, "size": size}),
        )
        .await
    }

    /// Send a file to the storage URL of a reserved upload. The URL is already
    /// signed, so the API key must not go with it.
    pub async fn send_to_storage(
        &self,
        upload_url: &str,
        file: &Path,
        size: u64,
        progress: &ProgressBar,
    ) -> Result<()> {
        let response = send_file(self.transfer_http.put(upload_url), file, size, progress).await?;
        if !response.status().is_success() {
            bail!("object storage refused the file: {}", response.status());
        }
        Ok(())
    }

    pub async fn start_disk_transfer(
        &self,
        service_id: Uuid,
        upload_id: Uuid,
    ) -> Result<DiskUpload> {
        self.post_empty(&files_route(
            service_id,
            &format!("/uploads/{upload_id}/transfer"),
        ))
        .await
    }

    pub async fn disk_upload(&self, service_id: Uuid, upload_id: Uuid) -> Result<DiskUpload> {
        self.get(&files_route(service_id, &format!("/uploads/{upload_id}")))
            .await
    }

    pub async fn cancel_disk_upload(&self, service_id: Uuid, upload_id: Uuid) -> Result<()> {
        self.delete_req(&files_route(service_id, &format!("/uploads/{upload_id}")))
            .await
    }

    pub async fn create_disk_directory(&self, service_id: Uuid, path: &str) -> Result<()> {
        let body = json!({ "path": path });
        self.post_without_answer(&files_route(service_id, "/directory"), &body)
            .await
    }

    pub async fn move_disk_file(
        &self,
        service_id: Uuid,
        path: &str,
        destination: &str,
    ) -> Result<()> {
        let body = json!({"path": path, "destination": destination});
        self.post_without_answer(&files_route(service_id, "/move"), &body)
            .await
    }

    pub async fn delete_disk_file(
        &self,
        service_id: Uuid,
        path: &str,
        recursive: bool,
    ) -> Result<()> {
        let request = self
            .authorized(Method::DELETE, &files_route(service_id, ""))?
            .query(&[("path", path), ("recursive", &recursive.to_string())]);
        self.send_without_answer(request).await
    }
}
