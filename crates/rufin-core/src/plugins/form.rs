//! A plugin's settings: the fields its manifest declares, as each client draws them with its
//! own widgets, and the values the person set. A secret is kept sealed and never shown back.

use std::sync::Arc;

use localization::tr;
use plugins::{Field, FieldKind};
use serde_json::Value;

use super::{Plugin, PluginOwner};
use crate::settings::{load_provider_secret, seal_credential};

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginChoice {
    pub value: String,
    pub label: String,
}

/// What a field is and holds, for the client that draws it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum PluginFieldKind {
    Toggle {
        on: bool,
    },
    /// One of a fixed list: a dropdown, or segments when `segments` is set.
    Choice {
        choices: Vec<PluginChoice>,
        chosen: String,
        segments: bool,
    },
    Text {
        text: String,
        placeholder: String,
        /// Whether it takes several lines.
        lines: bool,
    },
    /// A secret, of which only whether one is set is told.
    Secret {
        set: bool,
    },
    Number {
        value: f64,
        min: f64,
        max: f64,
        step: f64,
        /// Drawn as a slider instead of a stepper.
        slider: bool,
    },
    /// Any of a fixed list.
    Several {
        choices: Vec<PluginChoice>,
        chosen: Vec<String>,
    },
    /// A length of time in seconds, drawn as hours, minutes and seconds.
    Duration {
        seconds: f64,
        min: f64,
        max: f64,
    },
    /// A time of day as `HH:MM` on a 24-hour clock.
    Time {
        time: String,
    },
    /// The address of a server the person runs.
    ServerAddress {
        address: String,
    },
    /// A folder the person picks with the device's folder picker. `location` is what the
    /// picker gave, empty until one is picked, and `shown` is how to name it to the person.
    Folder {
        location: String,
        shown: String,
    },
    /// A file the person picks with the device's file picker, as a folder is.
    File {
        location: String,
        shown: String,
    },
    /// Entries the person puts in order, each with a switch when `switches` is set.
    Ordered {
        entries: Vec<PluginListEntry>,
        switches: bool,
    },
    /// Pairs of a name and a value the person adds and removes; the labels name the two.
    Pairs {
        pairs: Vec<PluginPair>,
        name_label: String,
        value_label: String,
    },
    /// Words beside the label.
    Label {
        value: String,
    },
    /// The plugin's running jobs, each with its progress and a way to stop it:
    /// [`PluginOwner::cancel_job`].
    Job {
        jobs: Vec<super::PluginJob>,
    },
    /// Pressed, it runs the plugin's action: `press` sends it.
    Button,
    /// Opens `url` in the browser.
    Link {
        url: String,
    },
}

/// An entry of an ordered list.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginListEntry {
    pub value: String,
    pub label: String,
    pub on: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginPair {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginField {
    pub key: String,
    pub label: String,
    pub description: String,
    pub kind: PluginFieldKind,
}

/// Fields that sit together under a title, which may be empty.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginFieldGroup {
    pub title: String,
    pub fields: Vec<PluginField>,
}

/// A value a client sends for a field.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum PluginValue {
    Toggle {
        on: bool,
    },
    /// For a choice, text, secret, server address, time of day, folder or file, and for a
    /// playlist its value as its choices list it.
    Text {
        text: String,
    },
    /// For a number, and for a length of time its seconds.
    Number {
        value: f64,
    },
    Several {
        chosen: Vec<String>,
    },
    /// An ordered list as it stands now; an entry's label is not read.
    Ordered {
        entries: Vec<PluginListEntry>,
    },
    Pairs {
        pairs: Vec<PluginPair>,
    },
}

/// What an action of a plugin answers, for the client it was run on. A script answers words,
/// which are the notice, or a table: `{ notice = "…", open = "https://…", copy = "…" }`.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginAnswer {
    /// Words for the person to read.
    pub notice: Option<String>,
    /// An address to open, of any kind the device opens.
    pub open: Option<String>,
    /// Text to put on the clipboard.
    pub copy: Option<String>,
}

impl PluginAnswer {
    pub(crate) fn of(answered: Option<Value>) -> Self {
        let text = |value: &Value| value.as_str().map(str::to_owned);
        match answered {
            Some(Value::String(notice)) => Self {
                notice: Some(notice),
                ..Self::default()
            },
            Some(answered) => Self {
                notice: text(&answered["notice"]),
                open: text(&answered["open"]),
                copy: text(&answered["copy"]),
            },
            None => Self::default(),
        }
    }
}

