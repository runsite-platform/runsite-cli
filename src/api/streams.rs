//! Live log streams: WebSockets on the public API, authenticated by the same
//! API key as every other request.

use super::{ApiClient, CONNECT_TIMEOUT};
use crate::error::ApiError;
use anyhow::{anyhow, Context, Result};
use futures_util::StreamExt;
use serde_json::Value;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{AUTHORIZATION, USER_AGENT};
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use uuid::Uuid;

/// The most backlog lines the server sends before following a service's logs.
const MAX_FOLLOW_TAIL: u32 = 2000;

pub(super) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct LogStream {
    socket: Socket,
}

/// One text frame from a log stream.
#[derive(Debug, PartialEq)]
enum Frame {
    Line(String),
    /// Sent while nothing happens, so proxies keep the socket open.
    Heartbeat,
    /// The server explains why it stops, then closes the socket.
    Refused(String),
}

impl ApiClient {
    /// Build logs of a deployment: the backlog, then new lines until it finishes.
    pub async fn follow_build_logs(
        &self,
        service_id: Uuid,
        deployment_id: Uuid,
    ) -> Result<LogStream> {
        let path =
            format!("/api/v1/web-services/{service_id}/deployments/{deployment_id}/logs/stream");
        let socket = self.open_socket(&path, &[], "the log stream").await?;
        Ok(LogStream { socket })
    }

    /// Runtime logs of a running service: the last `tail` lines, then new ones as they come.
    pub async fn follow_service_logs(&self, service_id: Uuid, tail: u32) -> Result<LogStream> {
        let tail = tail.clamp(1, MAX_FOLLOW_TAIL);
        let path = format!("/api/v1/web-services/{service_id}/logs/stream");
        let socket = self
            .open_socket(&path, &[("tail", tail.to_string())], "the log stream")
            .await?;
        Ok(LogStream { socket })
    }

    /// A WebSocket to `path` on the API, carrying the profile's API key.
    /// `what` names it in errors, such as "the log stream".
    pub(super) async fn open_socket(
        &self,
        path: &str,
        query: &[(&str, String)],
        what: &str,
    ) -> Result<Socket> {
        let token = self.auth_token().ok_or_else(ApiError::not_logged_in)?;
        let mut request = websocket_url(&self.base_url, path, query)?
            .into_client_request()
            .with_context(|| format!("invalid URL for {what}"))?;
        let headers = request.headers_mut();
        headers.insert(AUTHORIZATION, format!("Bearer {token}").parse()?);
        headers.insert(USER_AGENT, crate::USER_AGENT.parse()?);

        let connected = tokio::time::timeout(CONNECT_TIMEOUT, connect_async(request))
            .await
            .map_err(|_| anyhow!("timed out connecting to {what}"))?;
        match connected {
            Ok((socket, _)) => Ok(socket),
            Err(SocketError::Http(response)) => Err(anyhow!(
                "the server refused {what} (HTTP {}); it may not support it yet",
                response.status().as_u16()
            )),
            Err(error) => Err(anyhow!("could not open {what}: {error}")),
        }
    }
}

impl LogStream {
    /// The next log line, or `None` once the server ends the stream.
    pub async fn next_line(&mut self) -> Result<Option<String>> {
        while let Some(message) = self.socket.next().await {
            let text = match message {
                Ok(Message::Text(text)) => text,
                Ok(Message::Close(_)) => return Ok(None),
                Ok(_) => continue,
                Err(SocketError::ConnectionClosed | SocketError::AlreadyClosed) => return Ok(None),
                Err(error) => return Err(anyhow!("log stream interrupted: {error}")),
            };
            match classify_frame(text.as_str()) {
                Frame::Line(line) => return Ok(Some(line)),
                Frame::Heartbeat => continue,
                Frame::Refused(reason) => return Err(anyhow!(reason)),
            }
        }
        Ok(None)
    }
}

fn websocket_url(base_url: &str, path: &str, query: &[(&str, String)]) -> Result<String> {
    let mut url = url::Url::parse(&format!("{base_url}{path}")).context("invalid API URL")?;
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err(anyhow!("API URL must start with http:// or https://")),
    };
    url.set_scheme(scheme)
        .map_err(|_| anyhow!("cannot use {base_url} for a WebSocket"))?;
    if !query.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for (name, value) in query {
            pairs.append_pair(name, value);
        }
    }
    Ok(url.to_string())
}

fn classify_frame(text: &str) -> Frame {
    let line = text.trim_end_matches(['\n', '\r']);
    if line.trim_matches(['\0', ' ']).is_empty() {
        return Frame::Heartbeat;
    }
    if line.starts_with('{') {
        if let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(line) {
            if fields.len() == 1 && fields.get("type").and_then(Value::as_str) == Some("ping") {
                return Frame::Heartbeat;
            }
            if fields.len() == 1 {
                if let Some(error) = fields.get("error") {
                    return Frame::Refused(refusal_message(error));
                }
            }
        }
    }
    Frame::Line(line.to_string())
}

