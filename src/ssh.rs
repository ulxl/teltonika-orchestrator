use std::sync::Arc;
use std::time::Duration;

use crate::identity::{Gate, LoginError};

pub struct SshClientHandler {
    gate: Arc<Gate>,
}

impl russh::client::Handler for SshClientHandler {
    type Error = russh::Error;

    async fn check_server_key(&mut self, shown: &russh::keys::PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let fingerprint = shown.public_key().fingerprint(russh::keys::HashAlg::Sha256).to_string();
        Ok(self.gate.accept(fingerprint, true))
    }
}

/// The library defaults plus SHA-1 MACs, which old firmware may still need.
fn algorithms() -> russh::Preferred {
    let mut preferred = russh::Preferred::default();
    preferred.mac.to_mut().extend([russh::mac::HMAC_SHA1_ETM, russh::mac::HMAC_SHA1]);
    preferred
}

pub type SshHandle = russh::client::Handle<SshClientHandler>;
type SshChannel = russh::Channel<russh::client::Msg>;

#[derive(Debug, Default)]
pub struct SshOutput {
    /// `None` when the connection ended before the command reported a status.
    pub exit_code: Option<u32>,
    pub stdout: String,
    pub stderr: String,
}

impl SshOutput {
    fn describe_failure(&self) -> String {
        let text = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        let last_line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        match self.exit_code {
            Some(code) => format!("exit code {} {}", code, last_line).trim().to_string(),
            None => format!("connection closed before the command finished {}", last_line).trim().to_string(),
        }
    }

    pub fn into_success(self) -> Result<String, String> {
        if self.exit_code == Some(0) {
            Ok(self.stdout)
        } else {
            Err(self.describe_failure())
        }
    }
}

/// Connects and logs in with the first accepted user name.
pub async fn connect(host: &str, port: u16, users: &[&str], password: &str) -> Result<SshHandle, LoginError> {
    let mut config = russh::client::Config::default();
    config.inactivity_timeout = Some(Duration::from_secs(180));
    config.preferred = algorithms();
    let config = Arc::new(config);
    let gate = Gate::ssh(host, port);
    let no_answer = |e: String| LoginError::NoAnswer(format!("SSH port {}: {}", port, e));
    let handler = SshClientHandler { gate: gate.clone() };
    let mut handle = match tokio::time::timeout(Duration::from_secs(12), russh::client::connect(config, (host, port), handler)).await {
        Ok(Ok(handle)) => handle,
        Ok(Err(russh::Error::UnknownKey)) => return Err(gate.refusal()),
        Ok(Err(e)) => return Err(no_answer(e.to_string())),
        Err(_) => return Err(no_answer("timed out".to_string())),
    };

    for (i, user) in users.iter().enumerate() {
        match tokio::time::timeout(Duration::from_secs(12), handle.authenticate_password(*user, password)).await {
            Ok(Ok(result)) if result.success() => {
                gate.remember().map_err(LoginError::Unsupported)?;
                return Ok(handle);
            }
            Ok(Ok(_)) => {}
            // Some servers hang up after a wrong password.
            Ok(Err(_)) if i > 0 => break,
            Ok(Err(e)) => return Err(no_answer(e.to_string())),
            Err(_) => return Err(no_answer("login timed out".to_string())),
        }
    }
    Err(LoginError::Rejected)
}

pub async fn open_exec(handle: &SshHandle, command: &str) -> Result<SshChannel, String> {
    let open = async {
        let channel = handle.channel_open_session().await?;
        channel.exec(true, command).await?;
        Ok::<_, russh::Error>(channel)
    };
    tokio::time::timeout(Duration::from_secs(15), open)
        .await
        .map_err(|_| "SSH channel timed out".to_string())?
        .map_err(|e| format!("SSH channel error: {}", e))
}

/// Reads until the channel closes, so the exit status is never missed.
pub async fn collect(channel: &mut SshChannel, limit: Duration) -> Result<SshOutput, String> {
    let read = async {
        let mut code = None;
        let mut out = Vec::new();
        let mut err = Vec::new();
        while let Some(msg) = channel.wait().await {
            match msg {
                russh::ChannelMsg::Data { data } => out.extend_from_slice(&data),
                russh::ChannelMsg::ExtendedData { data, .. } => err.extend_from_slice(&data),
                russh::ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
                russh::ChannelMsg::Failure => return Err("Remote system refused the command".to_string()),
                russh::ChannelMsg::Close => break,
                _ => {}
            }
        }
        Ok(SshOutput {
            exit_code: code,
            stdout: String::from_utf8_lossy(&out).to_string(),
            stderr: String::from_utf8_lossy(&err).to_string(),
        })
    };
    tokio::time::timeout(limit, read)
        .await
        .map_err(|_| format!("SSH command timed out after {}s", limit.as_secs()))?
}

pub async fn exec(handle: &SshHandle, command: &str, limit: Duration) -> Result<SshOutput, String> {
    let mut channel = open_exec(handle, command).await?;
    collect(&mut channel, limit).await
}

/// Streams `data` into `remote_path`. `progress` gets the bytes sent and returns false to cancel.
pub async fn upload(
    handle: &SshHandle,
    remote_path: &str,
    data: &[u8],
    mut progress: impl FnMut(usize) -> bool,
) -> Result<(), String> {
    let mut channel = open_exec(handle, &format!("cat > {}", remote_path)).await?;
    let mut sent = 0;
    for chunk in data.chunks(64 * 1024) {
        if !progress(sent) {
            return Err("Cancelled by user".to_string());
        }
        tokio::time::timeout(Duration::from_secs(60), channel.data(chunk))
            .await
            .map_err(|_| "Upload stalled for 60s".to_string())?
            .map_err(|e| format!("Upload write error: {}", e))?;
        sent += chunk.len();
    }
    progress(sent);
    channel.eof().await.map_err(|e| format!("Upload write error: {}", e))?;
    collect(&mut channel, Duration::from_secs(120))
        .await?
        .into_success()
        .map_err(|e| format!("Upload failed: {}", e))?;

    let size = exec(handle, &format!("wc -c < {}", remote_path), Duration::from_secs(30))
        .await?
        .into_success()?;
    if size.trim() != data.len().to_string() {
        return Err(format!("Upload incomplete: {} of {} bytes", size.trim(), data.len()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use russh::keys::Algorithm;

    #[test]
    fn old_firmware_can_still_connect() {
        let offered = super::algorithms();
        assert!(offered.kex.contains(&russh::kex::CURVE25519) && offered.kex.contains(&russh::kex::DH_G14_SHA256));
        assert!(offered.cipher.contains(&russh::cipher::AES_128_CTR) && offered.cipher.contains(&russh::cipher::AES_256_CTR));
        assert!(offered.mac.contains(&russh::mac::HMAC_SHA256) && offered.mac.contains(&russh::mac::HMAC_SHA1));
        assert!(offered.key.contains(&Algorithm::Rsa { hash: None }) && offered.key.contains(&Algorithm::Ed25519));
    }
}
