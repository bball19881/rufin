use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use serde_json::Value;
use tracing::debug;

use crate::{
    LRCLIB, LyricsBundle as Lyrics, LyricsCue, LyricsCueLine, LyricsDocument,
    LyricsLine as LyricLine, LyricsOrigin, LyricsProvider, LyricsRole, LyricsSearchContent,
    LyricsSearchResult, ProvidedLyrics, Provider, normalize_language_tag,
};

const EXTERNAL_LYRICS_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const EXTERNAL_LYRICS_FETCH_CANDIDATES_PER_PROVIDER: usize = 3;
const LRCLIB_RESPONSE_MAX_BYTES: usize = 2 * 1024 * 1024;
const LOCAL_LYRICS_MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LyricsPlan {
    external_providers: Vec<String>,
    allow_external_fallback: bool,
    prefer_server: bool,
    require_word_timing: bool,
    translations: crate::LyricsTranslations,
    preferred_translation_language: String,
}

impl LyricsPlan {
    /// The providers to ask, by id and in order.
    pub fn external_providers(&self) -> &[String] {
        &self.external_providers
    }

    pub const fn allows_external_fallback(&self) -> bool {
        self.allow_external_fallback
    }

    pub const fn prefers_server(&self) -> bool {
        self.prefer_server
    }

    pub const fn translations(&self) -> crate::LyricsTranslations {
        self.translations
    }

    pub const fn requires_word_timing(&self) -> bool {
        self.require_word_timing
    }

    pub fn preferred_translation_language(&self) -> &str {
        &self.preferred_translation_language
    }
}

impl crate::Settings {
    pub fn automatic_lyrics_plan(&self, private_mode: bool, track_id: &str) -> LyricsPlan {
        self.lyrics_plan(private_mode, track_id)
    }

    pub fn configured_lyrics_plan(&self, private_mode: bool, track_id: &str) -> LyricsPlan {
        self.lyrics_plan(private_mode, track_id)
    }

    fn lyrics_plan(&self, private_mode: bool, track_id: &str) -> LyricsPlan {
        let external_enabled =
            self.preferences.external_lyrics_enabled && !self.auto_lyrics_suppressed(track_id);
        let external_network = external_enabled && !private_mode;
        LyricsPlan {
            external_providers: external_enabled
                .then(|| self.preferences.external_lyrics_providers.clone())
                .unwrap_or_default(),
            allow_external_fallback: external_network,
            prefer_server: self.preferences.prefer_server_lyrics,
            require_word_timing: self.preferences.karaoke_mode,
            translations: self.preferences.translations,
            preferred_translation_language: self.preferences.preferred_translation_language.clone(),
        }
    }

    pub fn auto_lyrics_suppressed(&self, track_id: &str) -> bool {
        self.suppressed_auto_lyrics_track_ids
            .iter()
            .any(|stored| stored == track_id)
    }

    pub fn suppress_auto_lyrics(&mut self, track_id: &str) -> bool {
        if self.auto_lyrics_suppressed(track_id) {
            false
        } else {
            self.suppressed_auto_lyrics_track_ids
                .push(track_id.to_string());
            true
        }
    }

    pub fn can_suppress_auto_lyrics(
        &self,
        private_mode: bool,
        track_id: &str,
        origin: Option<LyricsOrigin>,
    ) -> bool {
        origin.is_some_and(|origin| {
            matches!(origin, LyricsOrigin::External(_))
                && self
                    .preferences
                    .external_lyrics_network_allowed(private_mode)
                && !self.auto_lyrics_suppressed(track_id)
        })
    }
}

impl LyricsDocument {
    /// The line timing goes to next: the first with words that has no time yet.
    pub fn next_to_time(&self) -> Option<usize> {
        self.lines
            .iter()
            .position(|line| line.start_millis.is_none() && crate::lyric_line_has_text(line))
    }

    pub fn normalize_timing_and_language(&mut self) {
        self.language = self.language.as_deref().and_then(normalize_language_tag);
        let offset = self.offset_millis;
        for line in &mut self.lines {
            line.start_millis = shifted_lyrics_time(line.start_millis, offset);
            line.end_millis = shifted_lyrics_time(line.end_millis, offset);
            for cue_line in &mut line.cue_lines {
                cue_line.start_millis = shifted_lyrics_time(cue_line.start_millis, offset);
                cue_line.end_millis = shifted_lyrics_time(cue_line.end_millis, offset);
                for cue in &mut cue_line.cues {
                    cue.start_millis =
                        shifted_lyrics_time(Some(cue.start_millis), offset).unwrap_or_default();
                    cue.end_millis = shifted_lyrics_time(cue.end_millis, offset);
                }
            }
        }
        self.offset_millis = 0;
    }
}

impl LyricsDocument {
    /// The lines stretched onto a recording `duration_millis` long, when they were timed to a
    /// song of another length: a sped-up or slowed version of it. Lengths within 3% are the
    /// same recording.
    pub fn fitted_to(&self, duration_millis: u64) -> Option<Self> {
        let length = self.length_millis?;
        if duration_millis == 0 || duration_millis.abs_diff(length) * 100 <= length * 3 {
            return None;
        }
        let scale = |time: u64| {
            u64::try_from(u128::from(time) * u128::from(duration_millis) / u128::from(length))
                .unwrap_or(u64::MAX)
        };
        let mut fitted = self.clone();
        fitted.length_millis = None;
        for line in &mut fitted.lines {
            line.start_millis = line.start_millis.map(scale);
            line.end_millis = line.end_millis.map(scale);
            for cue_line in &mut line.cue_lines {
                cue_line.start_millis = cue_line.start_millis.map(scale);
                cue_line.end_millis = cue_line.end_millis.map(scale);
                for cue in &mut cue_line.cues {
                    cue.start_millis = scale(cue.start_millis);
                    cue.end_millis = cue.end_millis.map(scale);
                }
            }
        }
        Some(fitted)
    }
}

impl Lyrics {
    /// The lyrics with one line of the document like `shown` changed by `edit`; none where
    /// there is no such line or `edit` changes nothing. An edited time is a time on this
    /// recording, which no length stretches.
    fn edited(
        &self,
        shown: &LyricsDocument,
        edit: impl FnOnce(&mut LyricsDocument) -> Option<()>,
    ) -> Option<Self> {
        let mut edited = self.clone();
        let document = edited
            .documents_mut()
            .iter_mut()
            .find(|document| document.role == shown.role && document.language == shown.language)?;
        edit(document)?;
        document.length_millis = None;
        Some(edited)
    }

    /// The lyrics with a line of the document like `shown` starting at `millis`: the line at
    /// `line`, or else the next one to time.
    pub fn stamped(
        &self,
        shown: &LyricsDocument,
        line: Option<usize>,
        millis: u64,
    ) -> Option<Self> {
        self.edited(shown, |document| {
            let index = line.or_else(|| document.next_to_time())?;
            document.lines.get_mut(index)?.start_millis = Some(millis);
            Some(())
        })
    }

    /// The lyrics with the next word of a line of the document like `shown` starting at
    /// `millis`: it ends the word before it, and starts the line when it is the first.
    pub fn stamped_word(&self, shown: &LyricsDocument, line: usize, millis: u64) -> Option<Self> {
        self.edited(shown, |document| {
            let line = document.lines.get_mut(line)?;
            if line.cue_lines.is_empty() {
                line.cue_lines.push(LyricsCueLine {
                    text: line.text.clone(),
                    start_millis: None,
                    end_millis: None,
                    agent_id: None,
                    cues: Vec::new(),
                });
            }
            let cue_line = line.cue_lines.first_mut()?;
            let after = cue_line.cues.last().map_or(0, |cue| cue.byte_end_exclusive);
            let (start, word) = words(&cue_line.text).find(|(start, _)| *start >= after)?;
            if let Some(last) = cue_line.cues.last_mut() {
                last.end_millis.get_or_insert(millis);
            }
            cue_line.cues.push(LyricsCue {
                text: word.to_string(),
                start_millis: millis,
                end_millis: None,
                byte_start: start,
                byte_end_exclusive: start + word.len(),
            });
            cue_line.start_millis.get_or_insert(millis);
            line.start_millis.get_or_insert(millis);
            Some(())
        })
    }

    /// The lyrics with a line of the document like `shown` starting at `millis`, its words
    /// moving with it; none takes its time away, its words' times too.
    pub fn with_line_start(
        &self,
        shown: &LyricsDocument,
        line: usize,
        millis: Option<u64>,
    ) -> Option<Self> {
        self.edited(shown, |document| {
            let line = document.lines.get_mut(line)?;
            let Some(millis) = millis else {
                line.start_millis = None;
                line.end_millis = None;
                line.cue_lines.clear();
                return Some(());
            };
            let moved = |time: u64| {
                let shift = i128::from(millis) - i128::from(line.start_millis.unwrap_or(millis));
                u64::try_from(i128::from(time) + shift).unwrap_or_default()
            };
            for cue_line in &mut line.cue_lines {
                cue_line.start_millis = cue_line.start_millis.map(moved);
                cue_line.end_millis = cue_line.end_millis.map(moved);
                for cue in &mut cue_line.cues {
                    cue.start_millis = moved(cue.start_millis);
                    cue.end_millis = cue.end_millis.map(moved);
                }
            }
            line.end_millis = line.end_millis.map(moved);
            line.start_millis = Some(millis);
            Some(())
        })
    }

