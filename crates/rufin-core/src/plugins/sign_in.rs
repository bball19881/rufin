//! Signing in to a plugin's service. The script runs the flow as one function and asks for
//! each step: a form to fill, the browser to open while it waits, a code to show, a browser
//! sign-in that comes back to Rufin. The client that started it shows each step as it comes.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use localization::tr;
use parking_lot::Mutex;
use plugins::Calls;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{oneshot, watch};

use super::{Plugin, PluginField, PluginOwner, PluginValue};
use crate::settings::{load_provider_secret, seal_credential};
use crate::string_error;

/// A plugin's account as its page shows it: who is signed in, and whether Sign out is offered.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginAccount {
    /// Who is signed in, in the plugin's words; empty when nobody is, or while it is asked.
    pub signed_in: String,
    pub sign_out: bool,
}

/// What is wrong with a field of a form.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginFieldError {
    pub key: String,
    pub text: String,
}

/// A value a client sends for a field of a form.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginFormValue {
    pub key: String,
    pub value: PluginValue,
}

/// What a sign-in shows now.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum PluginSignInStep {
    /// The script works: nothing to do but wait, or stop.
    Working,
    /// A form to fill and send with [`PluginSignIn::answer`]. `errors` say what was wrong
    /// with what was sent before.
    Form {
        title: String,
        text: String,
        fields: Vec<PluginField>,
        errors: Vec<PluginFieldError>,
    },
    /// The browser is opened at `url`, once, and the script waits for what happens there.
    Browser { url: String, text: String },
    /// A code to show, with where to type it, while the script waits.
    Code {
        code: String,
        url: String,
        text: String,
    },
    /// It ended: signed in, or why not.
    Done { error: Option<String> },
}

/// One sign-in as the client that started it follows it.
#[cfg_attr(feature = "bindings", derive(uniffi::Object))]
pub struct PluginSignIn {
    step: watch::Sender<PluginSignInStep>,
    seen: tokio::sync::Mutex<watch::Receiver<PluginSignInStep>>,
    /// Where the form that shows now sends its values; none once it was sent.
    form: Mutex<Option<oneshot::Sender<Option<Vec<(String, Value)>>>>>,
    stopped: AtomicBool,
    /// The address a browser sign-in comes back to, while one is awaited.
    returning: tokio::sync::Mutex<Option<tokio::net::TcpListener>>,
    /// What was typed in its forms, by field key: a form asked again, as after an error the
    /// script found, shows it again. A secret is not kept.
    typed: Mutex<BTreeMap<String, Value>>,
}

#[cfg_attr(feature = "bindings", uniffi::export)]
impl PluginSignIn {
    /// The step that shows next, once it differs from the one shown. After `Done` there is
    /// none: it answers `Done` again.
    pub async fn next(&self) -> PluginSignInStep {
        let mut seen = self.seen.lock().await;
        if seen.changed().await.is_err() {
            return PluginSignInStep::Done { error: None };
        }
        let step = seen.borrow_and_update().clone();
        step
    }

    /// Sends the form that shows.
    pub fn answer(&self, values: Vec<PluginFormValue>) {
        self.answer_json(
            (values.into_iter())
                .map(|sent| (sent.key, super::form::kept(sent.value)))
                .collect(),
        );
    }

    /// Stops it: a form that shows is turned down, and the script learns of it where it
    /// waits.
    pub fn cancel(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        if let Some(form) = self.form.lock().take() {
            let _ = form.send(None);
        }
    }
}

impl PluginSignIn {
    /// Sends the form that shows, each value as its field keeps it.
    pub fn answer_json(&self, values: Vec<(String, Value)>) {
        if let Some(form) = self.form.lock().take() {
            let _ = form.send(Some(values));
        }
    }

    fn new() -> Arc<Self> {
        let (step, seen) = watch::channel(PluginSignInStep::Working);
        Arc::new(Self {
            step,
            seen: tokio::sync::Mutex::new(seen),
            form: Mutex::new(None),
            stopped: AtomicBool::new(false),
            returning: tokio::sync::Mutex::new(None),
            typed: Mutex::default(),
        })
    }