impl Plugin {
    fn field(&self, key: &str) -> Option<&Field> {
        self.manifest.settings.iter().find(|field| field.key == key)
    }

    /// What a field holds: what the person set, and until they do, what it starts with. A
    /// secret is read from where it is sealed.
    pub(crate) fn value(&self, key: &str) -> Option<Value> {
        let field = self.field(key)?;
        let stored = self.settings.load();
        if matches!(field.kind, FieldKind::Secret) {
            let credential = stored.plugins.secrets.get(self.id())?.get(key)?;
            return load_provider_secret(self.secrets.as_ref(), credential)
                .ok()
                .flatten()
                .map(Value::String);
        }
        stored
            .plugins
            .values
            .get(self.id())
            .and_then(|values| values.get(key))
            .cloned()
            .or_else(|| field.default())
    }

    /// The host of each server address the person entered: the plugin may reach those, on
    /// their own network too.
    pub(crate) fn own_servers(&self) -> Vec<String> {
        self.manifest
            .settings
            .iter()
            .filter(|field| matches!(field.kind, FieldKind::ServerAddress))
            .filter_map(|field| self.value(&field.key))
            .filter_map(|address| url::Url::parse(address.as_str()?).ok())
            .filter_map(|address| address.host_str().map(str::to_owned))
            .collect()
    }

    fn shown(&self, field: &Field) -> bool {
        field
            .when
            .as_ref()
            .is_none_or(|when| self.value(&when.key).as_ref() == Some(&when.is))
    }

    /// What the script answered for a field of the page, asked once each time the plugin
    /// starts: a choice's list, a label's words, the library's playlists. None until it
    /// answers; the page draws again when it does.
    fn asked(self: &Arc<Self>, field: &Field) -> Option<Value> {
        let from = match &field.kind {
            FieldKind::Choice { from, .. } | FieldKind::Label { from, .. } => from.clone(),
            _ => None,
        };
        self.asked_by(&field.key, from, None)
    }

    /// The same by the key it is kept under: what the function `from` answers, or without one
    /// the library's playlists. `told` goes to the change feed when the answer arrives, for
    /// pages besides the plugin's own that show it.
    pub(super) fn asked_by(
        self: &Arc<Self>,
        key: &str,
        from: Option<String>,
        told: Option<crate::source::feed::Notice>,
    ) -> Option<Value> {
        let mut fetched = self.fetched.lock();
        match fetched.get(key) {
            Some(answered) => return answered.clone(),
            None => fetched.insert(key.to_owned(), None),
        };
        drop(fetched);
        let (Some(runtime), true) = (self.runtime.get(), self.on()) else {
            return None;
        };
        let (plugin, key, started) = (
            Arc::clone(self),
            key.to_owned(),
            self.starts.load(std::sync::atomic::Ordering::Relaxed),
        );
        runtime.spawn(async move {
            let answered = match from {
                Some(function) => plugin.call::<_, Value>(&function, &()).await.ok(),
                None => plugin.playlists().await.ok(),
            };
            // An answer to a run that ended is not this run's.
            if plugin.starts.load(std::sync::atomic::Ordering::Relaxed) == started {
                plugin.fetched.lock().insert(key, answered);
                plugin.revision.send_modify(|revision| *revision += 1);
                if let (Some(told), Ok(library)) = (told, plugin.opened()) {
                    library.notice(told);
                }
            }
        });
        None
    }

    /// The library's playlists as a choice lists them, none first.
    async fn playlists(&self) -> Result<Value, String> {
        // The picker is Rufin's own: the script learns only which one was picked.
        let listed = self
            .page_rows(crate::route::Route::Playlists, String::new(), 0..256)
            .await?;
        let none = serde_json::json!({"value": "", "label": tr("None")});
        Ok(std::iter::once(none)
            .chain(listed["rows"].as_array().into_iter().flatten().map(
                |row| serde_json::json!({"value": row["id"].to_string(), "label": row["name"]}),
            ))
            .collect())
    }

    fn drawn(self: &Arc<Self>, field: &Field) -> PluginField {
        self.shown_field(field, self.value(&field.key))
    }

