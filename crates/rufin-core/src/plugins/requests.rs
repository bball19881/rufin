//! Requests Rufin makes for a plugin. This is the one place a plugin's network goes through:
//! private mode stops it here, and it reaches only the sites its manifest names. Every hop a
//! request is redirected to is checked again, and a name reaches only the public internet,
//! unless it is a server the person entered, so a site a plugin names cannot lead it into the
//! person's own network. Its plain connections (`sockets.rs`) resolve names the same way, and
//! what the player, the cast relay and downloads fetch of an address it gives goes through
//! `proxy.rs`, which holds each request to the same.

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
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

/// Whether an address is on the public internet: not this device, the person's own network or
/// a link of it, and not an address that names none.
fn public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let [first, second, ..] = address.octets();
            !(address.is_loopback()
                || address.is_private()
                || address.is_link_local()
                || address.is_unspecified()
                || address.is_broadcast()
                || address.is_multicast()
                || first == 0
                // Shared address space, as a carrier's network uses.
                || (first == 100 && (64..128).contains(&second)))
        }
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(mapped) => public(IpAddr::V4(mapped)),
            None => {
                let first = address.segments()[0];
                !(address.is_loopback()
                    || address.is_unspecified()
                    || address.is_multicast()
                    // Unique local and link-local addresses.
                    || (first & 0xfe00) == 0xfc00
                    || (first & 0xffc0) == 0xfe80)
            }
        },
    }
}

/// What a plugin may reach: the sites its manifest names, or any site, and the servers the
/// person entered.
#[derive(Clone)]
pub(super) struct Reach {
    access: Arc<Access>,
    own_servers: Arc<Vec<String>>,
}

impl Reach {
    /// Whether the plugin may ask this address, by its scheme and name.
    pub(super) fn names(&self, url: &url::Url, schemes: &[&str]) -> bool {
        reaches_at(&self.access, &self.own_servers, url, schemes)
    }

    fn own(&self, host: &str) -> bool {
        (self.own_servers.iter()).any(|server| server.eq_ignore_ascii_case(host))
    }

    /// The addresses `host` resolves to that the plugin may connect to on `port`: any of a
    /// server the person entered, and only public ones of any other name.
    pub(super) async fn addresses(&self, host: &str, port: u16) -> Result<Vec<SocketAddr>, String> {
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let found: Vec<SocketAddr> = tokio::net::lookup_host((host, port))
            .await
            .map_err(crate::string_error)?
            .collect();
        let own = self.own(host);
        let reachable: Vec<SocketAddr> = (found.into_iter())
            .filter(|address| own || public(address.ip()))
            .collect();
        if reachable.is_empty() {
            return Err(format!("this plugin may not reach {host} on this network"));
        }
        Ok(reachable)
    }
}

/// Names resolve to the addresses the plugin may connect to.
struct Resolver(Reach);

impl reqwest::dns::Resolve for Resolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let reach = self.0.clone();
        Box::pin(async move {
            let addresses = reach.addresses(name.as_str(), 0).await?;
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Follows a redirect only to an address the plugin may ask itself.
fn redirects(reach: Reach) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("it was redirected too many times");
        }
        if reach.names(attempt.url(), &["http", "https"]) {
            return attempt.follow();
        }
        let host = attempt.url().host_str().unwrap_or_default().to_owned();
        attempt.error(format!("this plugin may not reach {host}"))
    })
}

/// One plugin's requests: what it may reach, and the client that asks.
#[derive(Clone)]
pub(super) struct Requests {
    reach: Reach,
    client: reqwest::Client,
    settings: SettingsFile,
}

