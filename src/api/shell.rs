//! A shell or one command in a running instance of a service, over the public
//! API's shell WebSocket. Needs an admin-scoped API key.

use super::streams::{refusal_message, Socket};
use super::ApiClient;
use anyhow::{anyhow, Result};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};
use uuid::Uuid;

/// The server's message when an interactive shell exits on its own.
const SHELL_ENDED: &str = "Shell session ended";

/// What the container sent.
#[derive(Debug, PartialEq)]
pub enum ShellEvent {
    Output(String),
    /// Only a command run without a terminal tells its stderr apart.
    ErrorOutput(String),
    /// A command finished; `None` when Kubernetes did not report its code.
    Exited(Option<i32>),
}

pub struct ShellInput {
    sink: SplitSink<Socket, Message>,
}

pub struct ShellOutput {
    stream: SplitStream<Socket>,
}

impl ApiClient {
    /// An interactive shell on a terminal of `size` (columns, rows).
    pub async fn open_shell(
        &self,
        service_id: Uuid,
        size: Option<(u16, u16)>,
    ) -> Result<(ShellInput, ShellOutput)> {
        let query: Vec<(&str, String)> = size
            .map(|(columns, rows)| vec![("cols", columns.to_string()), ("rows", rows.to_string())])
            .unwrap_or_default();
        self.open_shell_socket(service_id, &query).await
    }

    /// Run `command` without a terminal; the output ends with [`ShellEvent::Exited`].
    pub async fn run_in_service(
        &self,
        service_id: Uuid,
        command: &[String],
    ) -> Result<(ShellInput, ShellOutput)> {
        let query: Vec<(&str, String)> = command
            .iter()
            .map(|argument| ("command", argument.clone()))
            .collect();
        self.open_shell_socket(service_id, &query).await
    }

    async fn open_shell_socket(
        &self,
        service_id: Uuid,
        query: &[(&str, String)],
    ) -> Result<(ShellInput, ShellOutput)> {
        let path = format!("/api/v1/web-services/{service_id}/shell");
        let (sink, stream) = self.open_socket(&path, query, "the shell").await?.split();
        Ok((ShellInput { sink }, ShellOutput { stream }))
    }
}

impl ShellInput {
    pub async fn send_input(&mut self, data: &str) -> Result<()> {
        self.send(json!({ "type": "input", "data": data })).await
    }

    pub async fn resize(&mut self, columns: u16, rows: u16) -> Result<()> {
        self.send(json!({ "type": "resize", "cols": columns, "rows": rows }))
            .await
    }

    async fn send(&mut self, message: Value) -> Result<()> {
        self.sink
            .send(Message::text(message.to_string()))
            .await
            .map_err(|error| anyhow!("the shell connection dropped: {error}"))
    }
}

impl ShellOutput {
    /// The next thing the container sent, or `None` once the session is over.
    pub async fn next_event(&mut self) -> Result<Option<ShellEvent>> {
        while let Some(message) = self.stream.next().await {
            let text = match message {
                Ok(Message::Text(text)) => text,
                Ok(Message::Close(_)) => return Ok(None),
                Ok(_) => continue,
                Err(SocketError::ConnectionClosed | SocketError::AlreadyClosed) => return Ok(None),
                Err(error) => return Err(anyhow!("the shell connection dropped: {error}")),
            };
            match parse_frame(text.as_str()) {
                Frame::Event(event) => return Ok(Some(event)),
                Frame::Ignored => continue,
                Frame::Ended => return Ok(None),
                Frame::Failed(reason) => return Err(anyhow!(reason)),
            }
        }
        Ok(None)
    }
}

#[derive(Debug, PartialEq)]
enum Frame {
    Event(ShellEvent),
    /// `connected`, heartbeats and anything this CLI does not know yet.
    Ignored,
    Ended,
    Failed(String),
}