    /// A field as a client draws it, holding `value`.
    pub(super) fn shown_field(
        self: &Arc<Self>,
        field: &Field,
        value: Option<Value>,
    ) -> PluginField {
        let offered = |choices: &Value| -> Vec<PluginChoice> {
            (choices.as_array().into_iter().flatten())
                .filter_map(|choice| {
                    Some(PluginChoice {
                        value: choice["value"].as_str()?.to_owned(),
                        label: choice["label"].as_str()?.to_owned(),
                    })
                })
                .collect()
        };
        let text = || {
            value
                .as_ref()
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let kind = match &field.kind {
            FieldKind::Toggle { .. } => PluginFieldKind::Toggle {
                on: value.as_ref().and_then(Value::as_bool).unwrap_or_default(),
            },
            FieldKind::Choice {
                segments,
                from: Some(_),
                ..
            } => PluginFieldKind::Choice {
                choices: offered(&self.asked(field).unwrap_or_default()),
                chosen: text(),
                segments: *segments,
            },
            FieldKind::Playlist => PluginFieldKind::Choice {
                choices: offered(&self.asked(field).unwrap_or_default()),
                chosen: (value.as_ref().and_then(Value::as_i64))
                    .map(|key| key.to_string())
                    .unwrap_or_default(),
                segments: false,
            },
            FieldKind::Choice {
                choices, segments, ..
            } => PluginFieldKind::Choice {
                choices: choices
                    .iter()
                    .map(|choice| PluginChoice {
                        value: choice.value.clone(),
                        label: self.words(&choice.label),
                    })
                    .collect(),
                chosen: text(),
                segments: *segments,
            },
            FieldKind::Several { choices, .. } => PluginFieldKind::Several {
                choices: choices
                    .iter()
                    .map(|choice| PluginChoice {
                        value: choice.value.clone(),
                        label: self.words(&choice.label),
                    })
                    .collect(),
                chosen: (value
                    .as_ref()
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten())
                .filter_map(|one| one.as_str().map(str::to_owned))
                .collect(),
            },
            FieldKind::Duration { min, max, .. } => PluginFieldKind::Duration {
                seconds: value.as_ref().and_then(Value::as_f64).unwrap_or(*min),
                min: *min,
                max: *max,
            },
            FieldKind::Time { .. } => PluginFieldKind::Time { time: text() },
            FieldKind::File => {
                let location = text();
                PluginFieldKind::File {
                    shown: super::files::shown(&location),
                    location,
                }
            }
            FieldKind::List { entries, switches } => PluginFieldKind::Ordered {
                // As kept, checked against the entries there are now.
                entries: (field.accept(&value.clone().unwrap_or_default()).ok())
                    .or_else(|| field.default())
                    .as_ref()
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|kept| {
                        let known = (entries.iter())
                            .find(|entry| Some(entry.value.as_str()) == kept["value"].as_str())?;
                        Some(PluginListEntry {
                            value: known.value.clone(),
                            label: self.words(&known.label),
                            on: kept["on"].as_bool().unwrap_or(true),
                        })
                    })
                    .collect(),
                switches: *switches,
            },
            FieldKind::Pairs {
                name_label,
                value_label,
            } => PluginFieldKind::Pairs {
                pairs: (value
                    .as_ref()
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten())
                .map(|pair| PluginPair {
                    name: pair["name"].as_str().unwrap_or_default().to_owned(),
                    value: pair["value"].as_str().unwrap_or_default().to_owned(),
                })
                .collect(),
                name_label: self.words(name_label),
                value_label: self.words(value_label),
            },
            FieldKind::Label { value: fixed, from } => PluginFieldKind::Label {
                value: match from {
                    Some(_) => (self.asked(field).as_ref().and_then(Value::as_str))
                        .unwrap_or_default()
                        .to_owned(),
                    None => fixed.clone(),
                },
            },
            FieldKind::Job => PluginFieldKind::Job { jobs: self.jobs() },
            FieldKind::Text {
                placeholder, lines, ..
            } => PluginFieldKind::Text {
                text: text(),
                placeholder: self.words(placeholder),
                lines: *lines,
            },
            FieldKind::Secret => PluginFieldKind::Secret {
                set: value
                    .is_some_and(|secret| secret.as_str().is_some_and(|text| !text.is_empty())),
            },
            FieldKind::Number {
                min,
                max,
                step,
                slider,
                ..
            } => PluginFieldKind::Number {
                value: value.as_ref().and_then(Value::as_f64).unwrap_or(*min),
                min: *min,
                max: *max,
                step: *step,
                slider: *slider,
            },
            FieldKind::ServerAddress => PluginFieldKind::ServerAddress { address: text() },
            FieldKind::Folder => {
                let location = text();
                PluginFieldKind::Folder {
                    shown: super::files::shown(&location),
                    location,
                }
            }
            FieldKind::Button { .. } => PluginFieldKind::Button,
            FieldKind::Link { url } => PluginFieldKind::Link { url: url.clone() },
        };
        PluginField {
            key: field.key.clone(),
            label: self.words(&field.label),
            description: self.words(&field.description),
            kind,
        }
    }

