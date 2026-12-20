//! HTTP client for the Lockstep server API (docs/protocol.md).
use std::io::{BufRead, BufReader};
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::tls::{Certificate, RootCerts, TlsConfig};
use ureq::Agent;

const MAX_BODY: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFile {
    pub name: String,
    pub sha256: Option<String>,
    pub size: u64,
    pub deleted: bool,
    pub created_at: i64,
    pub modified_at: i64,
    pub modified_by: String,
    pub version_id: i64,
    pub version_count: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub id: i64,
    #[allow(dead_code)]
    pub sha256: Option<String>,
    pub size: u64,
    pub deleted: bool,
    pub created_at: i64,
    pub device_name: String,
}

#[derive(Debug)]
pub enum ApiError {
    /// Token missing/revoked or wrong password.
    Unauthorized(String),
    /// Precondition failed; the server's current head is attached.
    Conflict,
    /// Content rejected (validation, hash mismatch).
    Rejected(String),
    NotFound,
    /// Connection problems, timeouts, unexpected status codes.
    Network(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Unauthorized(m) => write!(f, "Not authorized: {m}"),
            ApiError::Conflict => write!(f, "Changed on the server in the meantime"),
            ApiError::Rejected(m) => write!(f, "Rejected by server: {m}"),
            ApiError::NotFound => write!(f, "Not found on the server"),
            ApiError::Network(m) => write!(f, "{m}"),
        }
    }
}
impl std::error::Error for ApiError {}

pub type ApiResult<T> = Result<T, ApiError>;

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn enc(name: &str) -> String {
    let mut out = String::new();
    for b in name.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Clone)]
pub struct Api {
    base: String,
    token: Option<String>,
    agent: Agent,
    stream_agent: Agent,
}

