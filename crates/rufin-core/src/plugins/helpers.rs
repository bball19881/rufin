//! What Luau lacks and scripts of services need: regular expressions, zlib, XML and HTML,
//! dates, AES. Bytes cross as strings, after the argument and as the answer.

use std::io::{Read, Write};

use aes::cipher::{
    BlockDecrypt, BlockDecryptMut, BlockEncrypt, BlockEncryptMut, KeyInit, KeyIvInit,
};
use base64::Engine;
use plugins::{Calls, Handed};
use serde_json::{Map, Value, json};

use crate::string_error;

fn text<'a>(argument: &'a Value, name: &str) -> Result<&'a str, String> {
    argument[name]
        .as_str()
        .ok_or_else(|| format!("it takes {name} as text"))
}

fn pattern(argument: &Value) -> Result<regex::Regex, String> {
    regex::Regex::new(text(argument, "pattern")?).map_err(string_error)
}

/// A match: the whole of it, where it starts and ends in bytes from one, and its groups,
/// with their names where the pattern named them.
fn matched(pattern: &regex::Regex, found: &regex::Captures<'_>) -> Value {
    let whole = found.get(0).expect("the whole match");
    let mut groups = Map::new();
    for (index, name) in pattern.capture_names().enumerate().skip(1) {
        let group = found.get(index).map(|group| group.as_str());
        groups.insert(index.to_string(), json!(group));
        if let Some(name) = name {
            groups.insert(name.to_owned(), json!(group));
        }
    }
    json!({
        "match": whole.as_str(), "start": whole.start() + 1, "finish": whole.end(),
        "groups": groups,
    })
}

/// An element as a table: its name, attributes, own text and child elements.
fn element(node: roxmltree::Node<'_, '_>) -> Value {
    let attributes: Map<String, Value> = (node.attributes())
        .map(|attribute| (attribute.name().to_owned(), json!(attribute.value())))
        .collect();
    let own: String = (node.children())
        .filter(|child| child.is_text())
        .filter_map(|child| child.text())
        .collect();
    json!({
        "name": node.tag_name().name(),
        "attributes": attributes,
        "text": own.trim(),
        "children": node.children().filter(|child| child.is_element()).map(element).collect::<Vec<_>>(),
    })
}

/// The key or the starting block a cipher call names: `name` as text, or `name_base64`.
fn secret(argument: &Value, name: &str) -> Result<Option<Vec<u8>>, String> {
    if let Some(given) = argument[name].as_str() {
        return Ok(Some(given.as_bytes().to_vec()));
    }
    match argument[format!("{name}_base64")].as_str() {
        Some(given) => base64::engine::general_purpose::STANDARD
            .decode(given.trim())
            .map(Some)
            .map_err(string_error),
        None => Ok(None),
    }
}

