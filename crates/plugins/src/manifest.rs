//! A plugin's manifest: everything Rufin knows about a plugin before any of its code runs.

use localization::{msgid, tr, tr_with};
use serde::Deserialize;

use crate::Error;
use crate::fields::{self, Field, FieldKind};

/// The newest manifest and calls this Rufin understands: the newest level `levels.toml`
/// records, which `just generate` writes from the code. A level only adds.
pub const LEVEL: u32 = parse_level(env!("RUFIN_PLUGIN_LEVEL"));

const fn parse_level(text: &str) -> u32 {
    let (digits, mut level, mut at) = (text.as_bytes(), 0, 0);
    while at < digits.len() {
        level = level * 10 + (digits[at] - b'0') as u32;
        at += 1;
    }
    level
}

/// A plain name of letters, digits and dashes, such as `netease`: one plugin per id, whoever
/// wrote it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PluginId(String);

impl PluginId {
    pub fn parse(text: &str) -> Option<Self> {
        let plain = !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
        plain.then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for PluginId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A place of Rufin a plugin adds to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    /// Finds radio stations by name, for Add Station: `station_search(name)`.
    StationSearch,
    /// A lyrics provider in the provider order: `lyrics_search({ artist, title })`, and
    /// `lyrics_fetch(id)` for a result whose search did not carry its lyrics.
    Lyrics,
    /// Told what plays whenever that changes: `now_playing(track)`, without a track when
    /// nothing plays.
    NowPlaying,
    /// Told of every listen Rufin records: `listened(listen)`.
    Listens,
    /// A scrobbler, as Rufin's own are: `scrobble(listens)` takes the listens that count,
    /// oldest first, and is asked again for the ones it could not take. With
    /// `scrobble_now_playing(track)` it is also told what plays.
    Scrobbler,
    /// Told when a track's, album's or artist's favorite or rating changed:
    /// `favorite_changed({ kind, id, favorite, rating })`.
    Favorites,
    /// Told when the library changed, as after a source was read: `library_changed()`.
    Library,
    /// Told when a track was downloaded or its download removed:
    /// `download_changed({ id, downloaded })`.
    Downloads,
    /// Artists like one, for Radio and Auto DJ, beside the ones ListenBrainz knows:
    /// `similar_artists({ name, musicbrainz_id })` answers `{ { name, musicbrainz_id,
    /// closeness } }`, closest first; `closeness` runs from 0 to 1 and may be left out.
    SimilarArtists,
    /// Tags for a track, album or artist in the review that looks them up, beside what
    /// MusicBrainz finds: `tag_search({ kind, values, query })` answers `{ { id, title,
    /// detail } }`, and `tag_lookup({ kind, id, values })` the fields of the one chosen, by
    /// the names the editor has for them, such as `title`, `artist`, `album_artist`, `year`
    /// and `genre`.
    TagLookup,
    /// Album covers, and covers of songs a radio stream announces, where sources and files
    /// have none: `cover({ kind = "album" | "song", artist, album, title,
    /// musicbrainz_release_id, musicbrainz_release_group_id, size })` answers `{ url }`, an
    /// address the plugin may reach, or nothing.
    Covers,
    /// Artist portraits: `artist_image({ name, musicbrainz_id, size })` answers `{ url }` or
    /// nothing.
    ArtistImages,
    /// A section of stations on the Radio page, under the plugin's name: `stations()` answers
    /// `{ { id, name, url, homepage, picture, genres, description } }`, asked once each time
    /// the plugin starts and again after `rufin.settings.refresh()`. One is played and added
    /// as a station of Rufin's own list is.
    Stations,
    /// A drive as a source, which Add Source offers under the plugin's name. Its script's
    /// `list`, `describe`, and `file` or `read` are what Rufin reads it with, and `upload`
    /// (with `upload_part` and `upload_done` for one sent in pieces), `make_folder`, `rename`
    /// and `remove` what it changes it with
    /// (`rufin-core/src/plugins/drive.rs` says what each answers).
    Source,
    /// A music service as a source, which Add Source offers under the plugin's name: the
    /// person's library on it is read with `library`, the rest found with `find`, an album or
    /// artist opened with `album` or `artist`, a track played from what `stream` answers, a
    /// favorite told with `favorite` and a track's own lyrics read with `lyrics` where the
    /// script has them
    /// (`rufin-core/src/plugins/service.rs` says what each answers). A plugin adds a drive or a
    /// music service, not both.
    Service,
    /// Renderers as outputs, which the output pickers list beside the ones on the network:
    /// `outputs()` names them, and `load`, `play`, `pause`, `stop`, `seek`, `volume` and
    /// `status` drive one (`rufin-core/src/plugins/output.rs` says what each answers).
    Output,
    /// Results in Search: `search(query)` answers a list of rows, each with a `title` and, as
    /// it has them, a `subtitle`, a `picture` address, a `duration` in seconds and `actions`,
    /// `{ title, call }` each, `call` naming a function of the script. A row's first action
    /// runs when the row is chosen, and each is called with the row as the script answered it.
    Search,
}

impl Place {
    /// The function of the script Rufin calls for this place. A plugin that adds the place
    /// has it.
    pub fn function(self) -> &'static str {
        match self {
            Self::StationSearch => "station_search",
            Self::Lyrics => "lyrics_search",
            Self::NowPlaying => "now_playing",
            Self::Listens => "listened",
            Self::Scrobbler => "scrobble",
            Self::Search => "search",
            Self::Source => "list",
            Self::Service => "library",
            Self::Output => "outputs",
            Self::Stations => "stations",
            Self::Covers => "cover",
            Self::ArtistImages => "artist_image",
            Self::SimilarArtists => "similar_artists",
            Self::TagLookup => "tag_search",
            Self::Favorites => "favorite_changed",
            Self::Library => "library_changed",
            Self::Downloads => "download_changed",
        }
    }
}

