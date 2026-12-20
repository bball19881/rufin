//! Connections a script keeps open: a WebSocket, or plain TCP to a server the plugin may
//! reach. A message or what was read crosses as a string.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use plugins::{Calls, Handed};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufStream};
use tokio_websockets::{ClientBuilder, Message, WebSocketStream};

use super::requests::Requests;
use super::{Plugin, calls::given};
use crate::string_error;

pub(super) enum Socket {
    Web(Box<WebSocketStream<reqwest::Upgraded>>),
    Plain(BufStream<tokio::net::TcpStream>),
}

/// A plugin's open connections, by the number `open` answered.
pub(super) type Sockets = tokio::sync::Mutex<HashMap<u64, Arc<tokio::sync::Mutex<Socket>>>>;

async fn open(requests: &Requests, argument: &Value) -> Result<Socket, String> {
    let address = argument["url"].as_str().ok_or("it takes a url")?;
    let url = url::Url::parse(address).map_err(string_error)?;
    requests.allowed_at(&url, &["ws", "wss", "tcp"])?;
    if url.scheme() == "tcp" {
        let (host, port) = (url.host_str().zip(url.port())).ok_or("tcp takes a host and a port")?;
        let addresses = requests.reach().addresses(host, port).await?;
        let stream = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::net::TcpStream::connect(&addresses[..]),
        )
        .await
        .map_err(|_| "the server did not answer".to_owned())?
        .map_err(string_error)?;
        return Ok(Socket::Plain(BufStream::new(stream)));
    }
    let short = |error: reqwest::Error| error.without_url().to_string();
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(string_error)?;
    // The handshake is an ordinary request that the server answers by switching.
    let mut http = url.clone();
    let scheme = if url.scheme() == "wss" {
        "https"
    } else {
        "http"
    };
    http.set_scheme(scheme)
        .map_err(|()| "the url is no address".to_owned())?;
    let mut asking = reqwest::Client::builder()
        .http1_only()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(short)?
        .get(http)
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header(
            "Sec-WebSocket-Key",
            base64::engine::general_purpose::STANDARD.encode(random),
        );
    for (name, value) in argument["headers"].as_object().into_iter().flatten() {
        asking = asking.header(name, value.as_str().unwrap_or_default());
    }
    let answer = asking.send().await.map_err(short)?;
    if answer.status() != reqwest::StatusCode::SWITCHING_PROTOCOLS {
        return Err(format!("the server answered {}", answer.status()));
    }
    let upgraded = answer.upgrade().await.map_err(short)?;
    Ok(Socket::Web(Box::new(
        ClientBuilder::new().take_over(upgraded),
    )))
}

/// What comes next: a message of a WebSocket, a line of a plain connection when `line` is
/// set, else what it has to read. None once the other side closed.
async fn receive(socket: &mut Socket, line: bool) -> Result<Option<Vec<u8>>, String> {
    match socket {
        Socket::Web(socket) => loop {
            let Some(message) = socket.next().await else {
                return Ok(None);
            };
            let message = message.map_err(string_error)?;
            if message.is_close() {
                return Ok(None);
            }
            // Pings are answered by the socket itself.
            if message.is_text() || message.is_binary() {
                return Ok(Some(message.into_payload().to_vec()));
            }
        },
        Socket::Plain(stream) if line => {
            let mut read = Vec::new();
            let count = stream
                .read_until(b'\n', &mut read)
                .await
                .map_err(string_error)?;
            Ok((count > 0).then_some(read))
        }
        Socket::Plain(stream) => {
            let mut read = vec![0; 64 * 1024];
            let count = stream.read(&mut read).await.map_err(string_error)?;
            read.truncate(count);
            Ok((count > 0).then_some(read))
        }
    }
}

/// `rufin.socket.open({ url, headers })`, which answers the connection's number, with a
/// `ws://`, `wss://` or `tcp://host:port` address; `send({ id, text })` or `send({ id },
/// bytes)`; `receive({ id, timeout, line })`, which answers a string, nil once the other
/// side closed and false when `timeout` seconds passed; `close(id)`.
pub(super) fn add(calls: &mut Calls, plugin: &Arc<Plugin>, requests: &Arc<Requests>) {
    async fn held(plugin: &Plugin, id: &Value) -> Result<Arc<tokio::sync::Mutex<Socket>>, String> {
        let id = id.as_u64().ok_or("a connection is named by its number")?;
        (plugin.sockets.lock().await.get(&id).cloned()).ok_or_else(|| "it is closed".to_owned())
    }
    let (weak, asking) = (Arc::downgrade(plugin), Arc::clone(requests));
    calls.add("socket", "open", move |argument| {
        let (plugin, requests) = (weak.upgrade(), Arc::clone(&asking));
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let socket = open(&requests, &argument).await?;
            let id = plugin
                .next_job
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            (plugin.sockets.lock().await).insert(id, Arc::new(tokio::sync::Mutex::new(socket)));
            Ok(json!(id))
        }
    });
    let weak = Arc::downgrade(plugin);
    calls.add_bytes("socket", "send", move |argument, bytes| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let socket = held(&plugin, &argument["id"]).await?;
            let mut socket = socket.lock().await;
            match &mut *socket {
                Socket::Web(socket) => {
                    let message = match (argument["text"].as_str(), bytes) {
                        (Some(text), _) => Message::text(text.to_owned()),
                        (None, Some(bytes)) => Message::binary(bytes),
                        (None, None) => return Err("it takes text or bytes".into()),
                    };
                    socket.send(message).await.map_err(string_error)?;
                }
                Socket::Plain(stream) => {
                    let bytes = given(&argument["text"], bytes)?;
                    stream.write_all(&bytes).await.map_err(string_error)?;
                    stream.flush().await.map_err(string_error)?;
                }
            }
            Ok(Handed::Value(Value::Null))
        }
    });
    let weak = Arc::downgrade(plugin);
    calls.add_bytes("socket", "receive", move |argument, _| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let socket = held(&plugin, &argument["id"]).await?;
            let mut socket = socket.lock().await;
            let line = argument["line"].as_bool().unwrap_or(false);
            let read = receive(&mut socket, line);
            let read = match argument["timeout"]
                .as_f64()
                .filter(|seconds| *seconds > 0.0)
            {
                Some(seconds) => {
                    match tokio::time::timeout(Duration::from_secs_f64(seconds), read).await {
                        Ok(read) => read?,
                        Err(_) => return Ok(Handed::Value(Value::Bool(false))),
                    }
                }
                None => read.await?,
            };
            Ok(read.map_or(Handed::Value(Value::Null), Handed::Bytes))
        }
    });
    let weak = Arc::downgrade(plugin);
    calls.add("socket", "close", move |argument| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let id = argument
                .as_u64()
                .ok_or("a connection is named by its number")?;
            // Dropping it closes it.
            plugin.sockets.lock().await.remove(&id);
            Ok(Value::Null)
        }
    });
}
