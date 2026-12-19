use crate::api::{ApiClient, ShellEvent};
use anyhow::{bail, Result};
use std::fmt;
use std::io::{self, IsTerminal, Read, Write};
use std::time::Duration;
use tokio::sync::mpsc;

/// How often the terminal size is compared, so a resized window reaches the shell.
const RESIZE_CHECK_INTERVAL: Duration = Duration::from_millis(500);

/// A command run with `runsite run` exited with this non-zero code; the CLI
/// exits with it too, so scripts see the command's own result.
#[derive(Debug)]
pub struct RemoteExit(pub i32);

impl fmt::Display for RemoteExit {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "the command exited with code {}", self.0)
    }
}

impl std::error::Error for RemoteExit {}

/// An interactive shell in a running instance of the service.
pub async fn interactive(client: &ApiClient, service: Option<&str>) -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        bail!("`runsite shell` needs an interactive terminal; use `runsite run -- <command>` in scripts");
    }
    let service_id = client.resolve_service_id(service).await?;
    let mut terminal_size = crossterm::terminal::size().ok();
    let (mut input, mut output) = client.open_shell(service_id, terminal_size).await?;

    let _raw_mode = RawMode::enable()?;
    let mut keystrokes = read_stdin_in_background();
    let mut pending_bytes = Vec::new();
    let mut resize_check = tokio::time::interval(RESIZE_CHECK_INTERVAL);
    let mut stdout = io::stdout();
    loop {
        tokio::select! {
            event = output.next_event() => match event? {
                Some(ShellEvent::Output(data) | ShellEvent::ErrorOutput(data)) => {
                    stdout.write_all(data.as_bytes())?;
                    stdout.flush()?;
                }
                Some(ShellEvent::Exited(_)) | None => return Ok(()),
            },
            Some(bytes) = keystrokes.recv() => {
                pending_bytes.extend_from_slice(&bytes);
                let text = take_complete_utf8(&mut pending_bytes);
                if !text.is_empty() {
                    input.send_input(&text).await?;
                }
            }
            _ = resize_check.tick() => {
                let current_size = crossterm::terminal::size().ok();
                if current_size != terminal_size {
                    if let Some((columns, rows)) = current_size {
                        input.resize(columns, rows).await?;
                    }
                    terminal_size = current_size;
                }
            }
        }
    }
}

/// Run one command in a running instance; its stdout and stderr go to ours.
pub async fn run(client: &ApiClient, service: Option<&str>, command: &[String]) -> Result<()> {
    let service_id = client.resolve_service_id(service).await?;
    let (_input, mut output) = client.run_in_service(service_id, command).await?;
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();
    while let Some(event) = output.next_event().await? {
        match event {
            ShellEvent::Output(data) => {
                stdout.write_all(data.as_bytes())?;
                stdout.flush()?;
            }
            ShellEvent::ErrorOutput(data) => {
                stderr.write_all(data.as_bytes())?;
                stderr.flush()?;
            }
            ShellEvent::Exited(Some(0) | None) => return Ok(()),
            ShellEvent::Exited(Some(code)) => return Err(RemoteExit(code).into()),
        }
    }
    bail!("the connection closed before the command finished")
}

/// Raw mode for as long as the shell runs: keys, Ctrl+C included, go to the
/// remote shell instead of being handled here.
struct RawMode;

impl RawMode {
    fn enable() -> Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Stdin read on its own thread, as tokio advises for interactive input. The
/// thread ends at end of input, or with the process.
fn read_stdin_in_background() -> mpsc::Receiver<Vec<u8>> {
    let (sender, receiver) = mpsc::channel(64);
    std::thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut buffer = [0u8; 1024];
        loop {
            match stdin.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    if sender.blocking_send(buffer[..count].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    receiver
}

/// The text in `bytes` up to a character split across reads, which stays for
/// the next read. Invalid bytes become U+FFFD.
fn take_complete_utf8(bytes: &mut Vec<u8>) -> String {
    let complete_length = match std::str::from_utf8(bytes) {
        Ok(_) => bytes.len(),
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        Err(_) => bytes.len(),
    };
    let complete: Vec<u8> = bytes.drain(..complete_length).collect();
    String::from_utf8_lossy(&complete).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_split_across_reads_waits_for_its_end() {
        let euro = "€".as_bytes();
        let mut pending = vec![b'a', euro[0], euro[1]];

        assert_eq!(take_complete_utf8(&mut pending), "a");
        assert_eq!(pending, &euro[..2]);

        pending.push(euro[2]);
        assert_eq!(take_complete_utf8(&mut pending), "€");
        assert!(pending.is_empty());
    }

    #[test]
    fn invalid_bytes_do_not_block_the_input() {
        let mut pending = vec![0xff, b'x'];
        assert_eq!(take_complete_utf8(&mut pending), "\u{fffd}x");
        assert!(pending.is_empty());
    }

    #[test]
    fn a_remote_exit_names_its_code() {
        assert_eq!(RemoteExit(3).to_string(), "the command exited with code 3");
    }
}