/// What a site's link is for.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Linked {
    Album,
    Artist,
    Track,
}

/// A site a plugin links albums, artists or tracks to. It shows beside Rufin's own links: in
/// Go to, and among the page links. It is data alone: no script runs for it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SiteLink {
    /// The site's name, as "Open on {site}" says it.
    pub site: String,
    /// What it has pages for.
    pub on: Vec<Linked>,
    /// The page's https address, with what [`Named`] holds written in braces where it goes:
    /// `{artist}`, `{album}`, `{title}`, `{musicbrainz_artist_id}` and the others.
    pub url: String,
}

/// What a page's address is filled from: the names and the MusicBrainz ids of one album,
/// artist or track. A value it lacks is empty.
#[derive(Clone, Copy, Debug, Default)]
pub struct Named<'a> {
    pub artist: &'a str,
    pub album: &'a str,
    pub title: &'a str,
    pub musicbrainz_artist_id: &'a str,
    pub musicbrainz_release_id: &'a str,
    pub musicbrainz_release_group_id: &'a str,
}

impl<'a> Named<'a> {
    fn values(self) -> [(&'static str, &'a str); 6] {
        [
            ("{artist}", self.artist),
            ("{album}", self.album),
            ("{title}", self.title),
            ("{musicbrainz_artist_id}", self.musicbrainz_artist_id),
            ("{musicbrainz_release_id}", self.musicbrainz_release_id),
            (
                "{musicbrainz_release_group_id}",
                self.musicbrainz_release_group_id,
            ),
        ]
    }

    /// `pattern` with each value written where its name stands, or none when the pattern
    /// needs one that is empty.
    pub fn fill(self, pattern: &str) -> Option<String> {
        let mut address = pattern.to_owned();
        for (name, value) in self.values() {
            if address.contains(name) {
                let value = value.trim();
                if value.is_empty() {
                    return None;
                }
                address = address.replace(name, &encoded(value));
            }
        }
        Some(address)
    }

    /// Whether `pattern` names only what this holds.
    fn names_all_of(pattern: &str) -> bool {
        let mut rest = pattern.to_owned();
        for (name, _) in Named::default().values() {
            rest = rest.replace(name, "");
        }
        !rest.contains(['{', '}'])
    }
}

/// A name as part of an address: everything but letters, digits and `-_.~` is escaped.
fn encoded(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// A row whose menu can carry a plugin's action: every kind of row Rufin lists.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum RowKind {
    Track,
    Album,
    Artist,
    Genre,
    Mood,
    Playlist,
    SmartPlaylist,
    PlaylistFolder,
    Folder,
}

/// An action a plugin adds to the menu of a row. Chosen, it calls `function` of the script
/// with the row: its kind and names, and for a row of the plugin's own music service
/// `service_id`, the id the service gave it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RowAction {
    pub title: String,
    /// The rows whose menu has it.
    pub on: Vec<RowKind>,
    pub function: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Access {
    /// The sites it may reach. A name covers the names under it: `example.org` covers
    /// `api.example.org`.
    #[serde(default)]
    pub internet: Vec<String>,
    /// Whether it may reach any site of the public internet.
    #[serde(default)]
    pub any_site: bool,
    /// Reads the library's tracks, albums, artists, genres and favorites, and a track's audio
    /// for an export.
    #[serde(default)]
    pub library: bool,
    /// Reads what was listened to.
    #[serde(default)]
    pub history: bool,
    /// Reads playlists, makes one and adds tracks to one.
    #[serde(default)]
    pub playlists: bool,
    /// Sets favorites and ratings.
    #[serde(default)]
    pub favorites: bool,
    /// Sees what plays and controls it.
    #[serde(default)]
    pub playback: bool,
}