    /// The lyrics stretched onto a recording `duration_millis` long, when any of their
    /// documents was timed to a song of another length.
    pub fn fitted_to(&self, duration_millis: u64) -> Option<Self> {
        let crate::LyricsContent::Documents(documents) = &self.content else {
            return None;
        };
        let fitted = documents
            .iter()
            .map(|document| document.fitted_to(duration_millis))
            .collect::<Vec<_>>();
        fitted.iter().any(Option::is_some).then(|| Self {
            origin: self.origin.clone(),
            content: crate::LyricsContent::Documents(
                fitted
                    .into_iter()
                    .zip(documents)
                    .map(|(fitted, document)| fitted.unwrap_or_else(|| document.clone()))
                    .collect(),
            ),
        })
    }
}

/// The words of a line with where each starts.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_whitespace()
        .map(move |word| (word.as_ptr() as usize - text.as_ptr() as usize, word))
}

fn shifted_lyrics_time(time: Option<u64>, offset_millis: i64) -> Option<u64> {
    time.map(|time| {
        if offset_millis >= 0 {
            time.saturating_sub(offset_millis.unsigned_abs())
        } else {
            time.saturating_add(offset_millis.unsigned_abs())
        }
    })
}

pub fn cached_lyrics_allowed(lyrics: &Lyrics, plan: &LyricsPlan, cue_track: bool) -> bool {
    let allowed = match &lyrics.origin {
        LyricsOrigin::Local | LyricsOrigin::Native => true,
        LyricsOrigin::External(provider) => plan.external_providers.contains(provider),
    };
    allowed && !(cue_track && lyrics.origin == LyricsOrigin::Local)
}

fn lyrics_from_text_content(origin: LyricsOrigin, content: &str) -> Lyrics {
    if content_marks_instrumental(content) {
        return Lyrics::instrumental(origin);
    }
    Lyrics::from_documents(origin, vec![document_from_text(content)])
}

/// A text's lines, read as LRC where it is and as plain lines where it is not.
fn document_from_text(content: &str) -> LyricsDocument {
    let mut offset_millis = 0;
    let mut length_millis = None;
    let mut lines = Vec::new();
    for line in content.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if let Some(value) = lrc_tag_value(line, "offset") {
            offset_millis = value.trim_start_matches('+').parse().unwrap_or_default();
        } else if let Some(value) = lrc_tag_value(line, "length") {
            length_millis = parse_lrc_time(value).filter(|length| *length > 0);
        } else {
            lines.extend(lyric_lines_from_text(line));
        }
    }
    sort_timed_lines(&mut lines);
    let mut document = LyricsDocument {
        role: LyricsRole::Original,
        language: None,
        offset_millis,
        length_millis,
        label: None,
        subtitle_file: None,
        lines,
        agents: Vec::new(),
    };
    document.normalize_timing_and_language();
    document
}

/// What a plugin answered, as lyrics from `origin`: a lyrics provider's, or a music service's
/// own for one of its tracks.
pub fn lyrics_from_provided(origin: LyricsOrigin, provided: ProvidedLyrics) -> Option<Lyrics> {
    let texts = match provided {
        ProvidedLyrics::Instrumental => return Some(Lyrics::instrumental(origin)),
        ProvidedLyrics::Texts(texts) => texts,
    };
    let mut documents = Vec::new();
    for text in texts {
        if text.role == LyricsRole::Original && content_marks_instrumental(&text.text) {
            return Some(Lyrics::instrumental(origin));
        }
        let mut document = document_from_text(&text.text);
        document.role = text.role;
        if let Some(language) = text.language.as_deref().and_then(normalize_language_tag) {
            document.language = Some(language);
        }
        documents.push(document);
    }
    lyrics_with_displayable_content(Lyrics::from_documents(origin, documents))
}

/// Puts lines that each have a time in the order they are sung: a line sung more than once
/// is written once with each of its times.
fn sort_timed_lines(lines: &mut [LyricLine]) {
    if lines.iter().all(|line| line.start_millis.is_some()) {
        lines.sort_by_key(|line| line.start_millis);
    }
}

pub fn lyrics_with_displayable_content(mut lyrics: Lyrics) -> Option<Lyrics> {
    if lyrics.is_instrumental() {
        return Some(lyrics);
    }
    lyrics
        .documents_mut()
        .retain(|document| !document.lines.is_empty());
    (!lyrics.documents().is_empty()).then_some(lyrics)
}

fn content_marks_instrumental(content: &str) -> bool {
    let has_marker = content.lines().any(|line| {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        lrc_tag_value(trimmed, "au").is_some_and(|value| value.eq_ignore_ascii_case("instrumental"))
    });
    has_marker
        && !content
            .lines()
            .flat_map(lyric_lines_from_text)
            .any(|line| !line.text.trim().is_empty())
}

fn lrc_tag_value<'a>(line: &'a str, tag: &str) -> Option<&'a str> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let (name, value) = inner.split_once(':')?;
    name.trim()
        .eq_ignore_ascii_case(tag)
        .then_some(value.trim())
}

/// A text line's lyric lines: one for each time it starts with, or one without a time.
fn lyric_lines_from_text(line: &str) -> Vec<LyricLine> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut starts = Vec::new();
    let mut text = trimmed;
    while let Some((start_millis, rest)) = parse_lrc_timestamp(text) {
        starts.push(start_millis);
        text = rest;
    }
    if starts.is_empty() {
        if lrc_markup_line(trimmed) {
            return Vec::new();
        }
        return vec![LyricLine {
            text: trimmed.to_string(),
            start_millis: None,
            end_millis: None,
            cue_lines: Vec::new(),
        }];
    }
    starts
        .into_iter()
        .map(|start_millis| {
            let (text, cue_lines) = parse_inline_cues(text, start_millis);
            LyricLine {
                text,
                start_millis: Some(start_millis),
                end_millis: None,
                cue_lines,
            }
        })
        .collect()
}

/// Whether a line without a time is LRC markup rather than words: an ID tag such as
/// `[ar:Artist]`, or a time this parser does not read, such as `[01:02:03:04]`. Other bracketed
/// text, such as `[Chorus]` or `[Intro] la la`, is words.
fn lrc_markup_line(line: &str) -> bool {
    const ID_TAGS: &[&str] = &[
        "ti", "ar", "al", "au", "by", "length", "offset", "re", "tool", "ve", "lang",
    ];
    line.strip_prefix('[')
        .and_then(|rest| rest.split_once(':'))
        .is_some_and(|(minutes, _)| {
            !minutes.is_empty() && minutes.bytes().all(|byte| byte.is_ascii_digit())
        })
        || ID_TAGS.iter().any(|tag| lrc_tag_value(line, tag).is_some())
}

fn parse_lrc_timestamp(line: &str) -> Option<(u64, &str)> {
    let timestamp_end = line.find(']')?;
    Some((
        parse_lrc_time(line.get(1..timestamp_end)?)?,
        line.get(timestamp_end + 1..)?.trim(),
    ))
}

fn fraction_to_millis(fraction: &str) -> Option<u64> {
    let mut millis = 0_u64;
    for (index, character) in fraction.chars().take(3).enumerate() {
        let digit = u64::from(character.to_digit(10)?);
        millis += digit
            * match index {
                0 => 100,
                1 => 10,
                _ => 1,
            };
    }
    Some(millis)
}