    /// Its fields as they show now, in their groups, in the order the manifest writes them.
    pub(crate) fn form(self: &Arc<Self>) -> Vec<PluginFieldGroup> {
        let mut groups: Vec<PluginFieldGroup> = Vec::new();
        for field in self
            .manifest
            .settings
            .iter()
            .filter(|field| self.shown(field))
        {
            let title = self.words(&field.group);
            let drawn = self.drawn(field);
            match groups.iter_mut().find(|group| group.title == title) {
                Some(group) => group.fields.push(drawn),
                None => groups.push(PluginFieldGroup {
                    title,
                    fields: vec![drawn],
                }),
            }
        }
        groups
    }
}

/// A client's value as a field takes it.
pub(super) fn kept(value: PluginValue) -> Value {
    match value {
        PluginValue::Toggle { on } => Value::Bool(on),
        PluginValue::Text { text } => Value::String(text),
        PluginValue::Number { value } => Value::from(value),
        PluginValue::Several { chosen } => serde_json::json!(chosen),
        PluginValue::Ordered { entries } => (entries.iter())
            .map(|entry| serde_json::json!({"value": entry.value, "on": entry.on}))
            .collect(),
        PluginValue::Pairs { pairs } => (pairs.iter())
            .map(|pair| serde_json::json!({"name": pair.name, "value": pair.value}))
            .collect(),
    }
}

impl PluginOwner {
    /// A plugin's settings as its page draws them.
    pub fn form(&self, id: &str) -> Result<Vec<PluginFieldGroup>, String> {
        Ok(self.plugin(id)?.form())
    }

    /// Sets a field of a plugin. The plugin starts again with it, so what it set up from the
    /// earlier value does not linger.
    pub fn set_value(&self, id: &str, key: &str, value: PluginValue) -> Result<(), String> {
        self.set_json(id, key, kept(value))
    }

    /// Sets a field of a plugin to a value as it is kept: what [`PluginOwner::set_value`]
    /// makes of a client's value, and what a client that speaks JSON sends as it is.
    pub fn set_json(&self, id: &str, key: &str, value: Value) -> Result<(), String> {
        let plugin = self.plugin(id)?;
        let field = plugin
            .field(key)
            .ok_or_else(|| tr("This plugin has no such setting"))?;
        let value = field.accept(&value)?;
        if matches!(field.kind, FieldKind::Secret) {
            let secret = value.as_str().unwrap_or_default();
            let sealed = (!secret.is_empty())
                .then(|| seal_credential(plugin.secrets.as_ref(), secret))
                .transpose()?;
            self.settings.edit(|stored| {
                let secrets = stored.plugins.secrets.entry(id.to_owned()).or_default();
                match sealed {
                    Some(sealed) => secrets.insert(key.to_owned(), sealed),
                    None => secrets.remove(key),
                };
                Ok(())
            })?;
        } else {
            self.settings.edit(|stored| {
                stored
                    .plugins
                    .values
                    .entry(id.to_owned())
                    .or_default()
                    .insert(key.to_owned(), value);
                Ok(())
            })?;
        }
        plugin.reset();
        self.changed();
        Ok(())
    }

    /// Presses a button of a plugin's settings: its action runs in the script, and what it
    /// answers is for the client it was pressed on.
    pub async fn press(&self, id: &str, key: &str) -> Result<PluginAnswer, String> {
        let plugin: Arc<Plugin> = self.plugin(id)?;
        let Some(FieldKind::Button { action }) = plugin.field(key).map(|field| &field.kind) else {
            return Err(tr("This plugin has no such button"));
        };
        if !plugin.on() {
            return Err(tr("This plugin is off"));
        }
        Ok(PluginAnswer::of(plugin.call(action, &()).await?))
    }
}
