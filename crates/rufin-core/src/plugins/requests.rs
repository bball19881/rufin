//! Requests Rufin makes for a plugin. This is the one place a plugin's network goes through:
//! private mode stops it here, and it reaches only the sites its manifest names.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use plugins::Access;
use plugins::Handed;
use serde::Deserialize;

use super::Plugin;
use crate::settings::SettingsFile;

/// How long an answer is waited for when the script names no time.
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    url: String,
    #[serde(default)]
    method: Option<String>,
    /// Added to the address as its query.
    #[serde(default)]
    query: BTreeMap<String, String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    #[serde(default)]
    body: Option<String>,
    /// Seconds to wait for the answer. A request without it waits a quarter of a minute, and
    /// a fetch into a file for as long as it takes.
    #[serde(default)]
    timeout: Option<f64>,
}

/// Whether a plugin may ask this address: a site its manifest names, any site when it says
/// so, or a server the person entered, which may also be a bare address on their network.
/// The address is of one of `schemes`: a request's is `http` or `https`, a connection's `ws`,
/// `wss` or `tcp`.
fn reaches_at(access: &Access, own_servers: &[String], url: &url::Url, schemes: &[&str]) -> bool {
    if !schemes.contains(&url.scheme()) {
        return false;
    }
    let own = url.host_str().is_some_and(|host| {
        own_servers
            .iter()
            .any(|server| server.eq_ignore_ascii_case(host))
    });
    own || matches!(url.host(), Some(url::Host::Domain(name)) if access.any_site || access.reaches(name))
}

/// One plugin's requests: what it may reach, and the client that asks.
#[derive(Clone)]
pub(super) struct Requests {
    access: Arc<Access>,
    own_servers: Arc<Vec<String>>,
    client: reqwest::Client,
    settings: SettingsFile,
}

