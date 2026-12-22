mod billing;
mod buckets;
mod databases;
mod deployments;
mod disk;
mod email;
mod env;
mod login;
mod lookup;
mod projects;
mod services;
mod shell;
mod status;
mod streams;
#[cfg(test)]
pub mod test_support;
mod types;
mod users;
pub use databases::{DatabaseCommand, DatabaseEngine};
pub use disk::{DiskDownload, DiskListing, DiskUpload};
pub use login::Credentials;
pub use lookup::ProjectScope;
pub use services::ServiceCommand;
pub use shell::ShellEvent;
pub use status::{Condition, DatabaseStatus, DeploymentStatus, ServiceStatus, Status};
pub use types::*;

use crate::config::ActiveProfile;
use crate::error::ApiError;
use anyhow::{anyhow, Context, Result};
use reqwest::{Client, Method, RequestBuilder, Response};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::time::Duration;
use uuid::Uuid;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A request that hangs longer than this fails instead of freezing the CLI or a TUI poll.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct ApiClient {
    http: Client,
    /// For file transfers: no total timeout and no cookies.
    transfer_http: Client,
    base_url: String,
    profile: ActiveProfile,
    /// The service `runsite link` tied the working folder to, if any.
    linked_service_id: Option<Uuid>,
}

impl ApiClient {
    /// Talks to the profile's API URL with its current token, so a key stored
    /// on `profile` later is used by this client too.
    pub fn new(profile: ActiveProfile) -> Self {
        // The login flow authenticates with httpOnly cookies: /api/auth/login sets
        // `access_token`, which the follow-up /api/api-keys call must carry.
        let http = Client::builder()
            .cookie_store(true)
            .user_agent(crate::USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .build()
            .expect("failed to build HTTP client");
        let transfer_http = Client::builder()
            .user_agent(crate::USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .expect("failed to build HTTP client");
        Self {
            http,
            transfer_http,
            base_url: profile.api_url().trim_end_matches('/').to_string(),
            profile,
            linked_service_id: None,
        }
    }

    /// Commands that name no service act on `service_id`.
    pub fn with_linked_service(mut self, service_id: Option<Uuid>) -> Self {
        self.linked_service_id = service_id;
        self
    }

    /// Project selected with `runsite project use`, if any.
    pub fn current_project_id(&self) -> Option<Uuid> {
        self.profile.current_project_id()
    }

    fn auth_token(&self) -> Option<String> {
        self.profile.token()
    }

    pub async fn mint_api_key(&self, name: &str) -> Result<String> {
        let value: Value = self
            .send(
                self.http
                    .post(format!("{}/api/api-keys", self.base_url))
                    .json(&serde_json::json!({ "name": name, "scope": "write" })),
            )
            .await?;
        value["plaintext_key"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| anyhow!("server did not return plaintext_key"))
    }

    async fn handle_response<T: DeserializeOwned>(&self, response: Response) -> Result<T> {
        let status = response.status();
        if status.is_success() {
            response
                .json::<T>()
                .await
                .context("failed to parse response")
        } else {
            let body = response.json::<Value>().await.ok();
            Err(ApiError::from_response(status.as_u16(), body).into())
        }
    }

    /// A request to `path` on the API, carrying the profile's token.
    fn authorized(&self, method: Method, path: &str) -> Result<RequestBuilder> {
        self.authorized_on(&self.http, method, path)
    }

    /// Like `authorized`, for a request that may take longer than `REQUEST_TIMEOUT`.
    fn authorized_transfer(&self, method: Method, path: &str) -> Result<RequestBuilder> {
        self.authorized_on(&self.transfer_http, method, path)
    }

    fn authorized_on(&self, http: &Client, method: Method, path: &str) -> Result<RequestBuilder> {
        let token = self.auth_token().ok_or_else(ApiError::not_logged_in)?;
        Ok(http
            .request(method, format!("{}{}", self.base_url, path))
            .bearer_auth(token))
    }

    async fn send<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T> {
        let response = request
            .send()
            .await
            .map_err(|error| ApiError::network(&error))?;
        self.handle_response(response).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.send(self.authorized(Method::GET, path)?).await
    }

    async fn get_with_query<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T> {
        self.send(self.authorized(Method::GET, path)?.query(query))
            .await
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl serde::Serialize,
    ) -> Result<T> {
        self.send(self.authorized(Method::POST, path)?.json(body))
            .await
    }

    async fn post_empty<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.post(path, &serde_json::json!({})).await
    }

    async fn put<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl serde::Serialize,
    ) -> Result<T> {
        self.send(self.authorized(Method::PUT, path)?.json(body))
            .await
    }

