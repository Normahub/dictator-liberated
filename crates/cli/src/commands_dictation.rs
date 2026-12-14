#[cfg(any(unix, test))]
use std::path::PathBuf;
use std::time::Duration;

use dictator_liberated_core::config::StorageRoots;
use dictator_liberated_core::{CoreError, CoreResult};
#[cfg(unix)]
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const DICTATION_IPC_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_DICTATION_IPC_RESPONSE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictationSubcommand {
    Toggle,
    Start,
    Stop,
    Status,
}

impl DictationSubcommand {
    #[allow(dead_code)]
    #[must_use]
    pub const fn as_action(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Status => "status",
        }
    }
}

pub fn parse_dictation_subcommand(args: &[String]) -> CoreResult<DictationSubcommand> {
    let Some(first) = args.first().map(|s| s.trim().to_ascii_lowercase()) else {
        return Ok(DictationSubcommand::Toggle);
    };
    match first.as_str() {
        "toggle" => Ok(DictationSubcommand::Toggle),
        "start" => Ok(DictationSubcommand::Start),
        "stop" => Ok(DictationSubcommand::Stop),
        "status" => Ok(DictationSubcommand::Status),
        other => Err(CoreError::InvalidInput(format!(
            "unknown dictation subcommand '{other}' (expected toggle|start|stop|status)"
        ))),
    }
}

#[cfg(any(unix, test))]
#[must_use]
pub fn dictation_control_socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        let p = PathBuf::from(dir);
        if !p.as_os_str().is_empty() {
            return p.join("dictator-liberated-dictation.sock");
        }
    }
    std::env::temp_dir().join("dictator-liberated-dictation.sock")
}

async fn send_dictation_http_request<S>(stream: &mut S, sub: DictationSubcommand) -> CoreResult<String>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (method, path) = match sub {
        DictationSubcommand::Toggle => ("POST", "/v1/dictation/toggle"),
        DictationSubcommand::Start => ("POST", "/v1/dictation/start"),
        DictationSubcommand::Stop => ("POST", "/v1/dictation/stop"),
        DictationSubcommand::Status => ("GET", "/v1/dictation/status"),
    };
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    tokio::time::timeout(DICTATION_IPC_TIMEOUT, async {
        stream
            .write_all(req.as_bytes())
            .await
            .map_err(CoreError::Io)?;
        stream.flush().await.map_err(CoreError::Io)?;
        let mut raw = Vec::new();
        stream
            .take(MAX_DICTATION_IPC_RESPONSE_BYTES)
            .read_to_end(&mut raw)
            .await
            .map_err(CoreError::Io)?;
        Ok::<Vec<u8>, CoreError>(raw)
    })
    .await
    .map_err(|_| CoreError::Timeout("dictation IPC request timed out".into()))?
    .and_then(|raw| {
        let text = String::from_utf8_lossy(&raw);
        let body = text
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.trim())
            .unwrap_or_else(|| text.trim());
        if let Some(status_line) = text.lines().next() {
            if !status_line.contains(" 200 ") {
                return Err(CoreError::InvalidInput(format!(
                    "dictation IPC returned {status_line}: {body}"
                )));
            }
        }
        Ok(body.to_string())
    })
}

pub async fn run_dictation_subcommand(
    roots: &StorageRoots,
    sub: DictationSubcommand,
) -> CoreResult<String> {
    #[cfg(unix)]
    {
        let dict_sock = dictation_control_socket_path();
        if sub != DictationSubcommand::Status && dict_sock.exists() {
            if let Ok(Ok(stream)) = tokio::time::timeout(
                DICTATION_IPC_TIMEOUT,
                tokio::net::UnixStream::connect(&dict_sock),
            )
            .await
            {
                let (reader, mut writer) = stream.into_split();
                let cmd = format!("{}\n", sub.as_action());
                let res = tokio::time::timeout(DICTATION_IPC_TIMEOUT, async {
                    writer
                        .write_all(cmd.as_bytes())
                        .await
                        .map_err(CoreError::Io)?;
                    writer.flush().await.map_err(CoreError::Io)?;
                    let _ = writer.shutdown().await;
                    let mut line = String::new();
                    let mut buf_reader = BufReader::new(reader.take(MAX_DICTATION_IPC_RESPONSE_BYTES));
                    let _ = buf_reader.read_line(&mut line).await;
                    Ok::<String, CoreError>(line)
                })
                .await
                .map_err(|_| CoreError::Timeout("dictation control socket read timed out".into()))??;
                let trimmed = res.trim();
                if !trimmed.is_empty() {
                    return Ok(trimmed.to_string());
                }
                return Ok(format!(
                    "{{\"ok\":true,\"action\":\"{}\"}}",
                    sub.as_action()
                ));
            }
        }

        let ipc_sock = roots.ipc_socket_path();
        if ipc_sock.exists() {
            let mut stream = tokio::time::timeout(
                DICTATION_IPC_TIMEOUT,
                tokio::net::UnixStream::connect(&ipc_sock),
            )
            .await
            .map_err(|_| CoreError::Timeout("dictation IPC connect timed out".into()))?
            .map_err(CoreError::Io)?;
            return send_dictation_http_request(&mut stream, sub).await;
        }
    }

    #[cfg(target_os = "windows")]
    {
        use tokio::net::windows::named_pipe::ClientOptions;

        const ERROR_PIPE_BUSY: i32 = 231;
        let _ = roots;
        let pipe_name = r"\\.\pipe\dictator-liberated-control";
        let deadline = tokio::time::Instant::now() + DICTATION_IPC_TIMEOUT;
        let mut stream = loop {
            match ClientOptions::new().open(pipe_name) {
                Ok(client) => break client,
                Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(CoreError::Timeout(
                            "timed out waiting for Dictator named pipe".into(),
                        ));
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                    ) =>
                {
                    return Err(CoreError::InvalidInput(
                        "Dictator desktop app is not running (control pipe not found)".into(),
                    ));
                }
                Err(err) => return Err(CoreError::Io(err)),
            }
        };
        return send_dictation_http_request(&mut stream, sub).await;
    }

    #[cfg(not(target_os = "windows"))]
    {
        #[cfg(not(unix))]
        let _ = roots;

        Err(CoreError::InvalidInput(
            "Dictator desktop app is not running (dictation control socket not found)".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dictation_subcommands() {
        assert_eq!(
            parse_dictation_subcommand(&[]).unwrap(),
            DictationSubcommand::Toggle
        );
        assert_eq!(
            parse_dictation_subcommand(&["toggle".into()]).unwrap(),
            DictationSubcommand::Toggle
        );
        assert_eq!(
            parse_dictation_subcommand(&["start".into()]).unwrap(),
            DictationSubcommand::Start
        );
        assert_eq!(
            parse_dictation_subcommand(&["stop".into()]).unwrap(),
            DictationSubcommand::Stop
        );
        assert_eq!(
            parse_dictation_subcommand(&["status".into()]).unwrap(),
            DictationSubcommand::Status
        );
        assert!(parse_dictation_subcommand(&["invalid".into()]).is_err());
    }
}