/// Why the server refused a socket, from the `error` it sent before closing it.
pub(super) fn refusal_message(error: &Value) -> String {
    match error {
        Value::String(message) => message.clone(),
        Value::Object(detail)
            if detail.get("code").and_then(Value::as_str) == Some("insufficient_scope") =>
        {
            let required = detail
                .get("required")
                .and_then(Value::as_str)
                .unwrap_or("a higher");
            format!(
                "this API key's scope is too low: this needs `{required}`. \
                 Create a key with that scope in the dashboard and run `runsite login --token <key>`"
            )
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_api_url_scheme_becomes_a_websocket_scheme() {
        assert_eq!(
            websocket_url("https://api.runsite.app", "/api/v1/x", &[]).unwrap(),
            "wss://api.runsite.app/api/v1/x"
        );
        assert_eq!(
            websocket_url("http://localhost:8000", "/api/v1/x", &[]).unwrap(),
            "ws://localhost:8000/api/v1/x"
        );
        assert!(websocket_url("ftp://example.com", "/", &[]).is_err());
    }

    #[test]
    fn query_values_are_encoded() {
        let query = [
            ("command", "echo".to_string()),
            ("command", "a b&c=d".to_string()),
        ];
        assert_eq!(
            websocket_url("https://api.runsite.app", "/api/v1/shell", &query).unwrap(),
            "wss://api.runsite.app/api/v1/shell?command=echo&command=a+b%26c%3Dd"
        );
    }

    #[test]
    fn log_lines_lose_only_their_line_break() {
        assert_eq!(
            classify_frame("Step 1/5 : FROM node:20\n"),
            Frame::Line("Step 1/5 : FROM node:20".to_string())
        );
        assert_eq!(
            classify_frame(r#"{"level":"info","msg":"ready"}"#),
            Frame::Line(r#"{"level":"info","msg":"ready"}"#.to_string())
        );
    }

    #[test]
    fn heartbeats_of_both_streams_are_skipped() {
        assert_eq!(classify_frame("\u{0}\n"), Frame::Heartbeat);
        assert_eq!(classify_frame(r#"{"type": "ping"}"#), Frame::Heartbeat);
    }

    #[test]
    fn a_server_error_is_a_refusal() {
        assert_eq!(
            classify_frame(r#"{"error": "Web service is not running"}"#),
            Frame::Refused("Web service is not running".to_string())
        );
        assert_eq!(
            classify_frame(
                r#"{"error": {"code": "insufficient_scope", "required": "read", "actual": "none"}}"#
            ),
            Frame::Refused(
                "this API key's scope is too low: this needs `read`. Create a key with that scope \
                 in the dashboard and run `runsite login --token <key>`"
                    .to_string()
            )
        );
    }

    mod live {
        use super::super::*;
        use crate::api::test_support::TEST_KEY;
        use crate::config::{ActiveProfile, Profile};
        use futures_util::SinkExt;
        use std::time::Duration;
        use tokio::net::TcpListener;
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
        use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
        use tokio_tungstenite::tungstenite::protocol::CloseFrame;

        const STEP_TIMEOUT: Duration = Duration::from_secs(5);

        /// Serves one WebSocket that sends `frames`, then closes with `close_code`.
        /// Returns the API URL and the Authorization header the client sent.
        // The handshake callback's signature is tungstenite's, large error and all.
        #[allow(clippy::result_large_err)]
        async fn serve_once(
            frames: Vec<&'static str>,
            close_code: u16,
        ) -> (String, tokio::task::JoinHandle<Option<String>>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut authorization = None;
                let mut socket = tokio_tungstenite::accept_hdr_async(
                    tcp,
                    |request: &Request, response: Response| {
                        authorization = request
                            .headers()
                            .get("authorization")
                            .and_then(|value| value.to_str().ok())
                            .map(str::to_string);
                        Ok(response)
                    },
                )
                .await
                .unwrap();
                for frame in frames {
                    socket.send(Message::text(frame)).await.unwrap();
                }
                let _ = socket
                    .close(Some(CloseFrame {
                        code: CloseCode::from(close_code),
                        reason: "".into(),
                    }))
                    .await;
                authorization
            });
            (format!("http://{address}"), server)
        }

        fn client(api_url: String) -> ApiClient {
            let profile = Profile {
                api_url,
                api_key: Some(TEST_KEY.to_string()),
                current_project_id: None,
            };
            ApiClient::new(ActiveProfile::in_memory("default", profile, None))
        }

        async fn read_all(stream: &mut LogStream) -> Result<Vec<String>> {
            let mut lines = Vec::new();
            while let Some(line) = tokio::time::timeout(STEP_TIMEOUT, stream.next_line()).await?? {
                lines.push(line);
            }
            Ok(lines)
        }

        #[tokio::test]
        async fn lines_arrive_without_heartbeats_until_the_server_closes() {
            let (api_url, server) = serve_once(
                vec![
                    "Cloning repository\n",
                    "\u{0}\n",
                    r#"{"type": "ping"}"#,
                    "Build finished",
                ],
                1000,
            )
            .await;
            let deployment_id = Uuid::new_v4();

            let mut stream = client(api_url)
                .follow_build_logs(Uuid::new_v4(), deployment_id)
                .await
                .unwrap();
            let lines = read_all(&mut stream).await.unwrap();

            assert_eq!(lines, ["Cloning repository", "Build finished"]);
            let authorization = server.await.unwrap();
            assert_eq!(
                authorization.as_deref(),
                Some(format!("Bearer {TEST_KEY}").as_str())
            );
        }

        #[tokio::test]
        async fn a_refusal_from_the_server_is_an_error() {
            let (api_url, server) =
                serve_once(vec![r#"{"error": "Web service is not running"}"#], 4400).await;

            let mut stream = client(api_url)
                .follow_service_logs(Uuid::new_v4(), 100)
                .await
                .unwrap();
            let error = read_all(&mut stream).await.unwrap_err();

            assert_eq!(error.to_string(), "Web service is not running");
            server.await.unwrap();
        }
    }
}