fn parse_inline_cues(text: &str, line_start_millis: u64) -> (String, Vec<LyricsCueLine>) {
    let stamps = text
        .match_indices('<')
        .filter_map(|(tag_start, _)| {
            let rest = text.get(tag_start + 1..)?;
            let close = rest.find('>')?;
            let millis = parse_lrc_time(rest.get(..close)?)?;
            Some((tag_start, tag_start + close + 2, millis))
        })
        .collect::<Vec<_>>();
    let Some(first) = stamps.first() else {
        return (text.to_string(), Vec::new());
    };

    let mut display = String::new();
    let mut cues = Vec::new();
    if let Some(prefix) = text.get(..first.0).filter(|prefix| !prefix.is_empty()) {
        display.push_str(prefix);
        cues.push(LyricsCue {
            text: prefix.to_string(),
            start_millis: line_start_millis,
            end_millis: Some(first.2),
            byte_start: 0,
            byte_end_exclusive: display.len(),
        });
    }
    for (index, (_, content_start, start_millis)) in stamps.iter().copied().enumerate() {
        let content_end = stamps.get(index + 1).map_or(text.len(), |next| next.0);
        let Some(content) = text
            .get(content_start..content_end)
            .filter(|content| !content.is_empty())
        else {
            continue;
        };
        let byte_start = display.len();
        display.push_str(content);
        cues.push(LyricsCue {
            text: content.to_string(),
            start_millis,
            end_millis: stamps.get(index + 1).map(|next| next.2),
            byte_start,
            byte_end_exclusive: display.len(),
        });
    }
    if cues.is_empty() {
        return (text.to_string(), Vec::new());
    }
    (
        display.clone(),
        vec![LyricsCueLine {
            text: display,
            start_millis: Some(line_start_millis),
            end_millis: cues.last().and_then(|cue| cue.end_millis),
            agent_id: None,
            cues,
        }],
    )
}

/// A lyrics time as the editor shows it: `01:02.50`.
#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn lyrics_time_text(millis: u64) -> String {
    format!(
        "{:02}:{:02}.{:02}",
        millis / 60_000,
        millis / 1_000 % 60,
        millis % 1_000 / 10
    )
}

/// How many lines of lyrics text have words but no time yet.
#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn untimed_lyrics_lines(text: &str) -> u32 {
    lyrics_from_edited_text(text)
        .and_then(|lyrics| {
            let document = lyrics.documents().first()?;
            let untimed = document
                .lines
                .iter()
                .filter(|line| line.start_millis.is_none() && crate::lyric_line_has_text(line));
            u32::try_from(untimed.count()).ok()
        })
        .unwrap_or_default()
}

/// A lyrics time typed as `1:02.5`, `01:02.50`, `1:02` or with hours, `1:01:02.5`; none for
/// other text.
#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn parse_lyrics_time(text: &str) -> Option<u64> {
    parse_lrc_time(text.trim())
}

/// An LRC time, `mm:ss.xx` or with hours as Navidrome reads it, `hh:mm:ss.xx`.
fn parse_lrc_time(timestamp: &str) -> Option<u64> {
    let (minutes, seconds) = timestamp.rsplit_once(':')?;
    let minutes = match minutes.split_once(':') {
        Some((hours, minutes)) => hours.parse::<u64>().ok()? * 60 + minutes.parse::<u64>().ok()?,
        None => minutes.parse::<u64>().ok()?,
    };
    let (seconds, fraction) = seconds
        .split_once('.')
        .map(|(seconds, fraction)| (seconds, Some(fraction)))
        .unwrap_or((seconds, None));
    let fraction_millis = match fraction {
        Some(fraction) => fraction_to_millis(fraction)?,
        None => 0,
    };
    Some((minutes * 60 + seconds.parse::<u64>().ok()?) * 1_000 + fraction_millis)
}

fn inline_search_content(
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
) -> LyricsSearchContent {
    if synced_lyrics
        .as_deref()
        .is_some_and(|lyrics| !lyrics.trim().is_empty())
        || plain_lyrics
            .as_deref()
            .is_some_and(|lyrics| !lyrics.trim().is_empty())
    {
        LyricsSearchContent::Inline {
            synced_lyrics,
            plain_lyrics,
        }
    } else {
        LyricsSearchContent::Unavailable
    }
}

fn lrclib_result(value: &Value) -> Option<LyricsSearchResult> {
    let id = value["id"].as_u64()?.to_string();
    let track_name = value["trackName"]
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .or_else(|| value["name"].as_str())
        .unwrap_or_default()
        .to_owned();
    Some(LyricsSearchResult {
        provider: LRCLIB.to_owned(),
        provider_name: Lrclib.name().to_owned(),
        id,
        track_name,
        artist_name: value["artistName"].as_str().unwrap_or_default().to_owned(),
        album_name: value["albumName"].as_str().unwrap_or_default().to_owned(),
        duration_seconds: value["duration"].as_f64().unwrap_or_default().round() as u32,
        content: if value["instrumental"].as_bool() == Some(true) {
            LyricsSearchContent::Instrumental
        } else {
            inline_search_content(
                value["syncedLyrics"].as_str().map(str::to_owned),
                value["plainLyrics"].as_str().map(str::to_owned),
            )
        },
    })
}
pub(crate) async fn lrclib_search(
    artist_name: &str,
    track_name: &str,
) -> Result<Vec<LyricsSearchResult>, String> {
    lrclib_search_priority_urls(
        lrclib_search_urls(artist_name, track_name)?,
        artist_name,
        track_name,
    )
    .await
}
pub(crate) async fn lrclib_automatic_search(
    artist_name: &str,
    track_name: &str,
) -> Result<Vec<LyricsSearchResult>, String> {
    lrclib_search_with_urls(
        lrclib_search_urls(artist_name, track_name)?,
        artist_name,
        track_name,
    )
    .await
}
/// What lyrics without timing count as farther than timed ones of a near match.
const UNTIMED_PENALTY: u16 = 8;
/// How many searches one provider is asked for one song.
const LOOKUP_QUERIES: usize = 4;
/// How far apart, in seconds, two versions of one song can be for one's lyrics to fit the
/// other.
const SAME_VERSION_SECONDS: u32 = 10;
/// How far apart, in seconds, two recordings of one song can be in length.
const SAME_LENGTH_SECONDS: u32 = 2;

/// What a song is looked up by: every name its title and its artists go by, the first the one
/// its tags give, and its length.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LyricsLookup {
    titles: Vec<String>,
    /// The titles without what marks their version: another version's name.
    plain_titles: Vec<String>,
    artists: Vec<String>,
    duration_seconds: u32,
}
impl LyricsLookup {
    /// A lookup by a title and an artist credit. The title also goes by its name without a
    /// version, and the credit by each artist it names: a provider that lists a song under one
    /// of its artists, or its plain title, finds it too.
    pub fn from_search(artist_name: &str, track_name: &str, duration_seconds: u32) -> Self {
        let mut lookup = Self {
            titles: Vec::new(),
            plain_titles: Vec::new(),
            artists: Vec::new(),
            duration_seconds,
        };
        lookup.add_names([track_name], [artist_name]);
        lookup
    }

