//! The calls every plugin has beside the ones its places need: its own storage, a log line,
//! and the helpers Luau lacks. None of them reaches outside Rufin.

use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine;
use parking_lot::Mutex;
use plugins::{Calls, Handed};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

/// What a plugin keeps for itself between runs: values by key, in one file on this device.
pub(super) struct Storage {
    path: PathBuf,
    /// The values, read when the plugin first asks.
    values: Mutex<Option<Map<String, Value>>>,
}

impl Storage {
    pub(super) fn new(path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            path,
            values: Mutex::new(None),
        })
    }

    fn with<T>(&self, change: impl FnOnce(&mut Map<String, Value>) -> T) -> T {
        let mut values = self.values.lock();
        let values = values.get_or_insert_with(|| {
            std::fs::read(&self.path)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        });
        change(values)
    }

    pub(super) fn get(&self, key: &str) -> Value {
        self.with(|values| values.get(key).cloned().unwrap_or(Value::Null))
    }

    /// Keeps `value` under `key`; no value forgets the key. It is written before this returns.
    pub(super) fn set(&self, key: &str, value: Value) -> Result<(), String> {
        self.with(|values| {
            if value.is_null() {
                values.remove(key);
            } else {
                values.insert(key.to_owned(), value);
            }
            let written = serde_json::to_vec(values).map_err(crate::string_error)?;
            let folder = self.path.parent().ok_or("its storage has no folder")?;
            std::fs::create_dir_all(folder).map_err(crate::string_error)?;
            let mut file = tempfile::NamedTempFile::new_in(folder).map_err(crate::string_error)?;
            std::io::Write::write_all(&mut file, &written).map_err(crate::string_error)?;
            file.persist(&self.path).map_err(crate::string_error)?;
            Ok(())
        })
    }

    /// Forgets everything, with the file: the plugin was removed.
    pub(super) fn clear(&self) {
        *self.values.lock() = Some(Map::new());
        if let Err(error) = std::fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            warn!(path=%self.path.display(), %error, "a removed plugin's storage stays");
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn hmac_sha256(key: &[u8], text: &[u8]) -> [u8; 32] {
    let mut block = [0_u8; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |with: u8| block.map(|byte| byte ^ with);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(text)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn text(argument: &Value) -> Result<&str, String> {
    argument.as_str().ok_or_else(|| "it takes text".to_owned())
}

/// The bytes a call was given: the string after its argument, or the one passed alone.
pub(super) fn given(argument: &Value, bytes: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    match (bytes, argument.as_str()) {
        (Some(bytes), _) => Ok(bytes),
        (None, Some(text)) => Ok(text.as_bytes().to_vec()),
        (None, None) => Err("it takes a string".into()),
    }
}

/// Adds the calls to what a plugin is handed.
pub(super) fn add(calls: &mut Calls, id: &str, storage: &Arc<Storage>) {
    let kept = Arc::clone(storage);
    calls.add("storage", "get", move |key| {
        let kept = Arc::clone(&kept);
        async move { Ok(kept.get(text(&key)?)) }
    });
    let kept = Arc::clone(storage);
    calls.add("storage", "set", move |argument| {
        let kept = Arc::clone(&kept);
        async move {
            let key = argument["key"]
                .as_str()
                .ok_or("it takes a key and a value")?;
            kept.set(key, argument["value"].clone())?;
            Ok(Value::Null)
        }
    });
    for (name, warning) in [("info", false), ("warn", true)] {
        let plugin = id.to_owned();
        calls.add("log", name, move |line| {
            let plugin = plugin.clone();
            async move {
                let line = match &line {
                    Value::String(line) => line.clone(),
                    other => other.to_string(),
                };
                if warning {
                    warn!(%plugin, "{line}");
                } else {
                    info!(%plugin, "{line}");
                }
                Ok(Value::Null)
            }
        });
    }
    calls.add("text", "url_encode", |argument| async move {
        Ok(json!(
            percent_encoding::utf8_percent_encode(
                text(&argument)?,
                percent_encoding::NON_ALPHANUMERIC
            )
            .to_string()
        ))
    });
    calls.add_bytes("text", "base64", |argument, bytes| async move {
        let encoded = base64::engine::general_purpose::STANDARD.encode(given(&argument, bytes)?);
        Ok(Handed::Value(json!(encoded)))
    });
    calls.add_bytes("text", "from_base64", |argument, _| async move {
        base64::engine::general_purpose::STANDARD
            .decode(text(&argument)?.trim())
            .map(Handed::Bytes)
            .map_err(crate::string_error)
    });
    calls.add_bytes("hash", "sha256", |argument, bytes| async move {
        Ok(Handed::Value(json!(hex(&Sha256::digest(given(
            &argument, bytes
        )?)))))
    });
    calls.add_bytes("hash", "md5", |argument, bytes| async move {
        Ok(Handed::Value(json!(hex(
            &<md5_digest::Md5 as md5_digest::Digest>::digest(given(&argument, bytes)?)
        ))))
    });
    // The key and what is signed as `{ key, text }`, or the key with bytes after it.
    calls.add_bytes("hash", "hmac_sha256", |argument, bytes| async move {
        let key = argument["key"].as_str().ok_or("it takes a key")?;
        let signed = given(&argument["text"], bytes)?;
        Ok(Handed::Value(json!(hex(&hmac_sha256(
            key.as_bytes(),
            &signed
        )))))
    });
    // Bytes no one can guess, such as the verifier of an OAuth sign-in: `bytes(count)`.
    calls.add_bytes("random", "bytes", |argument, _| async move {
        let count = argument
            .as_u64()
            .filter(|count| *count <= 1024)
            .ok_or("it takes a count up to 1024")?;
        let mut bytes = vec![0; count as usize];
        getrandom::fill(&mut bytes).map_err(crate::string_error)?;
        Ok(Handed::Bytes(bytes))
    });
    calls.add("time", "now", |_| async move {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64());
        Ok(json!(now))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyed_hash_is_the_standard_one() {
        // RFC 4231, test case 2.
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn storage_keeps_values_across_runs() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("words.json");
        let storage = Storage::new(path.clone());
        assert_eq!(storage.get("session"), Value::Null);
        storage.set("session", json!({"token": "abc"})).unwrap();
        assert_eq!(Storage::new(path.clone()).get("session")["token"], "abc");
        storage.set("session", Value::Null).unwrap();
        assert_eq!(Storage::new(path).get("session"), Value::Null);
    }
}