/// AES in CBC or ECB mode with PKCS#7 padding, with a key of 16, 24 or 32 bytes.
fn aes(argument: &Value, bytes: Vec<u8>, encrypt: bool) -> Result<Vec<u8>, String> {
    use aes::cipher::block_padding::Pkcs7;
    let key = secret(argument, "key")?.ok_or("it takes a key")?;
    let mode = argument["mode"].as_str().unwrap_or("cbc");
    let wrong = |_| "the key, the starting block or the bytes do not fit".to_owned();
    macro_rules! with {
        ($cipher:ty) => {{
            match mode {
                "cbc" => {
                    let iv = secret(argument, "iv")?.ok_or("CBC takes an iv")?;
                    if encrypt {
                        cbc::Encryptor::<$cipher>::new_from_slices(&key, &iv)
                            .map_err(wrong)
                            .map(|cipher| cipher.encrypt_padded_vec_mut::<Pkcs7>(&bytes))
                    } else {
                        cbc::Decryptor::<$cipher>::new_from_slices(&key, &iv)
                            .map_err(wrong)?
                            .decrypt_padded_vec_mut::<Pkcs7>(&bytes)
                            .map_err(|_| "the bytes do not decrypt with this key".to_owned())
                    }
                }
                "ecb" => {
                    let cipher = <$cipher>::new_from_slice(&key).map_err(wrong)?;
                    let mut data = bytes;
                    if encrypt {
                        let pad = 16 - data.len() % 16;
                        data.extend(std::iter::repeat_n(pad as u8, pad));
                    } else if data.is_empty() || data.len() % 16 != 0 {
                        return Err("the bytes are no whole blocks".into());
                    }
                    for block in data.chunks_exact_mut(16) {
                        let block = aes::Block::from_mut_slice(block);
                        if encrypt {
                            cipher.encrypt_block(block);
                        } else {
                            cipher.decrypt_block(block);
                        }
                    }
                    if !encrypt {
                        let pad = usize::from(*data.last().expect("a block"));
                        if pad == 0 || pad > 16 || pad > data.len() {
                            return Err("the bytes do not decrypt with this key".into());
                        }
                        data.truncate(data.len() - pad);
                    }
                    Ok(data)
                }
                // The counter block is the iv, a big-endian number one higher for each block;
                // `offset` starts that many bytes into the stream, as a range read from the
                // middle of a file does. Encrypting and decrypting are the same.
                "ctr" => {
                    let cipher = <$cipher>::new_from_slice(&key).map_err(wrong)?;
                    let iv = secret(argument, "iv")?.ok_or("CTR takes an iv")?;
                    let start: [u8; 16] = iv.try_into().map_err(|_| "a CTR iv is 16 bytes")?;
                    let offset = argument["offset"].as_u64().unwrap_or(0);
                    let mut counter =
                        u128::from_be_bytes(start).wrapping_add(u128::from(offset / 16));
                    let mut skip = (offset % 16) as usize;
                    let mut data = bytes;
                    let mut at = 0;
                    while at < data.len() {
                        let mut block = aes::Block::from(counter.to_be_bytes());
                        cipher.encrypt_block(&mut block);
                        let taken = (16 - skip).min(data.len() - at);
                        for (byte, key) in data[at..at + taken].iter_mut().zip(&block[skip..]) {
                            *byte ^= key;
                        }
                        at += taken;
                        skip = 0;
                        counter = counter.wrapping_add(1);
                    }
                    Ok(data)
                }
                _ => Err("mode is cbc, ecb or ctr".into()),
            }
        }};
    }
    match key.len() {
        16 => with!(aes::Aes128),
        24 => with!(aes::Aes192),
        32 => with!(aes::Aes256),
        _ => Err("an AES key is 16, 24 or 32 bytes".into()),
    }
}

/// The moment a call names: `at` in seconds since 1970, now without it.
fn moment(argument: &Value) -> Result<time::OffsetDateTime, String> {
    let at = match argument["at"].as_f64() {
        Some(at) => (at * 1e9) as i128,
        None => time::OffsetDateTime::now_utc().unix_timestamp_nanos(),
    };
    time::OffsetDateTime::from_unix_timestamp_nanos(at).map_err(string_error)
}