impl Requests {
    pub(super) fn new(
        access: Access,
        own_servers: Vec<String>,
        settings: SettingsFile,
    ) -> Result<Self, String> {
        let access = Arc::new(access);
        let own_servers = Arc::new(own_servers);
        let client = reqwest::Client::builder()
            .user_agent(concat!("Rufin/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(crate::string_error)?;
        Ok(Self {
            access,
            own_servers,
            client,
            settings,
        })
    }

    /// The client its requests go out on.
    pub(super) fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// Whether the plugin may reach an address now: private mode is off, and its access list
    /// or a server the person entered names the site.
    pub(super) fn allowed(&self, url: &url::Url) -> Result<(), String> {
        self.allowed_at(url, &["http", "https"])
    }

    /// The same for an address of one of `schemes`.
    pub(super) fn allowed_at(&self, url: &url::Url, schemes: &[&str]) -> Result<(), String> {
        if self.settings.load().ui.private() {
            return Err("Private mode is on".into());
        }
        if !reaches_at(&self.access, &self.own_servers, url, schemes) {
            return Err(format!(
                "this plugin may not reach {}",
                url.host_str().unwrap_or(url.as_str())
            ));
        }
        Ok(())
    }

    /// Sends a request the plugin may make. `wait` is how long its answer is waited for when
    /// the script names no time; none is for as long as it takes.
    async fn send(
        &self,
        request: Request,
        wait: Option<Duration>,
    ) -> Result<reqwest::Response, String> {
        self.send_with(request, None, wait).await
    }

    /// The same with bytes for its body, in place of the request's text.
    async fn send_with(
        &self,
        request: Request,
        bytes: Option<Vec<u8>>,
        wait: Option<Duration>,
    ) -> Result<reqwest::Response, String> {
        let mut url = url::Url::parse(&request.url).map_err(crate::string_error)?;
        if !request.query.is_empty() {
            url.query_pairs_mut().extend_pairs(&request.query);
        }
        self.allowed(&url)?;
        let method = match request.method.as_deref() {
            None => reqwest::Method::GET,
            Some(method) => reqwest::Method::from_bytes(method.to_ascii_uppercase().as_bytes())
                .map_err(crate::string_error)?,
        };
        let mut sending = self.client.request(method, url);
        let wait = request
            .timeout
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map(Duration::from_secs_f64)
            .or(wait);
        if let Some(wait) = wait {
            sending = sending.timeout(wait);
        }
        for (name, value) in &request.headers {
            sending = sending.header(name, value);
        }
        if let Some(body) = bytes {
            sending = sending.body(body);
        } else if let Some(body) = request.body {
            sending = sending.body(body);
        }
        sending.send().await.map_err(short)
    }

    /// Sends a request and answers `{ status, headers, body }`. Bytes given after the request
    /// are its body; the answer's body is its bytes as they came, which a Luau string holds
    /// whether or not they are text. Headers are by lowercase name.
    pub(super) async fn request(
        &self,
        argument: serde_json::Value,
        bytes: Option<Vec<u8>>,
    ) -> Result<Handed, String> {
        let request: Request = serde_json::from_value(argument).map_err(crate::string_error)?;
        let mut answer = self.send_with(request, bytes, Some(TIMEOUT)).await?;
        let (status, headers) = (answer.status().as_u16(), headers(&answer));
        let mut body = Vec::new();
        while let Some(chunk) = answer.chunk().await.map_err(short)? {
            body.extend_from_slice(&chunk);
        }
        Ok(Handed::Fields(vec![
            ("status", Handed::Value(status.into())),
            ("headers", Handed::Value(serde_json::json!(headers))),
            ("body", Handed::Bytes(body)),
        ]))
    }

    /// Fetches an address into a file the person picked or one in a folder they picked:
    /// `argument` is a request with `at`, the key of the setting, and for a folder `path`,
    /// the file inside it. With
    /// `chunk`, a count of bytes, the address is asked for that much at a time, one range
    /// after another, as a server that slows a long answer down is read. The file is written
    /// whole when every answer is a success, and not at all otherwise. Answers with the last
    /// status and headers and how many bytes were written.
    pub(super) async fn fetch(
        &self,
        plugin: &Arc<Plugin>,
        mut argument: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let mut taken = |name: &str| {
            argument
                .as_object_mut()
                .and_then(|fields| fields.remove(name))
        };
        let named = |value: Option<serde_json::Value>, name: &str| {
            value
                .and_then(|value| value.as_str().map(str::to_owned))
                .ok_or_else(|| format!("A fetch names its {name}"))
        };
        let at = named(taken("at"), "at")?;
        let path = (taken("path").as_ref().and_then(|path| path.as_str()))
            .unwrap_or_default()
            .to_owned();
        let chunk = taken("chunk")
            .and_then(|chunk| chunk.as_u64())
            .filter(|chunk| *chunk > 0);
        let request: Request = serde_json::from_value(argument).map_err(crate::string_error)?;
        let made = plugin.made()?;
        let mut file = tokio::fs::File::from_std(made.reopen().map_err(crate::string_error)?);
        let mut size = 0_u64;
        let (status, headers) = loop {
            let mut asked = request.clone();
            if let Some(chunk) = chunk {
                let range = format!("bytes={size}-{}", size + chunk - 1);
                asked.headers.insert("Range".into(), range);
            }
            let mut answer = self.send(asked, None).await?;
            let (status, headers) = (answer.status(), headers(&answer));
            if !status.is_success() {
                break (status, headers);
            }
            let before = size;
            while let Some(part) = answer.chunk().await.map_err(short)? {
                tokio::io::AsyncWriteExt::write_all(&mut file, &part)
                    .await
                    .map_err(crate::string_error)?;
                size += part.len() as u64;
            }
            // The whole of it, where the answer says so: `bytes 0-99/1234`.
            let whole = (headers.get("content-range"))
                .and_then(|range| range.rsplit('/').next())
                .and_then(|whole| whole.parse::<u64>().ok());
            let more = status == reqwest::StatusCode::PARTIAL_CONTENT
                && chunk.is_some_and(|chunk| size - before == chunk)
                && whole.is_none_or(|whole| size < whole);
            if !more {
                break (status, headers);
            }
        };
        tokio::io::AsyncWriteExt::flush(&mut file)
            .await
            .map_err(crate::string_error)?;
        drop(file);
        if status.is_success() {
            let plugin = Arc::clone(plugin);
            tokio::task::spawn_blocking(move || plugin.place(&at, &path, made.path()))
                .await
                .map_err(crate::string_error)??;
        } else {
            size = 0;
        }
        Ok(serde_json::json!({"status": status.as_u16(), "headers": headers, "size": size}))
    }
}

impl Requests {
    /// The bytes at an address the plugin may reach, as a picture it names is fetched; none
    /// where the address has nothing.
    pub(super) async fn download(&self, url: &str) -> Result<Option<Vec<u8>>, String> {
        let request: Request = serde_json::from_value(serde_json::json!({ "url": url }))
            .map_err(crate::string_error)?;
        let answer = self.send(request, Some(TIMEOUT)).await?;
        if answer.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let answer = answer.error_for_status().map_err(short)?;
        answer
            .bytes()
            .await
            .map(|bytes| Some(bytes.to_vec()))
            .map_err(short)
    }
}

fn short(error: reqwest::Error) -> String {
    error.without_url().to_string()
}

/// An answer's headers, by lowercase name.
fn headers(answer: &reqwest::Response) -> BTreeMap<String, String> {
    answer
        .headers()
        .iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reaches(access: &Access, own_servers: &[String], url: &url::Url) -> bool {
        reaches_at(access, own_servers, url, &["http", "https"])
    }

    #[test]
    fn a_plugin_reaches_only_the_sites_it_names() {
        let access = Access {
            internet: vec!["radio-browser.info".into()],
            any_site: false,
            ..Access::default()
        };
        let reached = |address: &str| reaches(&access, &[], &url::Url::parse(address).unwrap());
        assert!(reached(
            "https://all.api.radio-browser.info/json/stations/search?name=x"
        ));
        assert!(reached("http://radio-browser.info/"));
        assert!(!reached("https://example.org/"));
        assert!(!reached("https://192.168.1.20/"));
        assert!(!reached("file:///etc/passwd"));
        assert!(!reached("ftp://radio-browser.info/"));

        // A server the person entered is theirs to reach, by name or by bare address.
        let own = ["nas.home".to_owned(), "192.168.1.20".to_owned()];
        let reached = |address: &str| reaches(&access, &own, &url::Url::parse(address).unwrap());
        assert!(reached("http://192.168.1.20:4533/rest/ping"));
        assert!(reached("https://NAS.home/"));
        assert!(!reached("https://192.168.1.21/"));
        assert!(!reached("file:///etc/passwd"));

        // Any site is any name, never a bare address.
        let anywhere = Access {
            internet: Vec::new(),
            any_site: true,
            ..Access::default()
        };
        let reached = |address: &str| reaches(&anywhere, &[], &url::Url::parse(address).unwrap());
        assert!(reached("https://example.org/"));
        assert!(!reached("https://192.168.1.20/"));
    }
}