    /// Adds further names the song goes by, such as its title in another script, and further
    /// names of its artists.
    pub fn with_names<'a>(
        mut self,
        titles: impl IntoIterator<Item = &'a str>,
        artists: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        self.add_names(titles, artists);
        self
    }

    fn add_names<'a>(
        &mut self,
        titles: impl IntoIterator<Item = &'a str>,
        artists: impl IntoIterator<Item = &'a str>,
    ) {
        let add = |names: &mut Vec<String>, name: &str| {
            let name = name.trim();
            let key = names::name_key(name);
            if !key.is_empty() && !names.iter().any(|known| names::name_key(known) == key) {
                names.push(name.to_owned());
            }
        };
        for title in titles {
            add(&mut self.titles, title);
        }
        for title in self.titles.clone() {
            let plain = names::base_title(&title);
            if names::name_key(plain) != names::name_key(&title) {
                add(&mut self.plain_titles, plain);
            }
        }
        for artist in artists {
            add(&mut self.artists, artist);
            for credited in names::credit_artists(artist) {
                add(&mut self.artists, &credited);
            }
        }
    }

    /// The searches to make, the likeliest first: the names the tags give, then each other
    /// name of the artist and of the title in turn.
    fn queries(&self) -> Vec<(String, String)> {
        let none = [String::new()];
        let artists = if self.artists.is_empty() {
            &none[..]
        } else {
            &self.artists
        };
        let titles = self
            .titles
            .iter()
            .chain(&self.plain_titles)
            .cloned()
            .collect::<Vec<_>>();
        let titles = if titles.is_empty() {
            &none[..]
        } else {
            &titles
        };
        let mut pairs = (0..artists.len())
            .flat_map(|artist| (0..titles.len()).map(move |title| (artist, title)))
            .collect::<Vec<_>>();
        pairs.sort_by_key(|(artist, title)| (artist + title, *title));
        pairs
            .into_iter()
            .map(|(artist, title)| (artists[artist].clone(), titles[title].clone()))
            .filter(|(artist, title)| !artist.is_empty() || !title.is_empty())
            .take(LOOKUP_QUERIES)
            .collect()
    }

    /// How far `title` is from the closest name the song's title goes by, its name without
    /// a version among them.
    fn title_score(&self, title: &str) -> u16 {
        self.titles
            .iter()
            .chain(&self.plain_titles)
            .map(|name| text_match_score(name, title))
            .min()
            .unwrap_or(0)
    }

    /// Whether a result is of another version of the song that is not about as long: one
    /// closer to the title without its version, such as the song a long remix was made of.
    /// Its lyrics would be timed for another arrangement, or marked as having none.
    fn another_arrangement(&self, result: &LyricsSearchResult) -> bool {
        self.duration_seconds > 0
            && result.duration_seconds > 0
            && self.duration_seconds.abs_diff(result.duration_seconds) > SAME_VERSION_SECONDS
            && {
                let closest = |names: &[String]| {
                    names
                        .iter()
                        .map(|name| text_match_score(name, &result.track_name))
                        .min()
                };
                closest(&self.plain_titles)
                    .is_some_and(|plain| closest(&self.titles).is_none_or(|given| plain < given))
            }
    }

    /// How far `artist` is from the closest name the song's artists go by.
    fn artist_score(&self, artist: &str) -> u16 {
        self.artists
            .iter()
            .map(|name| text_match_score(name, artist))
            .min()
            .unwrap_or(0)
    }

    /// Whether a result of the same title is as long as the song: the same recording, whoever
    /// the provider credits it to.
    fn same_recording(&self, result: &LyricsSearchResult) -> bool {
        self.duration_seconds > 0
            && result.duration_seconds > 0
            && self.duration_seconds.abs_diff(result.duration_seconds) <= SAME_LENGTH_SECONDS
            && self
                .titles
                .iter()
                .chain(&self.plain_titles)
                .any(|title| names::name_key(title) == names::name_key(&result.track_name))
    }
}
pub async fn search_lyrics(
    providers: &[Provider],
    artist_name: &str,
    track_name: &str,
) -> Result<Vec<LyricsSearchResult>, String> {
    let lookup = LyricsLookup::from_search(artist_name, track_name, 0);
    let mut results = Vec::new();
    let mut errors = Vec::new();
    let mut had_success = false;
    let batches = futures_util::future::join_all(
        providers
            .iter()
            .map(|provider| external_provider_search_for_lookup(provider, &lookup, false)),
    )
    .await;
    for (provider, result) in providers.iter().zip(batches) {
        match result {
            Ok(mut batch) => {
                had_success = true;
                filter_external_results_for_lookup(&mut batch, &lookup);
                order_external_provider_results(&mut batch, &lookup);
                results.extend(batch);
            }
            Err(error) => errors.push(format!("{}: {error}", provider.name())),
        }
    }
    if !had_success && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    Ok(results)
}
pub async fn external_best_lyrics(
    lookup: &LyricsLookup,
    providers: &[Provider],
    require_word_timing: bool,
    translations: crate::LyricsTranslations,
    preferred_translation_language: &str,
    has_existing_lyrics: bool,
) -> Result<Option<Lyrics>, String> {
    let mut results = Vec::new();
    let mut errors = Vec::new();
    let mut had_success = false;
    let batches = futures_util::future::join_all(
        providers
            .iter()
            .map(|provider| external_best_lyrics_for_provider(lookup, provider)),
    )
    .await;
    for (provider, result) in providers.iter().zip(batches) {
        match result {
            Ok(batch) => {
                had_success = true;
                results.extend(batch);
            }
            Err(error) => errors.push(format!("{}: {error}", provider.name())),
        }
    }
    dedupe_external_results(&mut results);
    if results.is_empty() {
        if !had_success && !errors.is_empty() {
            return Err(errors.join("; "));
        }
        return Ok(None);
    }
    filter_external_results_for_lookup(&mut results, &lookup);
    if results.is_empty() {
        return Ok(None);
    }
    order_external_results(&mut results, &lookup, providers);
    let selection = crate::UserPreferences {
        karaoke_mode: require_word_timing,
        translations,
        preferred_translation_language: preferred_translation_language.to_string(),
        ..crate::UserPreferences::default()
    };
    Ok(select_external_lyrics(providers, results, &selection, has_existing_lyrics).await)
}

async fn select_external_lyrics(
    providers: &[Provider],
    results: Vec<LyricsSearchResult>,
    selection: &crate::UserPreferences,
    has_existing_lyrics: bool,
) -> Option<Lyrics> {
    let mut fallback = None;
    let mut fallback_satisfies_selection = false;
    let mut deferred_attempts = HashMap::<String, usize>::new();
    for result in results {
        if matches!(result.content, LyricsSearchContent::Deferred) {
            let attempts = deferred_attempts
                .entry(result.provider.clone())
                .or_default();
            if *attempts >= EXTERNAL_LYRICS_FETCH_CANDIDATES_PER_PROVIDER {
                continue;
            }
            *attempts += 1;
        }
        match lyrics_from_search_result(providers, &result).await {
            Ok(Some(lyrics)) if lyrics.is_instrumental() => {
                if !has_existing_lyrics && fallback.is_none() {
                    return Some(lyrics);
                }
            }
            Ok(Some(lyrics)) => {
                let satisfies_selection =
                    !selection.translations.wanted() || lyrics.has_preferred_translation(selection);
                let has_word_timing = lyrics
                    .selected_document(selection)
                    .is_some_and(LyricsDocument::has_word_timing);
                if satisfies_selection && (!selection.karaoke_mode || has_word_timing) {
                    return Some(lyrics);
                }
                if fallback.is_none() || satisfies_selection && !fallback_satisfies_selection {
                    fallback = Some(lyrics);
                    fallback_satisfies_selection = satisfies_selection;
                }
            }
            Ok(None) => {}
            Err(error) => {
                debug!(provider = %result.provider, %error, "could not fetch lyric candidate")
            }
        }
    }
    fallback
}
async fn external_best_lyrics_for_provider(
    lookup: &LyricsLookup,
    provider: &Provider,
) -> Result<Vec<LyricsSearchResult>, String> {
    let mut results = Vec::new();
    if let Some(result) = provider.exact(lookup).await? {
        results.push(result);
    }
    results.extend(external_provider_search_for_lookup(provider, lookup, true).await?);
    dedupe_external_results(&mut results);
    Ok(results)
}
fn filter_external_results_for_lookup(
    results: &mut Vec<LyricsSearchResult>,
    lookup: &LyricsLookup,
) {
    results.retain(|result| external_result_matches_lookup(result, lookup));
}
/// Whether a result is the song: its title is one the song goes by, and so is its artist, or
/// it is the same recording by its length.
fn external_result_matches_lookup(result: &LyricsSearchResult, lookup: &LyricsLookup) -> bool {
    lookup.title_score(&result.track_name) <= 70
        && !lookup.another_arrangement(result)
        && (lookup.artists.is_empty()
            || lookup.artist_score(&result.artist_name) <= 80
            || lookup.same_recording(result))
}
async fn lrclib_exact_result(lookup: &LyricsLookup) -> Result<Option<LyricsSearchResult>, String> {
    let Some((artist_name, track_name)) = lookup.queries().into_iter().next() else {
        return Ok(None);
    };
    let Some(url) = lrclib_get_url(&artist_name, &track_name, lookup.duration_seconds)? else {
        return Ok(None);
    };
    lrclib_fetch_get(external_lyrics_client()?, url).await
}
/// A provider's results for a song: its searches in turn until one finds the song, and where
/// none does, one by its title alone, for a provider that credits it to someone else.
async fn external_provider_search_for_lookup(
    provider: &Provider,
    lookup: &LyricsLookup,
    automatic: bool,
) -> Result<Vec<LyricsSearchResult>, String> {
    let mut queries = lookup.queries();
    if automatic
        && lookup.duration_seconds > 0
        && let Some(title) = lookup.titles.first()
    {
        queries.push((String::new(), title.clone()));
    }
    let mut results = Vec::new();
    let mut errors = Vec::new();
    let mut had_success = queries.is_empty();
    for (artist_name, track_name) in queries {
        match provider.search(&artist_name, &track_name, automatic).await {
            Ok(batch) => {
                had_success = true;
                results.extend(batch);
            }
            Err(error) => errors.push(error),
        }
        // An automatic lookup takes the first search that finds the song; a search the user
        // makes shows what every one finds.
        if automatic
            && results
                .iter()
                .any(|result| external_result_matches_lookup(result, lookup))
        {
            break;
        }
    }
    if !had_success && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    dedupe_external_results(&mut results);
    Ok(results)
}

fn dedupe_external_results(results: &mut Vec<LyricsSearchResult>) {
    let mut seen = HashSet::new();
    results.retain(|result| seen.insert((result.provider.clone(), result.id.clone())));
}

/// LRCLIB: it looks a song up directly by its names and length, and searches.
pub struct Lrclib;

impl LyricsProvider for Lrclib {
    fn id(&self) -> &str {
        LRCLIB
    }

    fn name(&self) -> &str {
        "LRCLIB"
    }