impl Access {
    /// Whether `host` is one of the named sites or sits under one.
    pub fn reaches(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.internet.iter().any(|site| {
            let site = site.trim_end_matches('.').to_ascii_lowercase();
            host == site
                || host
                    .strip_suffix(&site)
                    .is_some_and(|under| under.ends_with('.'))
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub id: PluginId,
    pub name: String,
    pub version: String,
    pub level: u32,
    /// One line about it.
    pub summary: String,
    /// What it is and how to use it, in paragraphs of plain text.
    pub description: String,
    /// Its page on the web, an https address.
    pub homepage: Option<String>,
    /// Who wrote it, as they name themselves.
    pub author: Option<String>,
    /// Where its code is, an https address of a git repository.
    pub repository: Option<String>,
    /// The license of its code, an SPDX expression such as `GPL-3.0-or-later`.
    pub license: Option<String>,
    /// Its tags as written, lowercase: the ones Rufin knows show (`tag_name`).
    pub tags: Vec<String>,
    pub adds: Vec<Place>,
    pub access: Access,
    /// Its settings, as the person sets them on its page.
    pub settings: Vec<Field>,
    /// The sites it links albums, artists and tracks to.
    pub links: Vec<SiteLink>,
    /// The actions it adds to row menus.
    pub actions: Vec<RowAction>,
    /// What it runs on Rufin's clock.
    pub timers: Vec<Timer>,
    /// How the person signs in to its service, when it has one.
    pub sign_in: Option<SignIn>,
}

/// A plugin's sign-in: `function` runs it step by step, `out` signs out, and `status` answers
/// who is signed in, in words, or nothing.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SignIn {
    pub function: String,
    #[serde(default)]
    pub out: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

/// When a timer runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimerWhen {
    /// That many seconds after it last ran.
    Every(u64),
    /// Each day at this time of the local clock.
    Daily { hour: u8, minute: u8 },
    /// Each week on this day, Monday being zero, at this time.
    Weekly { weekday: u8, hour: u8, minute: u8 },
}

/// A function Rufin calls on its clock, with `{ due = <unix seconds> }`. A run that was missed
/// while Rufin was closed happens when it next starts.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Timer {
    pub function: String,
    pub when: TimerWhen,
}

/// A timer as a manifest writes it: `every` in seconds, or `daily = "03:30"`, or
/// `weekly = "mon 03:30"`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenTimer {
    function: String,
    #[serde(default)]
    every: Option<u64>,
    #[serde(default)]
    daily: Option<String>,
    #[serde(default)]
    weekly: Option<String>,
}

fn clock(written: &str) -> Option<(u8, u8)> {
    let (hour, minute) = written.trim().split_once(':')?;
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some((hour, minute))
}

impl WrittenTimer {
    fn read(self) -> Result<Timer, Error> {
        let wrong = |what: &str| Error::Manifest(format!("timer {}: {what}", self.function));
        if self.function.trim().is_empty() {
            return Err(Error::Manifest("a timer names no function".into()));
        }
        let when = match (self.every, &self.daily, &self.weekly) {
            (Some(seconds), None, None) if seconds >= 60 => TimerWhen::Every(seconds),
            (Some(_), None, None) => return Err(wrong("it runs at most once a minute")),
            (None, Some(at), None) => {
                let (hour, minute) = clock(at).ok_or_else(|| wrong("daily is a time, as 03:30"))?;
                TimerWhen::Daily { hour, minute }
            }
            (None, None, Some(at)) => {
                let read = at.trim().split_once(' ').and_then(|(day, at)| {
                    let weekday = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
                        .iter()
                        .position(|name| *name == day.trim().to_ascii_lowercase())?;
                    Some((weekday as u8, clock(at)?))
                });
                let (weekday, (hour, minute)) =
                    read.ok_or_else(|| wrong("weekly is a day and a time, as mon 03:30"))?;
                TimerWhen::Weekly {
                    weekday,
                    hour,
                    minute,
                }
            }
            _ => return Err(wrong("it takes one of every, daily and weekly")),
        };
        Ok(Timer {
            function: self.function.trim().to_owned(),
            when,
        })
    }
}