impl Requests {
    pub(super) fn new(
        access: Access,
        own_servers: Vec<String>,
        settings: SettingsFile,
    ) -> Result<Self, String> {
        let reach = Reach {
            access: Arc::new(access),
            own_servers: Arc::new(own_servers),
        };
        let client = reqwest::Client::builder()
            .user_agent(concat!("Rufin/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .redirect(redirects(reach.clone()))
            .dns_resolver(Arc::new(Resolver(reach.clone())))
            .build()
            .map_err(crate::string_error)?;
        Ok(Self {
            reach,
            client,
            settings,
        })
    }

    /// What the plugin may reach.
    pub(super) fn reach(&self) -> &Reach {
        &self.reach
    }

    /// A proxy that holds what the player, the cast relay and downloads fetch of an address
    /// the plugin gave to what the plugin may reach, running while it is kept.
    pub(super) async fn proxy(&self) -> Result<Arc<super::proxy::Proxy>, String> {
        super::proxy::Proxy::start(self.reach.clone()).await
    }

    /// The client its requests go out on.
    pub(super) fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// Whether the plugin may reach an address now: going online is allowed, and its access list
    /// or a server the person entered names the site.
    pub(super) fn allowed(&self, url: &url::Url) -> Result<(), String> {
        self.allowed_at(url, &["http", "https"])
    }

    /// The same for an address of one of `schemes`.
    pub(super) fn allowed_at(&self, url: &url::Url, schemes: &[&str]) -> Result<(), String> {
        if let Some(reason) = self.settings.load().ui.blocked_online() {
            return Err(reason);
        }
        if !self.reach.names(url, schemes) {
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

/// What went wrong, with its causes, such as why a redirect or a name was refused; without the
/// address, which may hold a key.
fn short(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut cause = std::error::Error::source(&error);
    while let Some(next) = cause {
        let said = next.to_string();
        if !text.contains(&said) {
            text = format!("{text}: {said}");
        }
        cause = next.source();
    }
    text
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

    #[test]
    fn only_public_addresses_count_as_the_internet() {
        let public = |address: &str| public(address.parse().unwrap());
        assert!(public("93.184.216.34"));
        assert!(public("2606:2800:220:1:248:1893:25c8:1946"));
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.20",
            "169.254.1.1",
            "0.0.0.0",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.20",
        ] {
            assert!(!public(private), "{private}");
        }
    }

    /// A server on this device: each connection gets `answer`, and what it was asked is sent on.
    async fn serve(answer: &'static str) -> (u16, tokio::sync::mpsc::UnboundedReceiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (asked, heard) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut connection, _)) = listener.accept().await {
                let mut read = vec![0; 4096];
                let length = connection.read(&mut read).await.unwrap_or_default();
                let _ = asked.send(String::from_utf8_lossy(&read[..length]).into_owned());
                let _ = connection.write_all(answer.as_bytes()).await;
            }
        });
        (port, heard)
    }

    const FINE: &str = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";

    fn requests(access: Access, own: &[&str]) -> (tempfile::TempDir, Requests) {
        let directory = tempfile::tempdir().unwrap();
        let settings = SettingsFile::memory_at(directory.path().to_owned());
        let own = own.iter().map(|server| (*server).to_owned()).collect();
        (directory, Requests::new(access, own, settings).unwrap())
    }

    async fn status(requests: &Requests, url: &str) -> Result<u64, String> {
        let answer = requests
            .request(serde_json::json!({ "url": url }), None)
            .await?;
        let Handed::Fields(fields) = answer else {
            panic!("an answer has fields")
        };
        let Handed::Value(status) = &fields[0].1 else {
            panic!("its status is a value")
        };
        Ok(status.as_u64().unwrap())
    }

    #[tokio::test]
    async fn a_redirect_reaches_only_what_the_plugin_may() {
        let (port, _) = serve(
            "HTTP/1.1 302 Found\r\nlocation: http://example.com/\r\ncontent-length: 0\r\n\r\n",
        )
        .await;
        let (_directory, requests) = requests(Access::default(), &["127.0.0.1"]);
        let refused = status(&requests, &format!("http://127.0.0.1:{port}/"))
            .await
            .unwrap_err();
        assert!(refused.contains("example.com"), "{refused}");
    }

    #[tokio::test]
    async fn a_name_leads_into_the_network_only_for_a_server_the_person_entered() {
        let (port, _) = serve(FINE).await;
        let anywhere = Access {
            any_site: true,
            ..Access::default()
        };
        let (_directory, plugin) = requests(anywhere.clone(), &[]);
        let refused = status(&plugin, &format!("http://localhost:{port}/"))
            .await
            .unwrap_err();
        assert!(refused.contains("localhost"), "{refused}");

        let (_directory, entered) = requests(anywhere, &["localhost"]);
        assert_eq!(
            status(&entered, &format!("http://localhost:{port}/")).await,
            Ok(200)
        );
    }

    #[tokio::test]
    async fn the_proxy_holds_the_player_to_what_the_plugin_may_reach() {
        let (port, mut heard) = serve(FINE).await;
        let player = |proxy: &str| {
            reqwest::Client::builder()
                .proxy(reqwest::Proxy::all(proxy).unwrap())
                .build()
                .unwrap()
        };
        let anywhere = Access {
            any_site: true,
            ..Access::default()
        };
        let (_directory, plugin) = requests(anywhere.clone(), &[]);
        let proxy = plugin.proxy().await.unwrap();
        let answer = player(&proxy.url())
            .get(format!("http://localhost:{port}/secret"))
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), reqwest::StatusCode::FORBIDDEN);
        // A tunnel is refused the same way.
        let tunnel = player(&proxy.url())
            .get(format!("https://localhost:{port}/"))
            .send()
            .await;
        assert!(tunnel.is_err());
        assert!(heard.try_recv().is_err(), "the server was reached");

        let (_directory, entered) = requests(anywhere, &["localhost"]);
        let proxy = entered.proxy().await.unwrap();
        let answer = player(&proxy.url())
            .get(format!("http://localhost:{port}/song?id=1"))
            .send()
            .await
            .unwrap();
        assert_eq!(answer.text().await.unwrap(), "ok");
        let asked = heard.recv().await.unwrap();
        assert!(asked.starts_with("GET /song?id=1 HTTP/1.1\r\n"), "{asked}");
        assert!(asked.contains("Connection: close"), "{asked}");
    }
}