    fn show(&self, step: PluginSignInStep) {
        self.step.send_replace(step);
    }
}

impl Plugin {
    /// Its account, when it has a sign-in. Who is signed in is asked of the script once each
    /// time it starts, and again after a sign-in or a sign-out.
    pub(super) fn account(self: &Arc<Self>) -> Option<PluginAccount> {
        let sign_in = self.manifest.sign_in.as_ref()?;
        let signed_in = (sign_in.status.clone())
            .and_then(|status| self.asked_by("~account", Some(status), None))
            .and_then(|who| who.as_str().map(str::to_owned))
            .unwrap_or_default();
        Some(PluginAccount {
            signed_in,
            sign_out: sign_in.out.is_some(),
        })
    }

    fn signing_in(&self) -> Result<Arc<PluginSignIn>, String> {
        (self.sign_in.lock().clone()).ok_or_else(|| "no sign-in is under way".to_owned())
    }

    /// Shows a form and waits for it: the values by key, or nothing when the person stopped.
    /// What a field does not take shows on that field, and the form is asked again.
    async fn ask_form(self: &Arc<Self>, argument: Value) -> Result<Value, String> {
        let session = self.signing_in()?;
        let fields = plugins::parse_fields(argument["fields"].clone()).map_err(string_error)?;
        // A form holds what was typed until it is sent, and is not drawn again in between:
        // it takes the fields whose own row shows what they hold.
        if let Some(field) = fields.iter().find(|field| {
            use plugins::FieldKind::*;
            matches!(
                field.kind,
                Folder | File | List { .. } | Pairs { .. } | Playlist | Job | Button { .. }
            ) || matches!(
                &field.kind,
                Choice { from: Some(_), .. } | Label { from: Some(_), .. }
            )
        }) {
            return Err(format!("a form takes no field such as {}", field.key));
        }
        let text = |name: &str| argument[name].as_str().unwrap_or_default().to_owned();
        let mut errors: Vec<PluginFieldError> = (argument["errors"].as_object())
            .into_iter()
            .flatten()
            .map(|(key, said)| PluginFieldError {
                key: key.clone(),
                text: said.as_str().unwrap_or_default().to_owned(),
            })
            .collect();
        let mut held: BTreeMap<String, Value> = (session.typed.lock().iter())
            .filter(|(key, _)| fields.iter().any(|field| &field.key == *key))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        loop {
            let (send, sent) = oneshot::channel();
            *session.form.lock() = Some(send);
            session.show(PluginSignInStep::Form {
                title: text("title"),
                text: text("text"),
                fields: (fields.iter())
                    .filter(|field| field.holds_value() || !field.label.is_empty())
                    .map(|field| {
                        let value = held.get(&field.key).cloned().or_else(|| field.default());
                        self.shown_field(field, value)
                    })
                    .collect(),
                errors: std::mem::take(&mut errors),
            });
            let Ok(Some(values)) = sent.await else {
                session.show(PluginSignInStep::Working);
                return Ok(Value::Null);
            };
            for (key, sent) in values {
                let Some(field) = fields.iter().find(|field| field.key == key) else {
                    continue;
                };
                match field.accept(&sent) {
                    Ok(value) => {
                        held.insert(key, value);
                    }
                    Err(text) => errors.push(PluginFieldError { key, text }),
                }
            }
            session.typed.lock().extend(
                (held.iter())
                    .filter(|(key, _)| {
                        (fields.iter()).any(|field| {
                            &field.key == *key && !matches!(field.kind, plugins::FieldKind::Secret)
                        })
                    })
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
            if errors.is_empty() {
                session.show(PluginSignInStep::Working);
                return Ok((fields.iter())
                    .filter(|field| field.holds_value())
                    .map(|field| {
                        let value = held.remove(&field.key).or_else(|| field.default());
                        (field.key.clone(), value.unwrap_or(Value::Null))
                    })
                    .collect::<serde_json::Map<_, _>>()
                    .into());
            }
        }
    }

    /// Starts listening where a browser sign-in comes back to, and answers that address.
    async fn callback(&self) -> Result<Value, String> {
        let session = self.signing_in()?;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(string_error)?;
        let port = listener.local_addr().map_err(string_error)?.port();
        *session.returning.lock().await = Some(listener);
        Ok(json!({ "redirect": format!("http://127.0.0.1:{port}/") }))
    }

    /// Waits for the browser to come back: what its address carried, by name; false when
    /// `timeout` seconds passed; nothing when the person stopped.
    async fn returned(&self, argument: Value) -> Result<Value, String> {
        let session = self.signing_in()?;
        let listener =
            (session.returning.lock().await.take()).ok_or("ask for the callback address first")?;
        let wait = argument["timeout"]
            .as_f64()
            .filter(|seconds| *seconds > 0.0);
        let started = std::time::Instant::now();
        loop {
            if session.stopped.load(Ordering::Relaxed) {
                return Ok(Value::Null);
            }
            if wait.is_some_and(|wait| started.elapsed().as_secs_f64() >= wait) {
                return Ok(Value::Bool(false));
            }
            let accepted = tokio::time::timeout(Duration::from_millis(250), listener.accept());
            let Ok(Ok((mut stream, _))) = accepted.await else {
                continue;
            };
            let mut asked = vec![0; 8192];
            let read = stream.read(&mut asked).await.unwrap_or_default();
            let asked = String::from_utf8_lossy(&asked[..read]).into_owned();
            // `GET /?code=…&state=… HTTP/1.1`: a browser also asks for its icon, which is no
            // answer.
            let Some(path) = (asked.split(' ').nth(1)).filter(|path| !path.starts_with("/favicon"))
            else {
                continue;
            };
            let said = tr("You can close this page and return to Rufin.");
            let page = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\n\
                 content-length: {}\r\nconnection: close\r\n\r\n{said}",
                said.len()
            );
            let _ = stream.write_all(page.as_bytes()).await;
            let carried =
                url::Url::parse(&format!("http://127.0.0.1{path}")).map_err(string_error)?;
            return Ok((carried.query_pairs())
                .map(|(name, value)| (name.into_owned(), Value::String(value.into_owned())))
                .collect::<serde_json::Map<_, _>>()
                .into());
        }
    }

