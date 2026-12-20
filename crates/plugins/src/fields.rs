//! The settings fields a plugin declares. Rufin draws each with the client's own widgets and
//! keeps its value; the script only reads it.

use serde::Deserialize;
use serde_json::Value;

use crate::Error;

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// What the script reads its value by.
    pub key: String,
    pub label: String,
    pub description: String,
    /// The titled group it sits in. Fields of one group follow one another.
    pub group: String,
    /// It shows only while another field holds this value.
    pub when: Option<When>,
    pub kind: FieldKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct When {
    pub key: String,
    pub is: Value,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Toggle {
        default: bool,
    },
    /// One of a list, as a dropdown, or as segments when there are few. The list is fixed, or
    /// with `from` what that function of the script answers when the page opens:
    /// `{ { value, label } }`.
    Choice {
        choices: Vec<Choice>,
        default: String,
        segments: bool,
        from: Option<String>,
    },
    /// Any of a fixed list. Its value is the chosen ones, in the list's order.
    Several {
        choices: Vec<Choice>,
        default: Vec<String>,
    },
    Text {
        default: String,
        placeholder: String,
        /// Whether it takes several lines.
        lines: bool,
    },
    /// Kept in the device's secret store, and never shown back.
    Secret,
    Number {
        default: f64,
        min: f64,
        max: f64,
        step: f64,
        /// Drawn as a slider instead of a stepper.
        slider: bool,
    },
    /// A length of time, in seconds.
    Duration {
        default: f64,
        min: f64,
        max: f64,
    },
    /// A time of day, as `HH:MM` on a 24-hour clock.
    Time {
        default: String,
    },
    /// The address of a server the person runs. The plugin may reach it, on their own
    /// network too.
    ServerAddress,
    /// A folder the person picks. The plugin's file calls work inside it.
    Folder,
    /// A file the person picks, which the file calls read and write by its setting's key.
    File,
    /// A fixed list the person puts in order, each entry with a switch when `switches` is
    /// set. Its value is `{ { value, on } }` in their order.
    List {
        entries: Vec<Choice>,
        switches: bool,
    },
    /// Pairs of a name and a value the person adds and removes. Its value is
    /// `{ { name, value } }`.
    Pairs {
        name_label: String,
        value_label: String,
    },
    /// One of the library's playlists. Its value is the playlist's id, none until one is
    /// picked.
    Playlist,
    /// Words beside the label: fixed ones, or with `from` what that function of the script
    /// answers when the page opens.
    Label {
        value: String,
        from: Option<String>,
    },
    /// Where the plugin's running jobs show, each with its progress and a way to stop it.
    Job,
    /// Calls this function of the script when pressed.
    Button {
        action: String,
    },
    /// Opens an https address in the browser.
    Link {
        url: String,
    },
}

impl Field {
    /// The value it has until the person sets one. None for a secret, which is unset, and for
    /// a button or a link, which hold nothing.
    pub fn default(&self) -> Option<Value> {
        match &self.kind {
            FieldKind::Toggle { default } => Some(Value::Bool(*default)),
            FieldKind::Choice { default, .. } => Some(Value::String(default.clone())),
            FieldKind::Text { default, .. } => Some(Value::String(default.clone())),
            FieldKind::Number { default, .. } | FieldKind::Duration { default, .. } => {
                Some(Value::from(*default))
            }
            FieldKind::Several { default, .. } => Some(serde_json::json!(default)),
            FieldKind::Time { default } => Some(Value::String(default.clone())),
            FieldKind::ServerAddress | FieldKind::Folder | FieldKind::File => {
                Some(Value::String(String::new()))
            }
            FieldKind::List { entries, .. } => Some(
                (entries.iter())
                    .map(|entry| serde_json::json!({"value": entry.value, "on": true}))
                    .collect(),
            ),
            FieldKind::Pairs { .. } => Some(Value::Array(Vec::new())),
            FieldKind::Playlist => Some(Value::Null),
            FieldKind::Secret
            | FieldKind::Button { .. }
            | FieldKind::Link { .. }
            | FieldKind::Label { .. }
            | FieldKind::Job => None,
        }
    }

    /// Whether it holds a value the person sets.
    pub fn holds_value(&self) -> bool {
        !matches!(
            self.kind,
            FieldKind::Button { .. }
                | FieldKind::Link { .. }
                | FieldKind::Label { .. }
                | FieldKind::Job
        )
    }