impl Manifest {
    /// What it may reach, a line each, as Rufin shows it before installing.
    pub fn access_lines(&self) -> Vec<String> {
        let manifest = self;
        let mut lines = Vec::new();
        if manifest.access.any_site {
            lines.push(tr("Internet: any site"));
        } else if !manifest.access.internet.is_empty() {
            lines.push(tr_with(
                "Internet: {sites}",
                &[("sites", &manifest.access.internet.join(", "))],
            ));
        }
        if manifest.reaches_own_server() {
            lines.push(tr("Internet: the server address you enter"));
        }
        lines.extend(manifest.reaches().into_iter().map(tr));
        lines
    }

    /// What of Rufin itself it may reach, by the lines that say so.
    fn reaches(&self) -> Vec<&'static str> {
        let manifest = self;
        let access = &manifest.access;
        let picks = |kind: FieldKind| manifest.settings.iter().any(|field| field.kind == kind);
        let (folders, files) = (picks(FieldKind::Folder), picks(FieldKind::File));
        [
            (access.library, msgid("Your library")),
            (access.history, msgid("Your listening history")),
            (access.playlists, msgid("Your playlists")),
            (access.favorites, msgid("Your favorites and ratings")),
            (access.playback, msgid("Playback")),
            (folders, msgid("Folders you pick")),
            (files, msgid("Files you pick")),
        ]
        .into_iter()
        .filter_map(|(reached, line)| reached.then_some(line))
        .collect()
    }

    /// What `next`, a newer version of it, may reach that it may not, a line each: what an
    /// update asks for, and what Rufin's plugin repository says a change asks for.
    pub fn asks_more(&self, next: &Manifest) -> Vec<String> {
        let now = self;
        let mut lines = Vec::new();
        if next.access.any_site && !now.access.any_site {
            lines.push(tr("Internet: any site"));
        }
        let sites: Vec<&str> = next
            .access
            .internet
            .iter()
            .filter(|site| !now.access.any_site && !now.access.reaches(site))
            .map(String::as_str)
            .collect();
        if !sites.is_empty() && !next.access.any_site {
            lines.push(tr_with(
                "Internet: {sites}",
                &[("sites", &sites.join(", "))],
            ));
        }
        if next.reaches_own_server() && !now.reaches_own_server() {
            lines.push(tr("Internet: the server address you enter"));
        }
        let reached = now.reaches();
        lines.extend(
            (next.reaches().into_iter())
                .filter(|line| !reached.contains(line))
                .map(tr),
        );
        lines
    }

    /// What keeps it from being listed in a plugin repository, a line each: Rufin reads it, but
    /// a listing also names who wrote it, where its code is and its license, and only tags
    /// Rufin knows. Empty when nothing does.
    pub fn listing_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (field, given) in [
            ("author", &self.author),
            ("repository", &self.repository),
            ("license", &self.license),
        ] {
            if given.is_none() {
                problems.push(format!("its plugin.toml names no {field}"));
            }
        }
        if let Some(tag) = (self.tags.iter()).find(|tag| crate::tag_name(tag).is_none()) {
            problems.push(format!(
                "tag {tag:?} is not one Rufin knows: {}, or the code of a language such as es",
                crate::known_tags().join(", ")
            ));
        }
        problems
    }

    /// Whether it has a field for the address of a server the person runs, which it may then
    /// reach.
    pub fn reaches_own_server(&self) -> bool {
        self.settings
            .iter()
            .any(|field| matches!(field.kind, FieldKind::ServerAddress))
    }
}

#[derive(Deserialize)]
struct Level {
    level: u32,
}

/// What a list shows of a plugin written for a newer Rufin, read without the rest of its
/// manifest, which this Rufin may not know: it cannot be installed here.
#[derive(Clone, Debug, PartialEq)]
pub struct Glance {
    pub id: PluginId,
    pub name: String,
    pub version: String,
    pub level: u32,
    pub summary: String,
    pub description: String,
    pub homepage: Option<String>,
    pub author: Option<String>,
    pub repository: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Deserialize)]
struct Glanced {
    id: String,
    name: String,
    version: String,
    level: u32,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    homepage: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
}

impl Glance {
    /// Reads what a list shows of a manifest of any level.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let glanced: Glanced =
            toml::from_str(text).map_err(|error| Error::Manifest(error.message().to_owned()))?;
        let id = PluginId::parse(&glanced.id)
            .ok_or_else(|| Error::Manifest(format!("id {:?} is not plain", glanced.id)))?;
        let https = |address: Option<String>| address.filter(|it| it.starts_with("https://"));
        Ok(Self {
            id,
            name: glanced.name.trim().to_owned(),
            version: glanced.version.trim().to_owned(),
            level: glanced.level,
            summary: glanced.summary.trim().to_owned(),
            description: glanced.description.trim().to_owned(),
            homepage: https(glanced.homepage),
            author: (glanced.author.as_deref().map(str::trim))
                .filter(|author| !author.is_empty())
                .map(str::to_owned),
            repository: https(glanced.repository),
            tags: written_tags(glanced.tags),
        })
    }
}