    /// What the script kept under `key`, sealed as a secret setting is.
    fn secret(&self, key: &str) -> Option<String> {
        let stored = self.settings.load();
        let credential = stored.plugins.secrets.get(self.id())?.get(&kept_key(key))?;
        load_provider_secret(self.secrets.as_ref(), credential)
            .ok()
            .flatten()
    }

    fn keep_secret(&self, key: &str, secret: Option<&str>) -> Result<(), String> {
        let sealed = secret
            .filter(|secret| !secret.is_empty())
            .map(|secret| seal_credential(self.secrets.as_ref(), secret))
            .transpose()?;
        let (id, key) = (self.id().to_owned(), kept_key(key));
        self.settings
            .edit(|stored| {
                let secrets = stored.plugins.secrets.entry(id).or_default();
                match sealed {
                    Some(sealed) => secrets.insert(key, sealed),
                    None => secrets.remove(&key),
                };
                Ok(())
            })
            .map_err(string_error)
    }
}

/// Where a secret the script keeps sits among the plugin's secrets, apart from its secret
/// settings, whose keys take no such mark.
fn kept_key(key: &str) -> String {
    format!("~{key}")
}

impl PluginOwner {
    /// Starts a plugin's sign-in. The client follows it with [`PluginSignIn::next`].
    pub fn sign_in(&self, id: &str) -> Result<Arc<PluginSignIn>, String> {
        let plugin = self.plugin(id)?;
        let function = (plugin.manifest.sign_in.as_ref())
            .map(|sign_in| sign_in.function.clone())
            .ok_or_else(|| tr("This plugin has no sign-in"))?;
        if !plugin.on() {
            return Err(tr("This plugin is off"));
        }
        let runtime = self.runtime.get().ok_or("Rufin has not started yet")?;
        let session = PluginSignIn::new();
        if let Some(earlier) = plugin.sign_in.lock().replace(Arc::clone(&session)) {
            earlier.cancel();
        }
        let ending = Arc::clone(&session);
        runtime.spawn(async move {
            let ended = plugin.call::<_, Option<Value>>(&function, &()).await;
            let mut held = plugin.sign_in.lock();
            if held.as_ref().is_some_and(|held| Arc::ptr_eq(held, &ending)) {
                *held = None;
            }
            drop(held);
            // Who is signed in shows anew.
            plugin.fetched.lock().clear();
            plugin.revision.send_modify(|revision| *revision += 1);
            // One the person stopped ended as they asked: how the script took it is no news.
            let stopped = ending.stopped.load(Ordering::Relaxed);
            ending.show(PluginSignInStep::Done {
                error: ended.err().filter(|_| !stopped),
            });
        });
        Ok(session)
    }