    /// A value the person set, as it is kept; or what is wrong with it.
    pub fn accept(&self, value: &Value) -> Result<Value, String> {
        let text = || {
            value
                .as_str()
                .map(str::trim)
                .ok_or_else(|| format!("{} takes text", self.label))
        };
        match &self.kind {
            FieldKind::Toggle { .. } => value
                .as_bool()
                .map(Value::Bool)
                .ok_or_else(|| format!("{} is on or off", self.label)),
            // What the script offers is not known here: any of it is taken.
            FieldKind::Choice { from: Some(_), .. } => Ok(Value::String(text()?.to_owned())),
            FieldKind::Several { choices, .. } => {
                let chosen: Vec<&str> = (value.as_array())
                    .and_then(|chosen| chosen.iter().map(Value::as_str).collect())
                    .ok_or_else(|| format!("{} takes a list", self.label))?;
                if chosen
                    .iter()
                    .any(|one| !choices.iter().any(|choice| choice.value == *one))
                {
                    return Err(format!("{} has no such choice", self.label));
                }
                Ok((choices.iter())
                    .filter(|choice| chosen.contains(&choice.value.as_str()))
                    .map(|choice| Value::String(choice.value.clone()))
                    .collect())
            }
            FieldKind::Duration { min, max, .. } => {
                let seconds = value
                    .as_f64()
                    .filter(|seconds| seconds.is_finite())
                    .ok_or_else(|| format!("{} takes a length of time", self.label))?;
                Ok(Value::from(seconds.clamp(*min, *max)))
            }
            FieldKind::Time { .. } => clock(text()?)
                .map(Value::String)
                .ok_or_else(|| format!("{} is a time of day, as 18:30", self.label)),
            FieldKind::List { entries, .. } => {
                let given = value
                    .as_array()
                    .ok_or_else(|| format!("{} takes a list", self.label))?;
                // Every entry once: the ones given in their order, then the rest, switched on.
                let mut ordered: Vec<(&str, bool)> = Vec::new();
                for entry in given {
                    let named = entry["value"].as_str().unwrap_or_default();
                    let known = entries.iter().find(|known| known.value == named);
                    if let Some(known) = known
                        && !ordered.iter().any(|(value, _)| *value == named)
                    {
                        ordered.push((&known.value, entry["on"].as_bool().unwrap_or(true)));
                    }
                }
                for entry in entries {
                    if !ordered.iter().any(|(value, _)| *value == entry.value) {
                        ordered.push((&entry.value, true));
                    }
                }
                Ok((ordered.into_iter())
                    .map(|(value, on)| serde_json::json!({"value": value, "on": on}))
                    .collect())
            }
            FieldKind::Pairs { .. } => {
                let given = value
                    .as_array()
                    .ok_or_else(|| format!("{} takes a list", self.label))?;
                Ok((given.iter())
                    .filter_map(|pair| {
                        let name = pair["name"].as_str()?.trim();
                        let value = pair["value"].as_str().unwrap_or_default();
                        (!name.is_empty())
                            .then(|| serde_json::json!({"name": name, "value": value}))
                    })
                    .collect())
            }
            FieldKind::Playlist => match value {
                Value::Null => Ok(Value::Null),
                Value::Number(key) if key.is_i64() => Ok(value.clone()),
                // A client sends the id as it lists it, none as nothing.
                Value::String(key) if key.trim().is_empty() => Ok(Value::Null),
                Value::String(key) => (key.trim().parse::<i64>())
                    .map(Value::from)
                    .map_err(|_| format!("{} takes a playlist", self.label)),
                _ => Err(format!("{} takes a playlist", self.label)),
            },
            FieldKind::Choice { choices, .. } => {
                let chosen = text()?;
                if choices.iter().any(|choice| choice.value == chosen) {
                    Ok(Value::String(chosen.to_owned()))
                } else {
                    Err(format!("{} has no such choice", self.label))
                }
            }
            FieldKind::Text { lines, .. } => {
                let written = text()?;
                if !lines && written.contains('\n') {
                    return Err(format!("{} takes one line", self.label));
                }
                Ok(Value::String(written.to_owned()))
            }
            FieldKind::Secret => Ok(Value::String(text()?.to_owned())),
            FieldKind::Number { min, max, .. } => {
                let number = value
                    .as_f64()
                    .filter(|number| number.is_finite())
                    .ok_or_else(|| format!("{} takes a number", self.label))?;
                Ok(Value::from(number.clamp(*min, *max)))
            }
            FieldKind::ServerAddress => {
                let address = text()?;
                if address.is_empty() {
                    return Ok(Value::String(String::new()));
                }
                // A web server's, or one a connection is kept open to.
                let known = ["http://", "https://", "ws://", "wss://", "tcp://"]
                    .iter()
                    .any(|scheme| address.starts_with(scheme));
                if !known || address.contains(char::is_whitespace) {
                    return Err(format!(
                        "{} is an address that starts with http:// or https://",
                        self.label
                    ));
                }
                Ok(Value::String(address.trim_end_matches('/').to_owned()))
            }
            // Where it is, as the device's picker names it.
            FieldKind::Folder | FieldKind::File => Ok(Value::String(text()?.to_owned())),
            FieldKind::Button { .. }
            | FieldKind::Link { .. }
            | FieldKind::Label { .. }
            | FieldKind::Job => Err(format!("{} holds no value", self.label)),
        }
    }
}