pub(super) fn add(calls: &mut Calls, plugin: &std::sync::Arc<super::Plugin>) {
    // A text of the script in the language in use, from the plugin's `locales` files.
    let weak = std::sync::Arc::downgrade(plugin);
    calls.add("text", "translate", move |argument| {
        let plugin = weak.upgrade();
        async move {
            let text = argument.as_str().ok_or("it takes text")?;
            Ok(json!(plugin.map_or_else(
                || text.to_owned(),
                |plugin| plugin.words(text)
            )))
        }
    });
    calls.add("text", "find", |argument| async move {
        let pattern = pattern(&argument)?;
        Ok((pattern.captures(text(&argument, "text")?))
            .map_or(Value::Null, |found| matched(&pattern, &found)))
    });
    calls.add("text", "find_all", |argument| async move {
        let pattern = pattern(&argument)?;
        Ok((pattern.captures_iter(text(&argument, "text")?))
            .map(|found| matched(&pattern, &found))
            .collect())
    });
    calls.add("text", "replace", |argument| async move {
        let replaced = pattern(&argument)?
            .replace_all(text(&argument, "text")?, text(&argument, "with")?)
            .into_owned();
        Ok(json!(replaced))
    });
    for (name, packs, gzip) in [
        ("deflate", true, false),
        ("inflate", false, false),
        ("gzip", true, true),
        ("gunzip", false, true),
    ] {
        calls.add_bytes("zlib", name, move |argument, bytes| async move {
            let bytes = super::calls::given(&argument, bytes)?;
            // `raw` is a deflate stream without the zlib header around it.
            let raw = argument["raw"].as_bool().unwrap_or(false);
            let mut out = Vec::new();
            let done = match (packs, gzip, raw) {
                (true, true, _) => {
                    let mut packer =
                        flate2::write::GzEncoder::new(&mut out, flate2::Compression::default());
                    packer
                        .write_all(&bytes)
                        .and_then(|()| packer.finish().map(drop))
                }
                (true, false, true) => {
                    let mut packer = flate2::write::DeflateEncoder::new(
                        &mut out,
                        flate2::Compression::default(),
                    );
                    packer
                        .write_all(&bytes)
                        .and_then(|()| packer.finish().map(drop))
                }
                (true, false, false) => {
                    let mut packer =
                        flate2::write::ZlibEncoder::new(&mut out, flate2::Compression::default());
                    packer
                        .write_all(&bytes)
                        .and_then(|()| packer.finish().map(drop))
                }
                (false, true, _) => flate2::read::GzDecoder::new(&bytes[..])
                    .read_to_end(&mut out)
                    .map(drop),
                (false, false, true) => flate2::read::DeflateDecoder::new(&bytes[..])
                    .read_to_end(&mut out)
                    .map(drop),
                (false, false, false) => flate2::read::ZlibDecoder::new(&bytes[..])
                    .read_to_end(&mut out)
                    .map(drop),
            };
            done.map_err(string_error)?;
            Ok(Handed::Bytes(out))
        });
    }
    calls.add("xml", "parse", |argument| async move {
        let document =
            roxmltree::Document::parse(argument.as_str().ok_or("it takes the document as text")?)
                .map_err(string_error)?;
        Ok(element(document.root_element()))
    });
    calls.add("html", "select", |argument| async move {
        let selector =
            scraper::Selector::parse(text(&argument, "select")?).map_err(string_error)?;
        let document = scraper::Html::parse_document(text(&argument, "html")?);
        Ok((document.select(&selector))
            .map(|found| {
                let attributes: Map<String, Value> = (found.value().attrs())
                    .map(|(name, value)| (name.to_owned(), json!(value)))
                    .collect();
                json!({
                    "name": found.value().name(),
                    "attributes": attributes,
                    "text": found.text().collect::<String>(),
                    "html": found.inner_html(),
                })
            })
            .collect())
    });
    for (name, encrypt) in [("encrypt", true), ("decrypt", false)] {
        calls.add_bytes("aes", name, move |argument, bytes| async move {
            let bytes = bytes.ok_or("it takes its options, then the bytes")?;
            aes(&argument, bytes, encrypt).map(Handed::Bytes)
        });
    }
    // Waits that many seconds: what a script does between two looks at something.
    calls.add("time", "sleep", |argument| async move {
        let seconds = (argument.as_f64())
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .ok_or("it takes seconds")?;
        tokio::time::sleep(std::time::Duration::from_secs_f64(seconds)).await;
        Ok(Value::Null)
    });
    calls.add("time", "parse", |argument| async move {
        use time::format_description::well_known::{Iso8601, Rfc2822, Rfc3339};
        let written = argument.as_str().ok_or("it takes a date as text")?.trim();
        let at = time::OffsetDateTime::parse(written, &Rfc3339)
            .or_else(|_| time::OffsetDateTime::parse(written, &Iso8601::DEFAULT))
            .or_else(|_| time::OffsetDateTime::parse(written, &Rfc2822))
            .or_else(|_| {
                // A day alone is its first moment, in UTC.
                time::Date::parse(written, &Iso8601::DEFAULT).map(|day| day.midnight().assume_utc())
            })
            .map_err(|_| "it reads RFC 3339, ISO 8601 and RFC 2822 dates".to_owned())?;
        Ok(json!(at.unix_timestamp_nanos() as f64 / 1e9))
    });
    calls.add("time", "format", |argument| async move {
        use time::format_description::well_known::{Rfc2822, Rfc3339};
        let at = moment(&argument)?;
        let written = match argument["format"].as_str().unwrap_or("rfc3339") {
            "rfc3339" => at.format(&Rfc3339),
            "rfc2822" => at.format(&Rfc2822),
            // Any other is spelled in parts, as `[year]-[month]-[day] [hour]:[minute]`.
            spelled => at.format(
                &time::format_description::parse_borrowed::<2>(spelled).map_err(string_error)?,
            ),
        };
        written.map(Value::String).map_err(string_error)
    });
    calls.add("time", "parts", |argument| async move {
        let mut at = moment(&argument)?;
        if argument["local"].as_bool() == Some(true) {
            let offset = crate::local_time::offset_seconds(at.unix_timestamp());
            at = at.to_offset(time::UtcOffset::from_whole_seconds(offset).map_err(string_error)?);
        }
        Ok(json!({
            "year": at.year(), "month": u8::from(at.month()), "day": at.day(),
            "hour": at.hour(), "minute": at.minute(), "second": at.second(),
            "weekday": at.weekday().number_from_monday(),
            "offset": at.offset().whole_seconds(),
        }))
    });
}