    /// The sign-in of a plugin that is under way, for a client that follows it by its id.
    pub fn signing_in(&self, id: &str) -> Option<Arc<PluginSignIn>> {
        self.plugin(id).ok()?.sign_in.lock().clone()
    }

    /// Signs a plugin out: its `out` function runs.
    pub async fn sign_out(&self, id: &str) -> Result<(), String> {
        let plugin = self.plugin(id)?;
        let function = (plugin.manifest.sign_in.as_ref())
            .and_then(|sign_in| sign_in.out.clone())
            .ok_or_else(|| tr("This plugin has no sign-in"))?;
        let ended = plugin.call::<_, Option<Value>>(&function, &()).await;
        plugin.fetched.lock().clear();
        plugin.revision.send_modify(|revision| *revision += 1);
        ended.map(drop)
    }
}

/// `rufin.sign_in.form({ title, text, fields, errors })`, `browser({ url, text })`,
/// `code({ code, url, text })`, `stopped()`, `callback()` and `returned({ timeout })`, for the
/// function a manifest's `[sign_in]` names; and `rufin.secrets.get(key)` and
/// `set({ key, value })`, which keep what a sign-in earned.
pub(super) fn add(calls: &mut Calls, plugin: &Arc<Plugin>) {
    macro_rules! call {
        ($group:literal, $name:literal, |$plugin:ident, $argument:ident| $body:expr) => {{
            let weak = Arc::downgrade(plugin);
            calls.add($group, $name, move |$argument: Value| {
                let plugin = weak.upgrade();
                async move {
                    let $plugin = plugin.ok_or("The plugin is gone")?;
                    $body
                }
            });
        }};
    }
    let text =
        |argument: &Value, name: &str| argument[name].as_str().unwrap_or_default().to_owned();
    call!("sign_in", "form", |plugin, argument| plugin
        .ask_form(argument)
        .await);
    call!("sign_in", "browser", |plugin, argument| {
        plugin.signing_in()?.show(PluginSignInStep::Browser {
            url: text(&argument, "url"),
            text: text(&argument, "text"),
        });
        Ok(Value::Null)
    });
    call!("sign_in", "code", |plugin, argument| {
        plugin.signing_in()?.show(PluginSignInStep::Code {
            code: text(&argument, "code"),
            url: text(&argument, "url"),
            text: text(&argument, "text"),
        });
        Ok(Value::Null)
    });
    call!("sign_in", "stopped", |plugin, _argument| {
        Ok(json!(plugin.signing_in()?.stopped.load(Ordering::Relaxed)))
    });
    call!("sign_in", "callback", |plugin, _argument| plugin
        .callback()
        .await);
    call!("sign_in", "returned", |plugin, argument| plugin
        .returned(argument)
        .await);
    call!("secrets", "get", |plugin, argument| {
        let key = argument.as_str().ok_or("a secret is read by its key")?;
        Ok(plugin.secret(key).map_or(Value::Null, Value::String))
    });
    call!("secrets", "set", |plugin, argument| {
        let key = argument["key"]
            .as_str()
            .ok_or("it takes a key and a value")?;
        plugin.keep_secret(key, argument["value"].as_str())?;
        Ok(Value::Null)
    });
}