/// A time of day as `HH:MM`, from that or `H:MM`.
fn clock(written: &str) -> Option<String> {
    let (hours, minutes) = written.split_once(':')?;
    let (hours, minutes) = (hours.parse::<u8>().ok()?, minutes.parse::<u8>().ok()?);
    (hours < 24 && minutes < 60 && minutes.to_string().len() <= 2)
        .then(|| format!("{hours:02}:{minutes:02}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenWhen {
    key: String,
    is: toml::Value,
}

/// A field as a manifest writes it: `kind` says which of the other keys it takes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WrittenField {
    key: String,
    kind: String,
    label: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    when: Option<WrittenWhen>,
    #[serde(default)]
    default: Option<toml::Value>,
    #[serde(default)]
    choices: Vec<Choice>,
    #[serde(default)]
    segments: bool,
    #[serde(default)]
    placeholder: String,
    #[serde(default)]
    lines: bool,
    #[serde(default)]
    min: Option<f64>,
    #[serde(default)]
    max: Option<f64>,
    #[serde(default)]
    step: Option<f64>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    slider: bool,
    /// The function of the script that answers a choice's list or a label's words.
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    switches: bool,
    /// A label's fixed words.
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    name_label: String,
    #[serde(default)]
    value_label: String,
}

fn json(value: toml::Value) -> Value {
    match value {
        toml::Value::String(text) => Value::String(text),
        toml::Value::Integer(number) => Value::from(number),
        toml::Value::Float(number) => Value::from(number),
        toml::Value::Boolean(on) => Value::Bool(on),
        toml::Value::Array(list) => list.into_iter().map(json).collect(),
        // No field takes a date or a table: its kind refuses it.
        _ => Value::Null,
    }
}

/// Fields as a script lists them for a form it shows, written as a manifest's are.
pub fn parse(written: Value) -> Result<Vec<Field>, Error> {
    let written: Vec<WrittenField> =
        serde_json::from_value(written).map_err(|error| Error::Manifest(error.to_string()))?;
    read(written)
}

/// The fields of a manifest, each checked against its kind.
pub(crate) fn read(written: Vec<WrittenField>) -> Result<Vec<Field>, Error> {
    let mut fields: Vec<Field> = Vec::new();
    for field in written {
        let wrong = |what: &str| Error::Manifest(format!("setting {}: {what}", field.key));
        let named = !field.key.is_empty()
            && field
                .key
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if !named {
            return Err(wrong(
                "its key is lowercase letters, digits and underscores",
            ));
        }
        if fields.iter().any(|earlier| earlier.key == field.key) {
            return Err(wrong("its key is used twice"));
        }
        if field.label.trim().is_empty() {
            return Err(wrong("it has no label"));
        }
        let default = field.default.clone().map(json);
        let kind = match field.kind.as_str() {
            "toggle" => FieldKind::Toggle {
                default: match &default {
                    None => false,
                    Some(Value::Bool(on)) => *on,
                    Some(_) => return Err(wrong("its default is true or false")),
                },
            },
            "choice" if field.from.is_some() => FieldKind::Choice {
                choices: Vec::new(),
                default: match &default {
                    None => String::new(),
                    Some(Value::String(chosen)) => chosen.clone(),
                    Some(_) => return Err(wrong("its default is text")),
                },
                segments: field.segments,
                from: field.from.clone(),
            },
            "several" => {
                if field.choices.is_empty() {
                    return Err(wrong("it lists no choices"));
                }
                let chosen: Option<Vec<String>> = match &default {
                    None => Some(Vec::new()),
                    Some(Value::Array(chosen)) => (chosen.iter())
                        .map(|one| one.as_str().map(str::to_owned))
                        .collect(),
                    Some(_) => None,
                };
                let default = chosen
                    .filter(|chosen| {
                        (chosen.iter())
                            .all(|one| field.choices.iter().any(|choice| &choice.value == one))
                    })
                    .ok_or_else(|| wrong("its default is a list of its choices"))?;
                FieldKind::Several {
                    choices: field.choices.clone(),
                    default,
                }
            }
            "duration" => {
                let (min, max) = (
                    field.min.unwrap_or(0.0),
                    field.max.unwrap_or(f64::from(u32::MAX)),
                );
                if !(min <= max) || min < 0.0 {
                    return Err(wrong("its range is empty"));
                }
                let default = match &default {
                    None => min,
                    Some(value) => value
                        .as_f64()
                        .filter(|seconds| (min..=max).contains(seconds))
                        .ok_or_else(|| wrong("its default is outside its range"))?,
                };
                FieldKind::Duration { default, min, max }
            }
            "time" => FieldKind::Time {
                default: match &default {
                    None => "00:00".to_owned(),
                    Some(Value::String(written)) => {
                        clock(written).ok_or_else(|| wrong("its default is a time, as 18:30"))?
                    }
                    Some(_) => return Err(wrong("its default is a time, as 18:30")),
                },
            },
            "file" => FieldKind::File,
            "list" => {
                if field.choices.is_empty() {
                    return Err(wrong("it lists no entries"));
                }
                FieldKind::List {
                    entries: field.choices.clone(),
                    switches: field.switches,
                }
            }
            "pairs" => FieldKind::Pairs {
                name_label: field.name_label.trim().to_owned(),
                value_label: field.value_label.trim().to_owned(),
            },
            "playlist" => FieldKind::Playlist,
            "label" => FieldKind::Label {
                value: field.value.clone().unwrap_or_default(),
                from: field.from.clone(),
            },
            "job" => FieldKind::Job,
            "choice" => {
                if field.choices.is_empty() {
                    return Err(wrong("it lists no choices"));
                }
                let default = match &default {
                    None => field.choices[0].value.clone(),
                    Some(Value::String(chosen))
                        if field.choices.iter().any(|choice| &choice.value == chosen) =>
                    {
                        chosen.clone()
                    }
                    Some(_) => return Err(wrong("its default is none of its choices")),
                };
                FieldKind::Choice {
                    choices: field.choices.clone(),
                    default,
                    segments: field.segments,
                    from: None,
                }
            }
            "text" => FieldKind::Text {
                default: match &default {
                    None => String::new(),
                    Some(Value::String(text)) => text.clone(),
                    Some(_) => return Err(wrong("its default is text")),
                },
                placeholder: field.placeholder.clone(),
                lines: field.lines,
            },
            "secret" => FieldKind::Secret,
            "number" => {
                let (min, max) = (
                    field.min.unwrap_or(0.0),
                    field.max.unwrap_or(f64::from(u32::MAX)),
                );
                let step = field.step.unwrap_or(1.0);
                if !(min <= max) || !(step > 0.0) {
                    return Err(wrong("its range is empty"));
                }
                let default = match &default {
                    None => min,
                    Some(value) => value
                        .as_f64()
                        .filter(|number| (min..=max).contains(number))
                        .ok_or_else(|| wrong("its default is outside its range"))?,
                };
                FieldKind::Number {
                    default,
                    min,
                    max,
                    step,
                    slider: field.slider,
                }
            }
            "server-address" => FieldKind::ServerAddress,
            "folder" => FieldKind::Folder,
            "button" => FieldKind::Button {
                action: field
                    .action
                    .clone()
                    .filter(|action| !action.trim().is_empty())
                    .ok_or_else(|| wrong("it names no action"))?,
            },
            "link" => FieldKind::Link {
                url: field
                    .url
                    .clone()
                    .filter(|url| url.starts_with("https://"))
                    .ok_or_else(|| wrong("its url is not an https address"))?,
            },
            _ => return Err(wrong("its kind is not one this Rufin knows")),
        };
        let when = match &field.when {
            None => None,
            Some(when) => {
                if !fields.iter().any(|earlier| earlier.key == when.key) {
                    return Err(wrong("it depends on a field that does not come before it"));
                }
                Some(When {
                    key: when.key.clone(),
                    is: json(when.is.clone()),
                })
            }
        };
        fields.push(Field {
            key: field.key.clone(),
            label: field.label.trim().to_owned(),
            description: field.description.trim().to_owned(),
            group: field.group.trim().to_owned(),
            when,
            kind,
        });
    }
    Ok(fields)
}