    async fn patch<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl serde::Serialize,
    ) -> Result<T> {
        self.send(self.authorized(Method::PATCH, path)?.json(body))
            .await
    }

    async fn delete_req(&self, path: &str) -> Result<()> {
        self.send_without_answer(self.authorized(Method::DELETE, path)?)
            .await
    }

    async fn post_without_answer(&self, path: &str, body: &impl serde::Serialize) -> Result<()> {
        self.send_without_answer(self.authorized(Method::POST, path)?.json(body))
            .await
    }

    /// For requests answered with 204 and no body.
    async fn send_without_answer(&self, request: RequestBuilder) -> Result<()> {
        let response = request
            .send()
            .await
            .map_err(|error| ApiError::network(&error))?;
        self.ensure_success(response).await.map(drop)
    }

    /// The response itself when it succeeded, otherwise the API's error.
    async fn ensure_success(&self, response: Response) -> Result<Response> {
        if response.status().is_success() {
            return Ok(response);
        }
        Err(self
            .handle_response::<Value>(response)
            .await
            .expect_err("the response is an error"))
    }

    async fn get_bytes(&self, path: &str) -> Result<Vec<u8>> {
        let response = self
            .authorized(Method::GET, path)?
            .send()
            .await
            .map_err(|error| ApiError::network(&error))?;
        if response.status().is_success() {
            return Ok(response
                .bytes()
                .await
                .map_err(|error| ApiError::network(&error))?
                .to_vec());
        }
        self.handle_response(response).await
    }

    /// Confirm an API key is valid and return its owner.
    pub async fn verify_api_key(&self, key: &str) -> Result<User> {
        self.send(
            self.http
                .get(format!("{}/api/v1/users/me", self.base_url))
                .bearer_auth(key),
        )
        .await
    }

    /// Log in with email + password. The session lives in the client's cookie jar;
    /// the response body carries the user, not a token. A 202 means the account
    /// has two-factor auth and the pending login is held in a challenge cookie.
    pub async fn post_login(&self, email: &str, password: &str) -> Result<PasswordLogin> {
        let response = self
            .http
            .post(format!("{}/api/auth/login", self.base_url))
            .json(&serde_json::json!({ "email": email, "password": password }))
            .send()
            .await
            .map_err(|error| ApiError::network(&error))?;
        if response.status() == reqwest::StatusCode::ACCEPTED {
            return Ok(PasswordLogin::CodeRequired);
        }
        Ok(PasswordLogin::Authenticated(
            self.handle_response(response).await?,
        ))
    }

    /// Finish a two-step login with an authenticator or recovery code.
    pub async fn post_two_factor_code(&self, code: &str) -> Result<User> {
        self.send(
            self.http
                .post(format!("{}/api/auth/2fa/verify", self.base_url))
                .json(&serde_json::json!({ "code": code })),
        )
        .await
    }
}

pub enum PasswordLogin {
    Authenticated(User),
    CodeRequired,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trailing_slash_in_the_api_url_is_dropped() {
        let profile = crate::config::Profile {
            api_url: "https://api.runsite.app/".to_string(),
            ..Default::default()
        };
        let client = ApiClient::new(ActiveProfile::in_memory("default", profile, None));
        assert_eq!(client.base_url, "https://api.runsite.app");
    }
}
