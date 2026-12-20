//! The proxy a plugin's addresses are fetched through by the player, the cast relay and
//! downloads, which open them with their own HTTP clients: each request, every redirect and
//! every segment of a playlist is held to what the plugin may reach, as its own requests are
//! (`requests.rs`). An `https` address is tunnelled with `CONNECT`, so its bytes stay encrypted
//! between the player and the site.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use super::requests::Reach;

/// The longest request head read.
const HEAD_LIMIT: usize = 64 * 1024;

/// A proxy on this device for one plugin's addresses, listening while it is kept.
pub(crate) struct Proxy {
    address: SocketAddr,
    listening: tokio::task::AbortHandle,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.listening.abort();
    }
}

impl Proxy {
    pub(super) async fn start(reach: Reach) -> Result<Arc<Self>, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(crate::string_error)?;
        let address = listener.local_addr().map_err(crate::string_error)?;
        let listening = tokio::spawn(async move {
            loop {
                let Ok((client, _)) = listener.accept().await else {
                    continue;
                };
                let reach = reach.clone();
                tokio::spawn(async move {
                    if let Err(error) = serve(client, &reach).await {
                        tracing::debug!(%error, "a plugin's proxied request stopped");
                    }
                });
            }
        })
        .abort_handle();
        Ok(Arc::new(Self { address, listening }))
    }

    /// Its address, as a player's proxy setting takes it.
    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.address)
    }
}

/// Answers one connection: a `CONNECT host:port` tunnel, or a plain request for an absolute
/// `http://` address, each only to where the plugin may reach.
async fn serve(client: TcpStream, reach: &Reach) -> Result<(), String> {
    let mut client = BufReader::new(client);
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let read = client
            .read_until(b'\n', &mut head)
            .await
            .map_err(crate::string_error)?;
        if read == 0 {
            return Ok(());
        }
        if head.len() > HEAD_LIMIT {
            return refuse(
                client.get_mut(),
                "400 Bad Request",
                "The request is too long",
            )
            .await;
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let mut lines = head.split("\r\n");
    let mut asked = lines.next().unwrap_or_default().split(' ');
    let (method, target, version) = (
        asked.next().unwrap_or_default(),
        asked.next().unwrap_or_default(),
        asked.next().unwrap_or("HTTP/1.1"),
    );
    let tunnel = method.eq_ignore_ascii_case("CONNECT");
    let url = match tunnel {
        true => url::Url::parse(&format!("https://{target}/")),
        false => url::Url::parse(target),
    };
    let Ok(url) = url else {
        return refuse(
            client.get_mut(),
            "400 Bad Request",
            "The address does not read",
        )
        .await;
    };
    let schemes: &[&str] = if tunnel { &["https"] } else { &["http"] };
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return refuse(
            client.get_mut(),
            "400 Bad Request",
            "The address names no host",
        )
        .await;
    };
    if !reach.names(&url, schemes) {
        let why = format!("This plugin may not reach {host}");
        return refuse(client.get_mut(), "403 Forbidden", &why).await;
    }
    let addresses = match reach.addresses(host, port).await {
        Ok(addresses) => addresses,
        Err(why) => return refuse(client.get_mut(), "403 Forbidden", &why).await,
    };
    let connecting =
        tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(&addresses[..]));
    let mut upstream = match connecting.await {
        Ok(Ok(upstream)) => upstream,
        _ => {
            return refuse(
                client.get_mut(),
                "502 Bad Gateway",
                "The site did not answer",
            )
            .await;
        }
    };
    if tunnel {
        (client.get_mut())
            .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
            .await
            .map_err(crate::string_error)?;
    } else {
        // The request goes on as the site expects it, by path, and its connection ends with
        // the answer: a later request on it could be for another site.
        let mut sent = format!("{method} {}", &url[url::Position::BeforePath..]);
        sent.push_str(&format!(" {version}\r\n"));
        for line in lines.filter(|line| !line.is_empty()) {
            let name = line.split(':').next().unwrap_or_default().trim();
            let hop = [
                "connection",
                "keep-alive",
                "proxy-connection",
                "proxy-authorization",
            ]
            .iter()
            .any(|hop| name.eq_ignore_ascii_case(hop));
            if !hop {
                sent.push_str(line);
                sent.push_str("\r\n");
            }
        }
        sent.push_str("Connection: close\r\n\r\n");
        (upstream.write_all(sent.as_bytes()).await).map_err(crate::string_error)?;
    }
    // What the client sent past the head, such as a body, goes first.
    let early = client.buffer().to_vec();
    (upstream.write_all(&early).await).map_err(crate::string_error)?;
    let mut client = client.into_inner();
    tokio::io::copy_bidirectional(&mut client, &mut upstream)
        .await
        .map_err(crate::string_error)?;
    Ok(())
}

async fn refuse(client: &mut TcpStream, status: &str, why: &str) -> Result<(), String> {
    let answer = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{why}",
        why.len()
    );
    (client.write_all(answer.as_bytes()).await).map_err(crate::string_error)
}