    fn search<'a>(
        &'a self,
        artist_name: &'a str,
        track_name: &'a str,
        automatic: bool,
    ) -> BoxFuture<'a, Result<Vec<LyricsSearchResult>, String>> {
        Box::pin(async move {
            if automatic {
                lrclib_automatic_search(artist_name, track_name).await
            } else {
                lrclib_search(artist_name, track_name).await
            }
        })
    }

    fn exact<'a>(
        &'a self,
        lookup: &'a LyricsLookup,
    ) -> BoxFuture<'a, Result<Option<LyricsSearchResult>, String>> {
        Box::pin(lrclib_exact_result(lookup))
    }
}

fn external_lyrics_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(EXTERNAL_LYRICS_REQUEST_TIMEOUT)
                .user_agent(format!("Rufin/{}", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

async fn fetch_text(
    client: &reqwest::Client,
    url: reqwest::Url,
    context: &str,
) -> Result<String, String> {
    let response = send_get(client, url, context)
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("{context} failed: {error}"))?;
    read_response_text_bounded(response, LRCLIB_RESPONSE_MAX_BYTES, context)
        .await
        .map_err(|error| format!("{context} failed: {error}"))
}

async fn send_get(
    client: &reqwest::Client,
    url: reqwest::Url,
    context: &str,
) -> Result<reqwest::Response, reqwest::Error> {
    debug!(
        service = "lyrics",
        method = "GET",
        public_url = %url,
        %context,
        "sending remote request"
    );
    let started = Instant::now();
    let response = client.get(url).send().await?;
    debug!(
        service = "lyrics",
        method = "GET",
        status = response.status().as_u16(),
        elapsed_ms = started.elapsed().as_millis(),
        %context,
        "received remote response"
    );
    Ok(response)
}
async fn lrclib_search_with_urls(
    urls: Vec<reqwest::Url>,
    artist_name: &str,
    track_name: &str,
) -> Result<Vec<LyricsSearchResult>, String> {
    let client = external_lyrics_client()?;
    let mut results = Vec::new();
    let mut seen = HashSet::new();
    let mut had_success = false;
    let mut errors = Vec::new();
    for url in urls {
        match lrclib_fetch_search(client, url).await {
            Ok(batch) => {
                debug!(results = batch.len(), "received LRCLIB lyric search batch");
                had_success = true;
                for result in batch {
                    if seen.insert(result.id.clone()) {
                        results.push(result);
                    }
                }
            }
            Err(error) => errors.push(error),
        }
    }
    if !had_success && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    order_lrclib_results(&mut results, artist_name, track_name);
    Ok(results)
}
async fn lrclib_search_priority_urls(
    urls: Vec<reqwest::Url>,
    artist_name: &str,
    track_name: &str,
) -> Result<Vec<LyricsSearchResult>, String> {
    if urls.is_empty() {
        return Ok(Vec::new());
    }
    let client = external_lyrics_client()?;
    let mut errors = Vec::new();
    let mut had_success = false;
    for url in urls {
        match lrclib_fetch_search(client, url).await {
            Ok(mut results) => {
                debug!(
                    results = results.len(),
                    "received LRCLIB lyric search batch"
                );
                had_success = true;
                if !results.is_empty() {
                    order_lrclib_results(&mut results, artist_name, track_name);
                    return Ok(results);
                }
            }
            Err(error) => errors.push(error),
        }
    }
    if had_success {
        Ok(Vec::new())
    } else {
        Err(errors.join("; "))
    }
}
/// The lyrics of a search result. One whose search did not carry them is fetched from its
/// provider, when that is among `providers`.
pub async fn lyrics_from_search_result(
    providers: &[Provider],
    result: &LyricsSearchResult,
) -> Result<Option<Lyrics>, String> {
    let origin = LyricsOrigin::External(result.provider.clone());
    match &result.content {
        LyricsSearchContent::Instrumental => Ok(Some(Lyrics::instrumental(origin))),
        LyricsSearchContent::Unavailable => Ok(None),
        LyricsSearchContent::Inline { .. } => {
            Ok(lyrics_result_content(result).and_then(|content| {
                lyrics_with_displayable_content(lyrics_from_text_content(origin, content))
            }))
        }
        LyricsSearchContent::Deferred => {
            let Some(provider) = providers
                .iter()
                .find(|provider| provider.id() == result.provider)
            else {
                return Ok(None);
            };
            Ok(provider
                .fetch(&result.id)
                .await?
                .and_then(|provided| lyrics_from_provided(origin, provided)))
        }
    }
}
pub(crate) fn lrclib_get_url(
    artist_name: &str,
    track_name: &str,
    duration_seconds: u32,
) -> Result<Option<reqwest::Url>, String> {
    let artist_name = artist_name.trim();
    let track_name = track_name.trim();
    if artist_name.is_empty() || track_name.is_empty() {
        return Ok(None);
    }
    let mut url =
        reqwest::Url::parse("https://lrclib.net/api/get").map_err(|error| error.to_string())?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("track_name", track_name);
        query.append_pair("artist_name", artist_name);
        if duration_seconds > 0 {
            query.append_pair("duration", &duration_seconds.to_string());
        }
    }
    Ok(Some(url))
}
pub(crate) async fn lrclib_fetch_get(
    client: &reqwest::Client,
    url: reqwest::Url,
) -> Result<Option<LyricsSearchResult>, String> {
    let response = match send_get(client, url, "Lyric lookup").await {
        Ok(response) => response,
        Err(error) => return Err(format!("Lyric lookup failed: {error}")),
    };
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let response = response
        .error_for_status()
        .map_err(|error| format!("Lyric lookup failed: {error}"))?;
    let body = read_response_text_bounded(response, LRCLIB_RESPONSE_MAX_BYTES, "Lyric lookup")
        .await
        .map_err(|error| format!("Lyric lookup failed: {error}"))?;
    parse_lrclib_get_body(&body).map(Some)
}
pub(crate) fn parse_lrclib_get_body(body: &str) -> Result<LyricsSearchResult, String> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| format!("Lyric lookup returned invalid data: {error}"))?;
    lrclib_result(&value).ok_or_else(|| "Lyric lookup has no result identity".to_owned())
}
pub(crate) fn lrclib_search_urls(
    artist_name: &str,
    track_name: &str,
) -> Result<Vec<reqwest::Url>, String> {
    let artist_name = artist_name.trim();
    let track_name = track_name.trim();
    let combined_query = [track_name, artist_name]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let combined_query = names::name_words(&combined_query);
    let mut urls = Vec::new();
    if !artist_name.is_empty() && !track_name.is_empty() {
        let mut field_url = lrclib_search_base_url()?;
        {
            let mut query = field_url.query_pairs_mut();
            query.append_pair("track_name", track_name);
            query.append_pair("artist_name", artist_name);
        }
        push_unique_lrclib_search_url(&mut urls, field_url);
    }
    if !combined_query.is_empty() {
        let mut url = lrclib_search_base_url()?;
        url.query_pairs_mut().append_pair("q", &combined_query);
        push_unique_lrclib_search_url(&mut urls, url);
    }
    if !track_name.is_empty()
        && let Some(short_artist_query) = shortened_artist_query(artist_name)
    {
        let short_query = names::name_words(&format!("{track_name} {short_artist_query}"));
        if !short_query.is_empty() {
            let mut url = lrclib_search_base_url()?;
            url.query_pairs_mut().append_pair("q", &short_query);
            push_unique_lrclib_search_url(&mut urls, url);
        }
    }
    Ok(urls)
}
fn shortened_artist_query(artist_name: &str) -> Option<String> {
    let normalized = names::name_words(artist_name);
    let mut tokens = normalized.split_whitespace().collect::<Vec<_>>();
    if tokens.len() < 2 {
        return None;
    }
    tokens.pop();
    Some(tokens.join(" "))
}
fn push_unique_lrclib_search_url(urls: &mut Vec<reqwest::Url>, url: reqwest::Url) {
    if urls
        .iter()
        .all(|existing| existing.as_str() != url.as_str())
    {
        urls.push(url);
    }
}
pub(crate) fn lrclib_search_base_url() -> Result<reqwest::Url, String> {
    reqwest::Url::parse("https://lrclib.net/api/search").map_err(|error| error.to_string())
}
pub(crate) async fn lrclib_fetch_search(
    client: &reqwest::Client,
    url: reqwest::Url,
) -> Result<Vec<LyricsSearchResult>, String> {
    let body = fetch_text(client, url, "Lyric search").await?;
    parse_lrclib_search_body(&body)
}
pub(crate) fn parse_lrclib_search_body(body: &str) -> Result<Vec<LyricsSearchResult>, String> {
    let values: Vec<Value> = serde_json::from_str(body)
        .map_err(|error| format!("Lyric search returned invalid data: {error}"))?;
    Ok(values.iter().filter_map(lrclib_result).collect())
}
pub(crate) fn order_lrclib_results(
    results: &mut [LyricsSearchResult],
    artist_name: &str,
    track_name: &str,
) {
    let lookup = LyricsLookup::from_search(artist_name, track_name, 0);
    results.sort_by(|a, b| {
        lyrics_match_score(a, &lookup)
            .cmp(&lyrics_match_score(b, &lookup))
            .then_with(|| lrclib_has_synced_lyrics(b).cmp(&lrclib_has_synced_lyrics(a)))
            .then_with(|| lrclib_has_plain_lyrics(b).cmp(&lrclib_has_plain_lyrics(a)))
            .then_with(|| a.track_name.cmp(&b.track_name))
            .then_with(|| a.artist_name.cmp(&b.artist_name))
    });
}
pub(crate) fn order_external_provider_results(
    results: &mut [LyricsSearchResult],
    lookup: &LyricsLookup,
) {
    results.sort_by(|a, b| {
        lyrics_match_score(a, lookup)
            .cmp(&lyrics_match_score(b, lookup))
            .then_with(|| result_has_synced_lyrics(b).cmp(&result_has_synced_lyrics(a)))
            .then_with(|| result_has_plain_lyrics(b).cmp(&result_has_plain_lyrics(a)))
            .then_with(|| a.track_name.cmp(&b.track_name))
            .then_with(|| a.artist_name.cmp(&b.artist_name))
    });
}
fn order_external_results(
    results: &mut [LyricsSearchResult],
    lookup: &LyricsLookup,
    providers: &[Provider],
) {
    results.sort_by(|a, b| {
        lyrics_match_score(a, lookup)
            .cmp(&lyrics_match_score(b, lookup))
            .then_with(|| {
                provider_rank(&a.provider, providers).cmp(&provider_rank(&b.provider, providers))
            })
            .then_with(|| result_has_synced_lyrics(b).cmp(&result_has_synced_lyrics(a)))
            .then_with(|| result_has_plain_lyrics(b).cmp(&result_has_plain_lyrics(a)))
            .then_with(|| a.track_name.cmp(&b.track_name))
            .then_with(|| a.artist_name.cmp(&b.artist_name))
    });
}
fn provider_rank(provider: &str, providers: &[Provider]) -> usize {
    providers
        .iter()
        .position(|candidate| candidate.id() == provider)
        .unwrap_or(usize::MAX)
}
/// How far a result is from the song, the closest lowest. Lyrics without timing count as a
/// little farther, so a timed result of the same song by another of its names comes first.
fn lyrics_match_score(result: &LyricsSearchResult, lookup: &LyricsLookup) -> u16 {
    lookup
        .title_score(&result.track_name)
        .saturating_mul(2)
        .saturating_add(lookup.artist_score(&result.artist_name))
        .saturating_add(duration_match_penalty(
            lookup.duration_seconds,
            result.duration_seconds,
        ))
        // A result whose lyrics are still to be fetched may well be timed.
        .saturating_add(
            if matches!(result.content, LyricsSearchContent::Inline { .. })
                && !result_has_synced_lyrics(result)
            {
                UNTIMED_PENALTY
            } else {
                0
            },
        )
}
fn duration_match_penalty(target_seconds: u32, candidate_seconds: u32) -> u16 {
    if target_seconds == 0 || candidate_seconds == 0 {
        return 0;
    }
    let diff = target_seconds.abs_diff(candidate_seconds);
    match diff {
        0..=2 => 0,
        3..=5 => 4,
        6..=10 => 12,
        11..=20 => 30,
        _ => 60 + diff.min(90) as u16,
    }
}
pub(crate) fn text_match_score(query: &str, candidate: &str) -> u16 {
    let query = names::name_words(query);
    if query.is_empty() {
        return 0;
    }
    let candidate = names::name_words(candidate);
    if candidate == query {
        return 0;
    }
    let query_tokens = query.split_whitespace().collect::<HashSet<_>>();
    if query_tokens.is_empty() {
        return 0;
    }
    let candidate_tokens = candidate.split_whitespace().collect::<HashSet<_>>();
    let matched = query_tokens.intersection(&candidate_tokens).count();
    let missing = query_tokens.len().saturating_sub(matched);
    let extra = candidate_tokens.len().saturating_sub(matched);
    if matched == 0 {
        if candidate.contains(&query) || query.contains(&candidate) {
            return 10;
        }
        return 100 + query_tokens.len() as u16 * 10;
    }
    (missing as u16 * 30) + (extra.min(6) as u16 * 4)
}
pub(crate) fn lrclib_has_synced_lyrics(result: &LyricsSearchResult) -> bool {
    result_has_synced_lyrics(result)
}
fn result_has_synced_lyrics(result: &LyricsSearchResult) -> bool {
    result
        .content
        .synced_lyrics()
        .is_some_and(|lyrics| !lyrics.trim().is_empty())
}
pub(crate) fn lrclib_has_plain_lyrics(result: &LyricsSearchResult) -> bool {
    result_has_plain_lyrics(result)
}
fn result_has_plain_lyrics(result: &LyricsSearchResult) -> bool {
    result
        .content
        .plain_lyrics()
        .is_some_and(|lyrics| !lyrics.trim().is_empty())
}
pub fn save_current_lyrics(
    lyrics: &LyricsDocument,
    offset_millis: i64,
    output_path: PathBuf,
) -> Result<PathBuf, String> {
    fs::write(&output_path, lyrics_to_lrc_text(lyrics, offset_millis))
        .map_err(|error| error.to_string())?;
    debug!(path = %output_path.display(), "saved current lyric file");
    Ok(output_path)
}