impl Api {
    pub fn new(server_url: &str, token: Option<String>, ca_cert: Option<&std::path::Path>) -> anyhow::Result<Self> {
        let roots = match ca_cert {
            Some(path) => {
                let pem = std::fs::read(path)?;
                let cert = Certificate::from_pem(&pem)?.to_owned();
                RootCerts::Specific(Arc::new(vec![cert]))
            }
            None => RootCerts::PlatformVerifier,
        };
        let tls = TlsConfig::builder().root_certs(roots).build();
        let build = |global: Option<Duration>, read: Option<Duration>| -> Agent {
            Agent::config_builder()
                .http_status_as_error(false)
                .tls_config(tls.clone())
                .user_agent(concat!("lockstep-linux/", env!("CARGO_PKG_VERSION")))
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_global(global)
                .timeout_per_read(read)
                .build()
                .into()
        };
        Ok(Api {
            base: server_url.trim_end_matches('/').to_string(),
            token,
            agent: build(Some(Duration::from_secs(120)), None),
            // Event stream: no overall limit, but the server pings every 25 s.
            stream_agent: build(None, Some(Duration::from_secs(70))),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/{}", self.base, path)
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.token.as_deref().unwrap_or(""))
    }

    fn check(resp: ureq::http::Response<ureq::Body>) -> ApiResult<ureq::http::Response<ureq::Body>> {
        let status = resp.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(resp);
        }
        let mut resp = resp;
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        let msg = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["message"].as_str().map(str::to_string))
            .unwrap_or_else(|| format!("HTTP {status}"));
        Err(match status {
            401 => ApiError::Unauthorized(msg),
            404 => ApiError::NotFound,
            409 => ApiError::Conflict,
            413 | 422 => ApiError::Rejected(msg),
            _ => ApiError::Network(format!("Server error: {msg}")),
        })
    }

    fn net(e: ureq::Error) -> ApiError {
        ApiError::Network(format!("Cannot reach server: {e}"))
    }

    fn json<T: for<'de> Deserialize<'de>>(resp: ureq::http::Response<ureq::Body>) -> ApiResult<T> {
        let mut resp = resp;
        resp.body_mut().read_json::<T>().map_err(|e| ApiError::Network(format!("Invalid server response: {e}")))
    }

    pub fn login(&self, password: &str, device_name: &str) -> ApiResult<String> {
        let resp = self
            .agent
            .post(&self.url("login"))
            .send_json(serde_json::json!({ "password": password, "deviceName": device_name }))
            .map_err(Self::net)?;
        let v: serde_json::Value = Self::json(Self::check(resp)?)?;
        v["token"].as_str().map(str::to_string).ok_or_else(|| ApiError::Network("No token in response".into()))
    }

    pub fn logout(&self) -> ApiResult<()> {
        let resp = self.agent.post(&self.url("logout")).header("Authorization", self.auth()).send_empty().map_err(Self::net)?;
        Self::check(resp).map(|_| ())
    }

    pub fn list(&self) -> ApiResult<Vec<RemoteFile>> {
        #[derive(Deserialize)]
        struct L {
            files: Vec<RemoteFile>,
        }
        let resp = self.agent.get(&self.url("files")).header("Authorization", self.auth()).call().map_err(Self::net)?;
        Ok(Self::json::<L>(Self::check(resp)?)?.files)
    }

    fn fetch_verified(&self, path: &str, expected: Option<&str>) -> ApiResult<Vec<u8>> {
        let resp = self.agent.get(&self.url(path)).header("Authorization", self.auth()).call().map_err(Self::net)?;
        let mut resp = Self::check(resp)?;
        let claimed = resp
            .headers()
            .get("x-content-sha256")
            .and_then(|v| v.to_str().ok())
            .map(str::to_lowercase)
            .ok_or_else(|| ApiError::Network("Server sent no content hash".into()))?;
        let data = resp.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(Self::net)?;
        let actual = sha256_hex(&data);
        if actual != claimed || expected.is_some_and(|e| e != actual) {
            return Err(ApiError::Network("Downloaded content does not match its hash (transfer corrupted)".into()));
        }
        Ok(data)
    }

    /// Downloads the head content and verifies it against the server's hash (and `expected`, if given).
    pub fn download(&self, name: &str, expected: Option<&str>) -> ApiResult<Vec<u8>> {
        self.fetch_verified(&format!("files/{}", enc(name)), expected)
    }


    /// Uploads `data`. `base = None` creates the file (`If-None-Match: *`).
    pub fn upload(&self, name: &str, data: &[u8], base: Option<&str>) -> ApiResult<RemoteFile> {
        let mut req = self
            .agent
            .put(&self.url(&format!("files/{}", enc(name))))
            .header("Authorization", self.auth())
            .header("Content-Type", "application/octet-stream")
            .header("X-Content-SHA256", sha256_hex(data));
        req = match base {
            Some(b) => req.header("If-Match", format!("\"{b}\"")),
            None => req.header("If-None-Match", "*"),
        };
        let resp = req.send(data).map_err(Self::net)?;
        Self::json(Self::check(resp)?)
    }

    pub fn delete(&self, name: &str, base: &str) -> ApiResult<()> {
        let resp = self
            .agent
            .delete(&self.url(&format!("files/{}", enc(name))))
            .header("Authorization", self.auth())
            .header("If-Match", format!("\"{base}\""))
            .call()
            .map_err(Self::net)?;
        Self::check(resp).map(|_| ())
    }

    pub fn versions(&self, name: &str) -> ApiResult<Vec<Version>> {
        #[derive(Deserialize)]
        struct L {
            versions: Vec<Version>,
        }
        let resp = self
            .agent
            .get(&self.url(&format!("files/{}/versions", enc(name))))
            .header("Authorization", self.auth())
            .call()
            .map_err(Self::net)?;
        Ok(Self::json::<L>(Self::check(resp)?)?.versions)
    }

    pub fn restore(&self, name: &str, id: i64) -> ApiResult<RemoteFile> {
        let resp = self
            .agent
            .post(&self.url(&format!("files/{}/versions/{id}/restore", enc(name))))
            .header("Authorization", self.auth())
            .send_empty()
            .map_err(Self::net)?;
        Self::json(Self::check(resp)?)
    }

    /// Blocks while connected to the event stream, calling `on_change` for every change event.
    /// Returns when the connection ends or `keep_going` returns false.
    pub fn listen(&self, mut on_change: impl FnMut(), keep_going: impl Fn() -> bool) -> ApiResult<()> {
        let resp = self
            .stream_agent
            .get(&self.url("events"))
            .header("Authorization", self.auth())
            .header("Accept", "text/event-stream")
            .call()
            .map_err(Self::net)?;
        let resp = Self::check(resp)?;
        let reader = BufReader::new(resp.into_body().into_reader());
        for line in reader.lines() {
            let line = line.map_err(|e| ApiError::Network(format!("Event stream closed: {e}")))?;
            if !keep_going() {
                return Ok(());
            }
            if line == "event: change" {
                on_change();
            }
        }
        Err(ApiError::Network("Event stream closed".into()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn encodes_names() {
        assert_eq!(super::enc("Pass words (1).kdbx"), "Pass%20words%20%281%29.kdbx");
        assert_eq!(super::enc("Ü"), "%C3%9C");
    }
}
