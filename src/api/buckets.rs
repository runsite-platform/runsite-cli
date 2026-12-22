use super::{
    ApiClient, Bucket, BucketCreate, BucketList, BucketUpdate, StorageKey, StorageKeyCreate,
    StorageKeyCreated, StorageKeyList,
};
use anyhow::{anyhow, Result};
use uuid::Uuid;

/// The largest page `GET /storage/keys` serves.
const KEY_PAGE_SIZE: usize = 100;
/// Stops paging even if the API keeps reporting more.
const MAX_KEY_PAGES: usize = 50;

impl ApiClient {
    /// Every bucket of the active workspace; buckets are not scoped to a project.
    pub async fn buckets(&self) -> Result<Vec<Bucket>> {
        let list: BucketList = self.get("/api/v1/storage/buckets").await?;
        Ok(list.buckets)
    }

    pub async fn bucket(&self, name: &str) -> Result<Bucket> {
        self.get(&bucket_path(name)).await
    }

    pub async fn create_bucket(&self, body: &BucketCreate) -> Result<Bucket> {
        self.post("/api/v1/storage/buckets", body).await
    }

    pub async fn update_bucket(&self, name: &str, body: &BucketUpdate) -> Result<Bucket> {
        self.patch(&bucket_path(name), body).await
    }

    pub async fn delete_bucket(&self, name: &str) -> Result<()> {
        self.delete_req(&bucket_path(name)).await
    }

    /// Every S3 access key of the active workspace, without the secrets.
    pub async fn storage_keys(&self) -> Result<Vec<StorageKey>> {
        let mut keys = Vec::new();
        for page in 1..=MAX_KEY_PAGES {
            let query = [
                ("page", page.to_string()),
                ("size", KEY_PAGE_SIZE.to_string()),
            ];
            let list: StorageKeyList = self.get_with_query("/api/v1/storage/keys", &query).await?;
            let page_was_full = list.keys.len() == KEY_PAGE_SIZE;
            keys.extend(list.keys);
            if !page_was_full || keys.len() as i64 >= list.total {
                return Ok(keys);
            }
        }
        Err(anyhow!(
            "more than {} access keys; manage them in the dashboard",
            MAX_KEY_PAGES * KEY_PAGE_SIZE
        ))
    }

    pub async fn create_storage_key(&self, body: &StorageKeyCreate) -> Result<StorageKeyCreated> {
        self.post("/api/v1/storage/keys", body).await
    }

    pub async fn delete_storage_key(&self, key_id: Uuid) -> Result<()> {
        self.delete_req(&format!("/api/v1/storage/keys/{key_id}"))
            .await
    }
}

fn bucket_path(name: &str) -> String {
    format!("/api/v1/storage/buckets/{name}")
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::*;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn access_keys_are_read_from_every_page() {
        let server = MockServer::start().await;
        let total = KEY_PAGE_SIZE + 1;
        for (page, count) in [("1", KEY_PAGE_SIZE), ("2", 1)] {
            let keys: Vec<_> = (0..count)
                .map(|_| {
                    serde_json::json!({
                        "id": Uuid::new_v4(), "access_key": "AK", "name": null, "is_active": true,
                        "permissions": {"read": true, "write": true, "delete": false, "admin": false},
                        "last_used_at": null, "created_at": "2026-12-22T10:00:00+00:00",
                        "bucket_id": null
                    })
                })
                .collect();
            Mock::given(method("GET"))
                .and(path("/api/v1/storage/keys"))
                .and(query_param("page", page))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "keys": keys, "total": total, "page": 1, "size": KEY_PAGE_SIZE
                })))
                .expect(1)
                .mount(&server)
                .await;
        }

        let keys = client_for(&server).storage_keys().await.unwrap();

        assert_eq!(keys.len(), total);
    }
}