pub fn lyrics_to_lrc_text(lyrics: &LyricsDocument, offset_millis: i64) -> String {
    let length = lyrics
        .length_millis
        .map(|length| format!("[length:{}]", lrc_timestamp(length, 0)));
    length
        .into_iter()
        .chain(lyrics.lines.iter().map(|line| {
            let inline = line
                .cue_lines
                .first()
                .filter(|line| !line.cues.is_empty())
                .and_then(|line| enhanced_lrc_text(line, offset_millis));
            let start_millis = line
                .start_millis
                .or_else(|| line.cue_lines.first().and_then(|line| line.start_millis));
            match (start_millis, inline) {
                (Some(start), Some(inline)) => {
                    format!("[{}]{inline}", lrc_timestamp(start, offset_millis))
                }
                (Some(start), None) => {
                    format!("[{}]{}", lrc_timestamp(start, offset_millis), line.text)
                }
                (None, _) => line.text.clone(),
            }
        }))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn shift_lrc_text_timestamps(text: &str, offset_delta_millis: i64) -> String {
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some((relative, open)) = text
        .get(cursor..)
        .unwrap_or_default()
        .char_indices()
        .find(|(_, character)| matches!(character, '[' | '<'))
    {
        let start = cursor + relative;
        let close = if open == '[' { ']' } else { '>' };
        let content_start = start + open.len_utf8();
        let Some(relative_end) = text.get(content_start..).and_then(|text| text.find(close)) else {
            break;
        };
        let end = content_start + relative_end;
        let Some(content) = text.get(content_start..end) else {
            break;
        };
        if content.contains('\n') {
            output.push_str(text.get(cursor..content_start).unwrap_or_default());
            cursor = content_start;
            continue;
        }
        let Some(millis) = parse_lrc_time(content) else {
            output.push_str(text.get(cursor..content_start).unwrap_or_default());
            cursor = content_start;
            continue;
        };
        output.push_str(text.get(cursor..content_start).unwrap_or_default());
        output.push_str(&lrc_timestamp(millis, offset_delta_millis));
        output.push(close);
        cursor = end + close.len_utf8();
    }
    output.push_str(text.get(cursor..).unwrap_or_default());
    output
}

fn enhanced_lrc_text(line: &LyricsCueLine, offset_millis: i64) -> Option<String> {
    let mut output = String::new();
    let mut cursor = 0;
    for cue in &line.cues {
        if cue.byte_start < cursor || cue.byte_end_exclusive < cue.byte_start {
            return None;
        }
        output.push_str(line.text.get(cursor..cue.byte_start)?);
        output.push('<');
        output.push_str(&lrc_timestamp(cue.start_millis, offset_millis));
        output.push('>');
        output.push_str(line.text.get(cue.byte_start..cue.byte_end_exclusive)?);
        cursor = cue.byte_end_exclusive;
    }
    output.push_str(line.text.get(cursor..)?);
    Some(output)
}

fn lrc_timestamp(millis: u64, offset_millis: i64) -> String {
    let millis = if offset_millis >= 0 {
        millis.saturating_sub(offset_millis.unsigned_abs())
    } else {
        millis.saturating_add(offset_millis.unsigned_abs())
    };
    format!(
        "{:02}:{:02}.{:03}",
        millis / 60_000,
        millis % 60_000 / 1_000,
        millis % 1_000
    )
}
pub(crate) fn lyrics_result_content(result: &LyricsSearchResult) -> Option<&str> {
    result
        .content
        .synced_lyrics()
        .filter(|lyrics| !lyrics.trim().is_empty())
        .or_else(|| {
            result
                .content
                .plain_lyrics()
                .filter(|lyrics| !lyrics.trim().is_empty())
        })
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LocalLyricsInput {
    pub audio_path: PathBuf,
    pub title: String,
    pub cue_track: bool,
}

/// A sidecar beside the audio file wins over embedded lyrics; CUE tracks read sidecars only.
pub fn local_file_lyrics(
    input: &LocalLyricsInput,
    embedded: impl FnOnce() -> Option<Lyrics>,
) -> Option<Lyrics> {
    let sidecar = local_sidecar_candidates(input)
        .iter()
        .find_map(|path| lyrics_from_sidecar_file(path));
    if input.cue_track {
        return sidecar;
    }
    sidecar.or_else(embedded)
}

pub fn lyrics_from_edited_text(content: &str) -> Option<Lyrics> {
    lyrics_from_local_text(content)
}

fn lyrics_from_local_text(content: &str) -> Option<Lyrics> {
    if content.len() > LOCAL_LYRICS_MAX_BYTES {
        return None;
    }
    let lyrics = if crate::ttml::is_ttml(content) {
        crate::ttml::lyrics(LyricsOrigin::Local, content)?
    } else {
        lyrics_from_text_content(LyricsOrigin::Local, content)
    };
    lyrics_with_displayable_content(lyrics)
}

fn lyrics_from_sidecar_file(path: &Path) -> Option<Lyrics> {
    let content = read_text_file_bounded(path, LOCAL_LYRICS_MAX_BYTES).ok()?;
    lyrics_from_local_text(&content)
}
/// The kinds of file beside a track that hold its lyrics, the one to prefer first: LRC, which
/// Rufin writes, before TTML.
pub const LYRICS_SIDECAR_EXTENSIONS: [&str; 2] = ["lrc", "ttml"];

/// Whether a file named `name` holds the lyrics of a track beside it.
pub fn is_lyrics_sidecar(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        LYRICS_SIDECAR_EXTENSIONS
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

/// The names a track's lyrics file may have in its directory, the one to read first first:
/// named as the track's file `stem`, else as its `title`, in each kind of lyrics file.
pub fn lyrics_sidecar_names(stem: Option<&str>, title: &str) -> Vec<String> {
    let title = Some(title)
        .filter(|title| !title.is_empty() && !matches!(*title, "." | ".."))
        .filter(|title| !title.contains(['/', '\\', '\0']));
    let mut names = Vec::new();
    for base in [stem, title].into_iter().flatten() {
        for extension in LYRICS_SIDECAR_EXTENSIONS {
            for name in [
                format!("{base}.{extension}"),
                format!("{base}.{}", extension.to_ascii_uppercase()),
            ] {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
    }
    names
}

pub fn local_sidecar_candidates(input: &LocalLyricsInput) -> Vec<PathBuf> {
    let Some(parent) = input.audio_path.parent() else {
        return Vec::new();
    };
    let stem = (!input.cue_track)
        .then(|| input.audio_path.file_stem()?.to_str())
        .flatten();
    lyrics_sidecar_names(stem, &input.title)
        .into_iter()
        .map(|name| parent.join(name))
        .collect()
}
async fn read_response_text_bounded(
    mut response: reqwest::Response,
    limit: usize,
    context: &str,
) -> Result<String, String> {
    if response
        .content_length()
        .is_some_and(|length| length > limit as u64)
    {
        return Err(format!(
            "{context} exceeded {} MiB limit",
            bytes_to_mib(limit)
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if chunk.len() > limit.saturating_sub(bytes.len()) {
            return Err(format!(
                "{context} exceeded {} MiB limit",
                bytes_to_mib(limit)
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|error| error.to_string())
}
fn read_text_file_bounded(path: &Path, limit: usize) -> io::Result<String> {
    if fs::metadata(path)?.len() > limit as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("lyrics file exceeded {} MiB limit", bytes_to_mib(limit)),
        ));
    }
    let file = fs::File::open(path)?;
    let bytes = read_bytes_bounded(file, limit, "lyrics file")?;
    String::from_utf8(bytes).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
fn read_bytes_bounded<R: Read>(mut reader: R, limit: usize, context: &str) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            return Ok(bytes);
        }
        if bytes
            .len()
            .checked_add(read)
            .is_none_or(|length| length > limit)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{context} exceeded {} MiB limit", bytes_to_mib(limit)),
            ));
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
}
fn bytes_to_mib(bytes: usize) -> usize {
    bytes / 1024 / 1024
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "current_thread")]
    async fn vocal_and_instrumental_versions_follow_the_requested_recording() {
        let candidates = parse_lrclib_search_body(
            r#"[
                {"id":1,"trackName":"Hikaru nara -instrumental-","artistName":"Goose house","duration":252.16,"instrumental":true},
                {"id":2,"trackName":"Hikaru nara","artistName":"Goose house","duration":254.13,"syncedLyrics":"[00:17.690]Vocal lyrics"}
            ]"#,
        )
        .unwrap();
        for karaoke_mode in [false, true] {
            for translations in [
                crate::LyricsTranslations::Off,
                crate::LyricsTranslations::Instead,
                crate::LyricsTranslations::Below,
            ] {
                let selection = crate::UserPreferences {
                    karaoke_mode,
                    translations,
                    ..crate::UserPreferences::default()
                };
                for (title, instrumental) in
                    [("Hikaru nara", false), ("Hikaru nara -instrumental-", true)]
                {
                    let lookup = LyricsLookup::from_search("Goose house", title, 254);
                    let mut results = candidates.clone();
                    filter_external_results_for_lookup(&mut results, &lookup);
                    order_external_results(&mut results, &lookup, &[lrclib()]);
                    let lyrics = select_external_lyrics(&[lrclib()], results, &selection, false)
                        .await
                        .unwrap();
                    assert_eq!(lyrics.is_instrumental(), instrumental);
                    if !instrumental {
                        assert_eq!(lyrics.documents()[0].lines[0].text, "Vocal lyrics");
                    }
                }
            }
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn instrumental_candidate_does_not_stop_the_search_for_word_timing() {
        let candidates = parse_lrclib_search_body(
            r#"[
                {"id":1,"syncedLyrics":"[00:01.000]Vocal lyrics"},
                {"id":2,"instrumental":true},
                {"id":3,"syncedLyrics":"[00:01.000]<00:01.000>Vocal <00:01.500>lyrics"}
            ]"#,
        )
        .unwrap();
        let selection = crate::UserPreferences {
            karaoke_mode: true,
            ..crate::UserPreferences::default()
        };
        let lyrics = select_external_lyrics(&[lrclib()], candidates, &selection, false)
            .await
            .unwrap();
        assert!(lyrics.documents()[0].has_word_timing());
    }

    #[test]
    fn a_song_is_found_by_any_name_it_goes_by() {
        let result = |title: &str, artist: &str, seconds: u32, synced: bool| LyricsSearchResult {
            provider: LRCLIB.to_owned(),
            provider_name: "LRCLIB".to_owned(),
            id: format!("{title}/{artist}/{seconds}"),
            track_name: title.into(),
            artist_name: artist.into(),
            album_name: String::new(),
            duration_seconds: seconds,
            content: LyricsSearchContent::Inline {
                synced_lyrics: synced.then(|| "[00:01.00]line".to_owned()),
                plain_lyrics: Some("line".into()),
            },
        };
        // A stream's credit of two artists, and of a character with its voice.
        let two = LyricsLookup::from_search("Chihara Minori, Kitamura Eri Makino", "Song", 200);
        assert_eq!(
            two.queries()[..2],
            [
                ("Chihara Minori, Kitamura Eri Makino".into(), "Song".into()),
                ("Chihara Minori".into(), "Song".into())
            ]
        );
        assert!(external_result_matches_lookup(
            &result("Song", "Chihara Minori", 200, true),
            &two
        ));
        let voiced = LyricsLookup::from_search("レレイ(CV.東山奈央)", "ＧＯ☆Summer Girl", 200);
        assert!(external_result_matches_lookup(
            &result("GO☆Summer Girl", "東山奈央", 200, true),
            &voiced
        ));
        // A name the feed adds, in another script.
        let named = LyricsLookup::from_search("椎名林檎", "丸の内サディスティック", 200)
            .with_names(["Marunouchi Sadistic"], ["Shiina Ringo"]);
        assert!(external_result_matches_lookup(
            &result("Marunouchi Sadistic", "Shiina Ringo", 230, true),
            &named
        ));
        // Another credit is the song where its title and length are the song's, and not otherwise.
        assert!(external_result_matches_lookup(
            &result("Song", "Someone Else", 201, true),
            &two
        ));
        assert!(!external_result_matches_lookup(
            &result("Song", "Someone Else", 230, true),
            &two
        ));
        assert!(!external_result_matches_lookup(
            &result("Song Two", "Someone Else", 200, true),
            &two
        ));
        // Timed lyrics of the plain title come before untimed ones of the exact version.
        let version = LyricsLookup::from_search("Artist", "ショートショート (踊る様にver.)", 200);
        let mut results = vec![
            result("ショートショート (踊る様にver.)", "Artist", 200, false),
            result("ショートショート", "Artist", 203, true),
        ];
        order_external_results(&mut results, &version, &[lrclib()]);
        assert_eq!(results[0].track_name, "ショートショート");
        // The song a long remix was made of is another arrangement; a version as long is not.
        let remix = LyricsLookup::from_search("King & Queen", "King and Queen (Maharaja Mix)", 391);
        assert!(!external_result_matches_lookup(
            &result("King And Queen", "King & Queen", 238, true),
            &remix
        ));
        assert!(external_result_matches_lookup(
            &result("King And Queen", "King & Queen", 395, true),
            &remix
        ));
        assert!(external_result_matches_lookup(
            &result("King and Queen (Maharaja Mix)", "King & Queen", 238, true),
            &remix
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn provider_searches_keep_valid_siblings_and_independent_metadata() {
        let lrclib = parse_lrclib_search_body(
            r#"[
            {"id":1,"trackName":"Song","albumName":[],"duration":"bad","plainLyrics":"Words"},
            {"id":{},"plainLyrics":"No identity"},
            {"id":2,"instrumental":true,"artistName":42}
        ]"#,
        )
        .unwrap();
        assert_eq!(lrclib.len(), 2);
        assert_eq!(lrclib[0].album_name, "");
        assert_eq!(lrclib[0].duration_seconds, 0);
        assert!(matches!(
            &lrclib[0].content,
            LyricsSearchContent::Inline { .. }
        ));
        assert!(matches!(
            lrclib[1].content,
            LyricsSearchContent::Instrumental
        ));
        let exact = parse_lrclib_get_body(
            r#"{"id":1,"albumName":false,"duration":{},"syncedLyrics":[],"plainLyrics":"Words"}"#,
        )
        .unwrap();
        assert!(
            lyrics_from_search_result(&[std::sync::Arc::new(Lrclib)], &exact)
                .await
                .unwrap()
                .is_some()
        );
        assert!(parse_lrclib_get_body("{").is_err());
        assert!(parse_lrclib_search_body("{").is_err());
    }

    /// A provider a plugin adds: its search carries no lyrics, and its fetch answers with
    /// texts.
    fn lrclib() -> Provider {
        std::sync::Arc::new(Lrclib)
    }

    struct Added(ProvidedLyrics);

    impl crate::LyricsProvider for Added {
        fn id(&self) -> &str {
            "words"
        }

        fn name(&self) -> &str {
            "Words"
        }

        fn search<'a>(
            &'a self,
            artist_name: &'a str,
            track_name: &'a str,
            _automatic: bool,
        ) -> futures_util::future::BoxFuture<'a, Result<Vec<LyricsSearchResult>, String>> {
            Box::pin(async move {
                Ok(vec![LyricsSearchResult {
                    provider: self.id().to_owned(),
                    provider_name: self.name().to_owned(),
                    id: "7".into(),
                    track_name: track_name.to_owned(),
                    artist_name: artist_name.to_owned(),
                    album_name: String::new(),
                    duration_seconds: 0,
                    content: LyricsSearchContent::Deferred,
                }])
            })
        }

        fn fetch<'a>(
            &'a self,
            id: &'a str,
        ) -> futures_util::future::BoxFuture<'a, Result<Option<ProvidedLyrics>, String>> {
            Box::pin(async move { Ok((id == "7").then(|| self.0.clone())) })
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_provider_a_plugin_adds_is_asked_as_lrclib_is() {
        let text = |role, language: Option<&str>, text: &str| crate::ProvidedText {
            role,
            language: language.map(str::to_owned),
            text: text.to_owned(),
        };
        let providers: [Provider; 1] = [std::sync::Arc::new(Added(ProvidedLyrics::Texts(vec![
            // A word's end is written as a time with nothing after it.
            text(
                LyricsRole::Original,
                None,
                "[00:01.000]<00:01.000>君と <00:01.400><00:01.500>blue<00:02.000>",
            ),
            text(LyricsRole::Translation, Some("zh"), "[00:01.000]你和蓝色"),
            text(LyricsRole::Pronunciation, None, "[00:01.000]kimi to blue"),
        ])))];
        let lookup = LyricsLookup::from_search("Artist", "Song", 0);
        let lyrics = external_best_lyrics(
            &lookup,
            &providers,
            true,
            crate::LyricsTranslations::Off,
            "en",
            false,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(lyrics.origin, LyricsOrigin::External("words".into()));
        let [original, translation, pronunciation] = lyrics.documents() else {
            panic!("three documents");
        };
        assert_eq!(original.lines[0].text, "君と blue");
        let cues = &original.lines[0].cue_lines[0].cues;
        assert_eq!(
            cues.iter()
                .map(|cue| (cue.start_millis, cue.end_millis))
                .collect::<Vec<_>>(),
            [(1_000, Some(1_400)), (1_500, Some(2_000))]
        );
        assert_eq!(translation.role, LyricsRole::Translation);
        assert_eq!(translation.language.as_deref(), Some("zh"));
        assert_eq!(pronunciation.role, LyricsRole::Pronunciation);

        let providers: [Provider; 1] = [std::sync::Arc::new(Added(ProvidedLyrics::Instrumental))];
        let lyrics = external_best_lyrics(
            &lookup,
            &providers,
            false,
            crate::LyricsTranslations::Off,
            "en",
            false,
        )
        .await
        .unwrap()
        .unwrap();
        assert!(lyrics.is_instrumental());
    }

    #[test]
    fn local_sidecar_candidates_are_bounded_and_prefer_the_audio_stem() {
        let input = LocalLyricsInput {
            audio_path: PathBuf::from("/music/01 - Track.flac"),
            title: "Track".to_string(),
            cue_track: false,
        };

        assert_eq!(
            local_sidecar_candidates(&input),
            vec![
                PathBuf::from("/music/01 - Track.lrc"),
                PathBuf::from("/music/01 - Track.LRC"),
                PathBuf::from("/music/01 - Track.ttml"),
                PathBuf::from("/music/01 - Track.TTML"),
                PathBuf::from("/music/Track.lrc"),
                PathBuf::from("/music/Track.LRC"),
                PathBuf::from("/music/Track.ttml"),
                PathBuf::from("/music/Track.TTML"),
            ]
        );
    }

    #[test]
    fn enhanced_lrc_preserves_unicode_word_ranges_and_round_trips() {
        let content = "[00:01.000]<00:01.100>君と <00:01.600>blue";
        let lyrics = lyrics_from_text_content(LyricsOrigin::Local, content);
        let document = &lyrics.documents()[0];
        let line = &document.lines[0];

        assert_eq!(line.text, "君と blue");
        assert!(document.has_word_timing());
        assert_eq!(line.cue_lines[0].cues[0].start_millis, 1_100);
        for cue in &line.cue_lines[0].cues {
            assert_eq!(
                line.text.get(cue.byte_start..cue.byte_end_exclusive),
                Some(cue.text.as_str())
            );
        }
        assert_eq!(lyrics_to_lrc_text(document, 0), content);
    }

    #[test]
    fn bracketed_words_stay_and_lrc_markup_goes() {
        let content = "[ar:Artist]\n[01:02:03:04]Unread time\n[Chorus]\n[Intro] la la\n[00:01.00]Sung\n[01:02:03.5]<01:02:04>Late";
        let lyrics = lyrics_from_text_content(LyricsOrigin::Local, content);
        let lines = &lyrics.documents()[0].lines;

        assert_eq!(
            lines
                .iter()
                .map(|line| (line.text.as_str(), line.start_millis))
                .collect::<Vec<_>>(),
            [
                ("[Chorus]", None),
                ("[Intro] la la", None),
                ("Sung", Some(1_000)),
                ("Late", Some(3_723_500)),
            ]
        );
        assert_eq!(lines[3].cue_lines[0].cues[0].start_millis, 3_724_000);
        assert_eq!(parse_lyrics_time("1:01:02.5"), Some(3_662_500));
    }

    #[test]
    fn text_offset_shifts_line_and_word_timestamps_together() {
        let content = "[ar:Artist]\n[00:28.400]<00:28.400>君と <00:28.900>blue";

        assert_eq!(
            shift_lrc_text_timestamps(content, 100),
            "[ar:Artist]\n[00:28.300]<00:28.300>君と <00:28.800>blue",
        );
        assert_eq!(
            shift_lrc_text_timestamps(content, -100),
            "[ar:Artist]\n[00:28.500]<00:28.500>君と <00:29.000>blue",
        );
    }
}
