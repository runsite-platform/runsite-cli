use super::ApiClient;
use crate::config::{ActiveProfile, Profile};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const TEST_KEY: &str = "ak_live_test";
pub const PROJECT_ID: &str = "ca83c4a9-1517-4fe3-93aa-bbdab4eaee23";
pub const SERVICE_ID: &str = "3f2a1b4c-0000-4000-8000-000000000001";
pub const DATABASE_ID: &str = "3f2a1b4c-0000-4000-8000-000000000004";

pub fn uuid(text: &str) -> Uuid {
    Uuid::parse_str(text).unwrap()
}

/// A client of a server that is not a `MockServer`.
pub fn client_at(uri: &str) -> ApiClient {
    let profile = Profile {
        api_url: uri.to_string(),
        api_key: Some(TEST_KEY.to_string()),
        ..Default::default()
    };
    ApiClient::new(ActiveProfile::in_memory("default", profile, None))
}

pub fn client_for(server: &MockServer) -> ApiClient {
    client_in_project(server, None)
}

/// A client whose profile has `project_id` selected with `runsite project use`.
pub fn client_in_project(server: &MockServer, project_id: Option<&str>) -> ApiClient {
    session_in_project(server, project_id).0
}

/// A client and the in-memory profile it reads, for commands that take both.
pub fn session_in_project(
    server: &MockServer,
    project_id: Option<&str>,
) -> (ApiClient, ActiveProfile) {
    let profile = Profile {
        api_url: server.uri(),
        api_key: Some(TEST_KEY.to_string()),
        current_project_id: project_id.map(str::to_string),
    };
    let active = ActiveProfile::in_memory("default", profile, None);
    (ApiClient::new(active.clone()), active)
}

pub async fn serve(server: &MockServer, route: &str, body: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path(route))
        .and(header(
            "authorization",
            format!("Bearer {TEST_KEY}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

/// Expect exactly one authenticated request and answer it with `body`.
pub async fn expect_request(
    server: &MockServer,
    http_method: &str,
    route: &str,
    status: u16,
    body: serde_json::Value,
) {
    Mock::given(method(http_method))
        .and(path(route))
        .and(header(
            "authorization",
            format!("Bearer {TEST_KEY}").as_str(),
        ))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .expect(1)
        .mount(server)
        .await;
}

/// Answers one connection per raw response and closes it, so a response can be
/// cut short, which `MockServer` cannot do.
pub struct ScriptedServer {
    pub uri: String,
    served: tokio::task::JoinHandle<Vec<String>>,
}

impl ScriptedServer {
    pub async fn start(responses: Vec<&'static str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let uri = format!("http://{}", listener.local_addr().unwrap());
        let served = tokio::spawn(async move {
            let mut requests = Vec::new();
            for response in responses {
                let (mut connection, _) = listener.accept().await.unwrap();
                let mut request = vec![0; 8192];
                let length = connection.read(&mut request).await.unwrap();
                requests.push(String::from_utf8_lossy(&request[..length]).to_lowercase());
                connection.write_all(response.as_bytes()).await.unwrap();
                connection.shutdown().await.unwrap();
            }
            requests
        });
        Self { uri, served }
    }

    /// Every request head in lower case, once all responses have been used.
    pub async fn requests(self) -> Vec<String> {
        tokio::time::timeout(Duration::from_secs(5), self.served)
            .await
            .expect("not every scripted response was requested")
            .unwrap()
    }
}