fn parse_frame(text: &str) -> Frame {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(text) else {
        return Frame::Ignored;
    };
    if let Some(error) = fields.get("error") {
        return Frame::Failed(refusal_message(error));
    }
    let text_field = |name: &str| fields.get(name).and_then(Value::as_str).unwrap_or_default();
    match text_field("type") {
        "output" if text_field("stream") == "stderr" => {
            Frame::Event(ShellEvent::ErrorOutput(text_field("data").to_string()))
        }
        "output" => Frame::Event(ShellEvent::Output(text_field("data").to_string())),
        "exit" => Frame::Event(ShellEvent::Exited(
            fields
                .get("code")
                .and_then(Value::as_i64)
                .and_then(|code| i32::try_from(code).ok()),
        )),
        "error" if text_field("message") == SHELL_ENDED => Frame::Ended,
        "error" => Frame::Failed(text_field("message").to_string()),
        _ => Frame::Ignored,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_split_by_stream() {
        assert_eq!(
            parse_frame(r#"{"type": "output", "data": "ls\r\n"}"#),
            Frame::Event(ShellEvent::Output("ls\r\n".to_string()))
        );
        assert_eq!(
            parse_frame(r#"{"type": "output", "data": "oops\n", "stream": "stderr"}"#),
            Frame::Event(ShellEvent::ErrorOutput("oops\n".to_string()))
        );
    }

    #[test]
    fn a_finished_command_reports_its_code() {
        assert_eq!(
            parse_frame(r#"{"type": "exit", "code": 3}"#),
            Frame::Event(ShellEvent::Exited(Some(3)))
        );
        assert_eq!(
            parse_frame(r#"{"type": "exit", "code": null}"#),
            Frame::Event(ShellEvent::Exited(None))
        );
    }

    #[test]
    fn a_shell_that_exits_ends_quietly_and_other_errors_fail() {
        assert_eq!(
            parse_frame(r#"{"type": "error", "message": "Shell session ended"}"#),
            Frame::Ended
        );
        assert_eq!(
            parse_frame(r#"{"type": "error", "message": "Web service is not running"}"#),
            Frame::Failed("Web service is not running".to_string())
        );
        assert_eq!(
            parse_frame(r#"{"error": "API key required"}"#),
            Frame::Failed("API key required".to_string())
        );
    }

    #[test]
    fn housekeeping_messages_are_ignored() {
        for text in [
            r#"{"type": "connected"}"#,
            r#"{"type": "pong"}"#,
            "not json",
        ] {
            assert_eq!(parse_frame(text), Frame::Ignored, "{text}");
        }
    }

    mod live {
        use super::super::*;
        use crate::api::test_support::TEST_KEY;
        use crate::config::{ActiveProfile, Profile};
        use std::time::Duration;
        use tokio::net::TcpListener;
        use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

        /// Serves one shell socket that sends `frames`, and returns the URI the client asked for.
        // The handshake callback's signature is tungstenite's, large error and all.
        #[allow(clippy::result_large_err)]
        async fn serve_shell(
            frames: Vec<&'static str>,
        ) -> (String, tokio::task::JoinHandle<String>) {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut requested = String::new();
                let mut socket = tokio_tungstenite::accept_hdr_async(
                    tcp,
                    |request: &Request, response: Response| {
                        requested = request.uri().to_string();
                        Ok(response)
                    },
                )
                .await
                .unwrap();
                for frame in frames {
                    socket.send(Message::text(frame)).await.unwrap();
                }
                let _ = socket.close(None).await;
                requested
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

        #[tokio::test]
        async fn a_command_streams_its_output_and_exit_code() {
            let (api_url, server) = serve_shell(vec![
                r#"{"type": "connected"}"#,
                r#"{"type": "output", "data": "total 0\n"}"#,
                r#"{"type": "output", "data": "denied\n", "stream": "stderr"}"#,
                r#"{"type": "exit", "code": 2}"#,
            ])
            .await;
            let service_id = Uuid::new_v4();
            let command = ["ls".to_string(), "-la /app".to_string()];

            let (_input, mut output) = client(api_url)
                .run_in_service(service_id, &command)
                .await
                .unwrap();
            let mut events = Vec::new();
            while let Some(event) =
                tokio::time::timeout(Duration::from_secs(5), output.next_event())
                    .await
                    .unwrap()
                    .unwrap()
            {
                events.push(event);
            }

            assert_eq!(
                events,
                [
                    ShellEvent::Output("total 0\n".to_string()),
                    ShellEvent::ErrorOutput("denied\n".to_string()),
                    ShellEvent::Exited(Some(2)),
                ]
            );
            assert_eq!(
                server.await.unwrap(),
                format!("/api/v1/web-services/{service_id}/shell?command=ls&command=-la+%2Fapp")
            );
        }
    }
}