/// Tags as a manifest writes them, trimmed and lowercase, each once.
fn written_tags(written: Vec<String>) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in written {
        let tag = tag.trim().to_lowercase();
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    id: String,
    name: String,
    version: String,
    #[allow(dead_code)]
    level: u32,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    homepage: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    adds: Vec<Addition>,
    #[serde(default)]
    access: Access,
    #[serde(default, rename = "setting")]
    settings: Vec<fields::WrittenField>,
    #[serde(default, rename = "link")]
    links: Vec<SiteLink>,
    #[serde(default, rename = "action")]
    actions: Vec<RowAction>,
    #[serde(default, rename = "timer")]
    timers: Vec<WrittenTimer>,
    #[serde(default)]
    sign_in: Option<SignIn>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Addition {
    place: Place,
}

impl Manifest {
    /// Reads a manifest. One written for a newer Rufin is refused by its level alone, before
    /// anything in it that this Rufin would not know.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let Level { level } =
            toml::from_str(text).map_err(|error| Error::Manifest(error.message().to_owned()))?;
        if level > LEVEL {
            return Err(Error::NeedsNewerRufin { level });
        }
        if level == 0 {
            return Err(Error::Manifest("level starts at 1".into()));
        }
        let written: Written =
            toml::from_str(text).map_err(|error| Error::Manifest(error.message().to_owned()))?;
        let id = PluginId::parse(&written.id).ok_or_else(|| {
            Error::Manifest(format!(
                "id {:?} is not a name of letters, digits and dashes",
                written.id
            ))
        })?;
        if written.name.trim().is_empty() {
            return Err(Error::Manifest("name is empty".into()));
        }
        if written.version.trim().is_empty() {
            return Err(Error::Manifest("version is empty".into()));
        }
        for (field, address) in [
            ("homepage", &written.homepage),
            ("repository", &written.repository),
        ] {
            if address
                .as_deref()
                .is_some_and(|address| !address.starts_with("https://"))
            {
                return Err(Error::Manifest(format!("{field} is not an https address")));
            }
        }
        for link in &written.links {
            let wrong = |what: &str| Error::Manifest(format!("link {}: {what}", link.site));
            if link.site.trim().is_empty() {
                return Err(wrong("it names no site"));
            }
            if link.on.is_empty() {
                return Err(wrong("it is on nothing"));
            }
            if !link.url.starts_with("https://") {
                return Err(wrong("its url is not an https address"));
            }
            if !Named::names_all_of(&link.url) {
                return Err(wrong("its url names something Rufin does not fill in"));
            }
        }
        for action in &written.actions {
            if action.title.trim().is_empty() || action.function.trim().is_empty() {
                return Err(Error::Manifest(
                    "an action has no title or no function".into(),
                ));
            }
            if action.on.is_empty() {
                return Err(Error::Manifest(format!(
                    "action {}: it is on nothing",
                    action.title
                )));
            }
        }
        let mut adds = Vec::new();
        for addition in written.adds {
            if !adds.contains(&addition.place) {
                adds.push(addition.place);
            }
        }
        if adds.contains(&Place::Source) && adds.contains(&Place::Service) {
            return Err(Error::Manifest(
                "it adds a drive and a music service: a plugin adds one source".into(),
            ));
        }
        Ok(Self {
            id,
            name: written.name.trim().to_owned(),
            version: written.version.trim().to_owned(),
            level,
            summary: written.summary.trim().to_owned(),
            description: written.description.trim().to_owned(),
            homepage: written.homepage,
            author: (written.author.as_deref().map(str::trim))
                .filter(|author| !author.is_empty())
                .map(str::to_owned),
            repository: written.repository,
            license: (written.license.as_deref().map(str::trim))
                .filter(|license| !license.is_empty())
                .map(str::to_owned),
            tags: written_tags(written.tags),
            adds,
            access: written.access,
            settings: fields::read(written.settings)?,
            links: written.links,
            actions: written.actions,
            timers: (written.timers.into_iter())
                .map(WrittenTimer::read)
                .collect::<Result<_, _>>()?,
            sign_in: match written.sign_in {
                Some(sign_in) if sign_in.function.trim().is_empty() => {
                    return Err(Error::Manifest("sign_in names no function".into()));
                }
                sign_in => sign_in,
            },
        })
    }
}
