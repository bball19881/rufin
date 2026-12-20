//! Search over the resident Catalog, and the rows of server search results by object id.

use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::catalog::views::{Context, holds};
use crate::read::Members;
use crate::{
    AlbumKey, ArtistKey, Catalog, Collection, Filters, FolderKey, Item, LibraryField,
    LibraryResult, ListKind, ListRead, MemberRead, Read, ReadCancellation, Row, SourceKey,
    TrackKey,
};

/// How many results of a kind a server is asked for in one page of its search.
pub const SEARCH_PAGE: usize = 100;
const SEARCH_TEXT_LIMIT: usize = 256;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum SearchMode {
    #[default]
    Title,
    Lyrics,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct LyricsSnippet {
    pub parts: Vec<LyricsSnippetPart>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct LyricsSnippetPart {
    pub text: String,
    pub highlighted: bool,
}

/// What Search lists, each section a kind of result. The first three are the kinds a server
/// searches, in the order of its pages.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum SearchSection {
    Tracks,
    Albums,
    Artists,
    AlbumArtists,
    Genres,
    Moods,
    Playlists,
    SmartPlaylists,
    Stations,
    /// What plugins find, which the library holds none of: its keys count its results.
    Plugins,
}

impl SearchSection {
    pub const COUNT: usize = 10;
    pub const ALL: [Self; Self::COUNT] = [
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::AlbumArtists,
        Self::Genres,
        Self::Moods,
        Self::Playlists,
        Self::SmartPlaylists,
        Self::Stations,
        Self::Plugins,
    ];
    /// The sections a server's search finds, by the index of their kind in its pages.
    pub const SERVER: [Self; 3] = [Self::Tracks, Self::Albums, Self::Artists];

    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SearchRequest {
    query: String,
    source: Option<SourceKey>,
    offline: Vec<SourceKey>,
    here: bool,
}

impl SearchRequest {
    /// A search of every source.
    pub fn new(query: impl Into<String>) -> Self {
        let query = names::folded(query.into().trim())
            .chars()
            .take(SEARCH_TEXT_LIMIT)
            .collect();
        Self {
            query,
            source: None,
            offline: Vec::new(),
            here: false,
        }
    }

    /// Searches only `source`, or every source when None.
    pub fn in_source(mut self, source: Option<SourceKey>) -> Self {
        self.source = source;
        self
    }

    /// Finds only the tracks with a copy on this device of the sources `offline`, as a search
    /// does while their server does not answer: a found track plays alone, with nothing to
    /// pass on to. Their other results are found as before.
    pub fn offline(mut self, offline: Vec<SourceKey>) -> Self {
        self.offline = offline;
        self
    }

    /// Finds only what plays on this device, as the library's pages list it while they show
    /// only that.
    pub fn here(mut self, here: bool) -> Self {
        self.here = here;
        self
    }

    pub fn only_here(&self) -> bool {
        self.here
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn source(&self) -> Option<SourceKey> {
        self.source
    }
}

/// What a search found: the keys of each section's results, each best first, and where the
/// lyrics of each track matched when it searched lyrics. A station's key is its Store row's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchFound {
    pub keys: [Vec<i64>; SearchSection::COUNT],
    pub lyrics: Option<Arc<crate::lyrics_search::LyricsFound>>,
}

/// A query's terms, each with whether it must be a whole word: a lone letter must, unless its
/// script runs words together, as a kanji does inside a Japanese title.
fn terms(query: &str) -> Vec<(&str, bool)> {
    query
        .split_whitespace()
        .map(|term| {
            let mut characters = term.chars();
            let lone = characters.next().filter(|_| characters.next().is_none());
            (
                term,
                lone.is_some_and(|character| !names::unspaced(character)),
            )
        })
        .collect()
}

/// How well a row answers a query, best first: by [`rank`] for a row whose texts hold every
/// term, then the rows that hold some term only one or two typing mistakes off, fewest first.
type Rank = (u8, usize);

/// The class of a row that holds a term only a typing mistake or two off.
const NEAR: u8 = 5;

/// How well a row named `name` answers `query`, best first: its name is the query, starts with
/// it, has a word that starts with it, or holds it; then a name that holds more of the query's
/// `terms`, each a text and whether it must be a whole word. A row whose name holds none of
/// the query matched by another field.
fn rank(name: &str, query: &str, terms: &[(&str, bool)]) -> Rank {
    let name = names::folded(name);
    let starts_word = || {
        name.match_indices(query).any(|(at, _)| {
            name.get(..at)
                .and_then(|before| before.chars().next_back())
                .is_none_or(|before| !before.is_alphanumeric())
        })
    };
    let class = if name == query {
        0
    } else if name.starts_with(query) {
        1
    } else if starts_word() {
        2
    } else if name.contains(query) {
        3
    } else {
        4
    };
    let missing = terms
        .iter()
        .filter(|(term, word)| !holds(&[&name], None, term, *word))
        .count();
    (class, missing)
}

/// How many typing mistakes a term may hold and still match a word: none under five
/// characters, one up to eight, two from nine.
fn allowed_edits(term: &str) -> usize {
    match term.chars().count() {
        0..=4 => 0,
        5..=8 => 1,
        _ => 2,
    }
}

/// The edits (a character added, dropped, changed, or two swapped) between `term` and the whole
/// `word`, when no more than `allowed`.
fn edits(term: &[char], word: &[char], allowed: usize) -> Option<usize> {
    if term.len().abs_diff(word.len()) > allowed {
        return None;
    }
    let mut rows = vec![(0..=word.len()).collect::<Vec<_>>(); 3];
    for (i, left) in term.iter().enumerate() {
        let [before, previous, current] = &mut rows[..] else {
            unreachable!()
        };
        current[0] = i + 1;
        for (j, right) in word.iter().enumerate() {
            let mut best = (previous[j] + usize::from(left != right))
                .min(previous[j + 1] + 1)
                .min(current[j] + 1);
            if i > 0 && j > 0 && *left == word[j - 1] && term[i - 1] == *right {
                best = best.min(before[j - 1] + 1);
            }
            current[j + 1] = best;
        }
        rows.rotate_left(1);
    }
    Some(rows[1][word.len()]).filter(|edits| *edits <= allowed)
}

/// A query matched against rows' texts, keeping what each text and word it met answered.
struct Matcher<'q> {
    query: &'q str,
    terms: Vec<(&'q str, bool)>,
    /// Each term's characters and the edits it may hold, None for one that must match as typed.
    near: Vec<Option<(Vec<char>, usize)>>,
    /// The fewest edits between each term and a word of each text met so far, None for a
    /// text with no word near it; and the same for each word.
    met: std::cell::RefCell<Vec<[std::collections::HashMap<String, Option<usize>>; 2]>>,
}

impl<'q> Matcher<'q> {
    fn new(query: &'q str) -> Self {
        let terms = terms(query);
        let near = (terms.iter())
            .map(|(term, _)| {
                let allowed = allowed_edits(term);
                (allowed > 0).then(|| (term.chars().collect(), allowed))
            })
            .collect::<Vec<_>>();
        Self {
            query,
            met: std::cell::RefCell::new(vec![Default::default(); terms.len()]),
            terms,
            near,
        }
    }

    /// The fewest edits between term `index` and a word of `text`.
    fn text_edits(&self, index: usize, text: &str) -> Option<usize> {
        let (term, allowed) = self.near[index].as_ref()?;
        let mut met = self.met.borrow_mut();
        let [texts, words] = &mut met[index];
        if let Some(edits) = texts.get(text) {
            return *edits;
        }
        let folded = names::folded(text);
        let closest = (folded.split(|character: char| !character.is_alphanumeric()))
            .filter(|word| !word.is_empty())
            .filter_map(|word| match words.get(word) {
                Some(edits) => *edits,
                None => {
                    let edits = edits(term, &word.chars().collect::<Vec<_>>(), *allowed);
                    words.insert(word.to_owned(), edits);
                    edits
                }
            })
            .min();
        texts.insert(text.to_owned(), closest);
        closest
    }

    /// How a row with `name` whose texts are `texts` answers the query, when it does: `holds`
    /// says whether the row holds a term and whether it must be a whole word.
    fn rank<'t>(
        &self,
        name: &str,
        texts: &dyn Fn() -> Vec<&'t str>,
        holds: &dyn Fn(&str, bool) -> bool,
    ) -> Option<Rank> {
        let held = (self.terms.iter())
            .map(|(term, word)| holds(term, *word))
            .collect::<Vec<_>>();
        if held.iter().all(|held| *held) {
            return Some(rank(name, self.query, &self.terms));
        }
        // Every term it does not hold must be near a word of its texts.
        if held
            .iter()
            .zip(&self.near)
            .any(|(held, near)| !held && near.is_none())
        {
            return None;
        }
        let texts = texts();
        let mut total = 0;
        for (index, _) in held.iter().enumerate().filter(|(_, held)| !**held) {
            total += (texts.iter())
                .filter_map(|text| self.text_edits(index, text))
                .min()?;
        }
        Some((NEAR, total))
    }
}

/// The rows a section reads to search, in `source`, as its list lists them.
fn section_read(
    section: SearchSection,
    source: SourceKey,
    folder: Option<FolderKey>,
    offline: bool,
    here: bool,
) -> Option<Read> {
    let list = |kind| {
        Read::List(ListRead {
            folder,
            filters: Filters {
                here,
                ..Filters::default()
            }
            .into(),
            ..ListRead::new(kind, Some(source), LibraryField::Title)
        })
    };
    Some(match section {
        SearchSection::Tracks => Read::Members(MemberRead {
            folder,
            filters: Filters {
                downloaded: offline,
                here,
                ..Filters::default()
            }
            .into(),
            ..MemberRead::new(Collection::Source(source))
        }),
        SearchSection::Albums => list(ListKind::Albums),
        SearchSection::Artists | SearchSection::AlbumArtists => list(ListKind::Artists {
            album_artist: section == SearchSection::AlbumArtists,
        }),
        SearchSection::Genres => list(ListKind::Genres),
        SearchSection::Moods => list(ListKind::Moods),
        SearchSection::Playlists
        | SearchSection::SmartPlaylists
        | SearchSection::Stations
        | SearchSection::Plugins => {
            return None;
        }
    })
}

impl Catalog {
    /// The keys of a page of a server's search results by object id, each kind in the server's
    /// order: the results the Catalog holds. A music folder `folder` the Catalog does not hold
    /// finds none; the server kept its results to the folder.
    pub async fn search_keys_by_objects(
        &self,
        source: SourceKey,
        folder: Option<FolderKey>,
        track_objects: &[String],
        album_objects: &[String],
        artist_objects: &[String],
        cancellation: &ReadCancellation,
    ) -> LibraryResult<[Vec<i64>; 3]> {
        let mut connection = self.acquire_loaded(cancellation).await?;
        let tracks = self
            .track_keys_by_objects(&mut connection, Some(source), track_objects)
            .await?;
        let snapshot = self.snapshot();
        let owner = snapshot
            .source_slot(source)
            .unwrap_or(crate::catalog::snapshot::NO_SOURCE);
        if Context::new(&snapshot)
            .folder_slot(folder, Some(owner))
            .is_none()
        {
            return Ok(Default::default());
        }
        let keys = |kind, objects: &[String]| {
            let objects = (objects.iter()).map(|object| (owner, object.as_str()));
            snapshot
                .object_keys(kind, &objects.collect::<Vec<_>>())
                .into_iter()
                .flatten()
                .collect()
        };
        Ok([
            tracks,
            keys(crate::CatalogKind::Album, album_objects),
            keys(crate::CatalogKind::Artist, artist_objects),
        ])
    }

    /// The rows of search results `keys` of `section`, at most 256, in their order; a result
    /// the Catalog no longer holds has none, and stations have no library rows. Each row
    /// counts in music folder `folder` as the one rule narrows its kind, with the plays of
    /// every kind, as Search shows the fields of any list.
    pub async fn search_rows(
        &self,
        section: SearchSection,
        keys: &[i64],
        folder: Option<FolderKey>,
        art: bool,
        cancellation: &ReadCancellation,
    ) -> LibraryResult<Vec<Row>> {
        let item = |key: i64| {
            Some(match section {
                SearchSection::Tracks => Item::Track {
                    key: TrackKey::from_raw(key),
                    entry: None,
                },
                SearchSection::Albums => Item::Album(AlbumKey::from_raw(key)),
                SearchSection::Artists | SearchSection::AlbumArtists => Item::Artist {
                    key: ArtistKey::from_raw(key),
                    album_artist: section == SearchSection::AlbumArtists,
                },
                SearchSection::Genres => Item::Genre(crate::GenreKey::from_raw(key)),
                SearchSection::Moods => Item::Mood(crate::MoodKey::from_raw(key)),
                SearchSection::Playlists => Item::Playlist(crate::PlaylistKey::from_raw(key)),
                SearchSection::SmartPlaylists => {
                    Item::Smart(crate::SmartPlaylistKey::from_raw(key))
                }
                SearchSection::Stations | SearchSection::Plugins => return None,
            })
        };
        let items = (keys.iter().take(crate::read::WINDOW))
            .filter_map(|key| item(*key))
            .collect::<Vec<_>>();
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let shape = crate::read::Shape {
            activity: true,
            folder,
            ..crate::read::Shape::of(None)
        };
        let mut connection = self.acquire_loaded(cancellation).await?;
        self.rows_of_on(&mut connection, &items, &shape, art).await
    }

    /// The results of `found` the Catalog still holds, in their order.
    pub fn search_held(&self, found: &SearchFound) -> SearchFound {
        use crate::catalog::snapshot::Packed;
        let snapshot = self.snapshot();
        let held = |section: SearchSection, key: &i64| match section {
            SearchSection::Tracks => (snapshot.tracks.get(*key)).is_some_and(|it| !it.deleted()),
            SearchSection::Albums => (snapshot.albums.get(*key)).is_some_and(|it| !it.deleted()),
            SearchSection::Artists | SearchSection::AlbumArtists => {
                (snapshot.artists.get(*key)).is_some_and(|it| !it.deleted())
            }
            SearchSection::Genres | SearchSection::Moods => {
                (snapshot.tags.get(*key)).is_some_and(|it| !it.deleted())
            }
            SearchSection::Playlists => {
                (snapshot.playlists.get(*key)).is_some_and(|it| !it.deleted())
            }
            SearchSection::SmartPlaylists => snapshot.smart_playlists.contains_key(key),
            SearchSection::Stations | SearchSection::Plugins => true,
        };
        SearchFound {
            keys: std::array::from_fn(|index| {
                let section = SearchSection::ALL[index];
                (found.keys[index].iter().copied())
                    .filter(|key| held(section, key))
                    .collect()
            }),
            lyrics: found.lyrics.clone(),
        }
    }

    /// Every result of `sections` whose texts hold every search term, or in a section where none
    /// does, each term at least a typing mistake or two off; in the request's source or every
    /// source, a music folder `folder` narrowing only its own source. Each section lists best
    /// first, rows that answer as well by name.
    pub async fn search(
        &self,
        folder: Option<FolderKey>,
        request: &SearchRequest,
        sections: &[SearchSection],
        cancellation: &ReadCancellation,
    ) -> LibraryResult<SearchFound> {
        if request.query.is_empty() {
            return Ok(SearchFound::default());
        }
        self.loaded().await;
        let matcher = Matcher::new(&request.query);
        let sources = match request.source {
            Some(source) => vec![source],
            None => self.snapshot().sources.keys().copied().collect(),
        };
        let mut found: [Vec<(Rank, String, i64)>; SearchSection::COUNT] = Default::default();
        for source in sources {
            for section in sections {
                let Some(read) = section_read(
                    *section,
                    source,
                    folder,
                    request.offline.contains(&source),
                    request.here,
                ) else {
                    continue;
                };
                let order = self.order(&read, cancellation).await?;
                let (Members::Tracks(keys) | Members::Keys(keys)) = &order.0.members else {
                    continue;
                };
                let snapshot = self.snapshot();
                let context = Context::new(&snapshot);
                let matched = |key: u32| -> Option<(Rank, &str)> {
                    let name_holds = |name: &str| {
                        let name = [name];
                        matcher.rank(name[0], &|| name.to_vec(), &|term, word| {
                            holds(&name, None, term, word)
                        })
                    };
                    match section {
                        SearchSection::Tracks => {
                            let record = snapshot.tracks.get(key.into())?;
                            let name = snapshot.text(record.title);
                            let rank = matcher.rank(
                                name,
                                &|| context.track_texts(record),
                                &|term, word| context.track_holds(record, term, word),
                            )?;
                            Some((rank, name))
                        }
                        SearchSection::Albums => {
                            let record = snapshot.albums.get(key.into())?;
                            let name = snapshot.text(record.title);
                            let rank = matcher.rank(
                                name,
                                &|| context.album_texts(record),
                                &|term, word| context.album_holds(record, term, word),
                            )?;
                            Some((rank, name))
                        }
                        SearchSection::Artists | SearchSection::AlbumArtists => {
                            let name = snapshot.text(snapshot.artists.get(key.into())?.name);
                            Some((name_holds(name)?, name))
                        }
                        _ => {
                            let name = snapshot.text(snapshot.tags.get(key.into())?.name);
                            Some((name_holds(name)?, name))
                        }
                    }
                };
                let results = &mut found[section.index()];
                results.extend(keys.iter().filter_map(|key| {
                    let (rank, name) = matched(*key)?;
                    Some((rank, names::folded(name), i64::from(*key)))
                }));
            }
        }
        {
            let snapshot = self.snapshot();
            let source = request
                .source
                .and_then(|source| snapshot.source_slot(source));
            let mut named = |section: SearchSection, rows: Vec<(i64, &str)>| {
                found[section.index()].extend(rows.into_iter().filter_map(|(key, name)| {
                    let rank = matcher.rank(name, &|| vec![name], &|term, word| {
                        holds(&[name], None, term, word)
                    })?;
                    Some((rank, names::folded(name), key))
                }));
            };
            if sections.contains(&SearchSection::Playlists) {
                // The playlists of the source and Rufin's, as the Playlists list shows them.
                let context = Context::new(&snapshot);
                let rows = (snapshot.playlists.iter())
                    .filter(|(_, record)| {
                        snapshot.listed_playlist(record)
                            && (record.source == crate::catalog::snapshot::NO_SOURCE
                                || request.source.is_none()
                                || source == Some(record.source))
                            && (!request.here || context.holds_here(record))
                    })
                    .map(|(_, record)| (record.key, snapshot.text(record.name)))
                    .collect();
                named(SearchSection::Playlists, rows);
            }
            if sections.contains(&SearchSection::SmartPlaylists) {
                let rows = (snapshot.smart_playlists.values())
                    .map(|playlist| (playlist.key, playlist.name.as_str()))
                    .collect();
                named(SearchSection::SmartPlaylists, rows);
            }
        }
        if sections.contains(&SearchSection::Stations) {
            let stations = self.stations().await?;
            found[SearchSection::Stations.index()].extend(stations.iter().filter_map(|station| {
                let name = station.name.as_str();
                let rank = matcher.rank(name, &|| vec![name], &|term, word| {
                    holds(&[name], None, term, word)
                })?;
                Some((rank, names::folded(name), station.station_key))
            }));
        }
        Ok(SearchFound {
            keys: found.map(|mut results| {
                // A section finds rows a typing mistake off only when none holds the query.
                if results.iter().any(|(rank, ..)| rank.0 < NEAR) {
                    results.retain(|(rank, ..)| rank.0 < NEAR);
                }
                results.sort_by(|left, right| (left.0, &left.1).cmp(&(right.0, &right.1)));
                let mut seen = std::collections::HashSet::new();
                (results.into_iter())
                    .map(|(_, _, key)| key)
                    .filter(|key| seen.insert(*key))
                    .collect()
            }),
            lyrics: None,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_name_ranks_by_how_it_holds_the_query() {
        let rank = |name, query: &str| super::rank(name, query, &super::terms(query));
        let mut names = [
            "Zombie",
            "Glove",
            "All You Need Is Love",
            "Lovely Day",
            "Love",
            "Amour",
        ];
        names.sort_by_key(|name| rank(name, "love"));
        assert_eq!(
            names,
            [
                "Love",
                "Lovely Day",
                "All You Need Is Love",
                "Glove",
                "Zombie",
                "Amour"
            ]
        );
        // A name that holds more of the query's terms comes first among the rest.
        assert!(rank("The Wall", "pink wall") < rank("Animals", "pink wall"));
        assert_eq!(rank("Beyoncé", "beyonce").0, 0);
        // A lone letter is a whole word, but a lone kanji holds inside a title.
        assert_eq!(rank("Abba", "a").1, 1);
        assert_eq!(rank("君の名は", "君").1, 0);
    }

    #[test]
    fn a_term_matches_a_word_a_typing_mistake_or_two_off() {
        let edits = |term: &str, word: &str| {
            let chars = |text: &str| text.chars().collect::<Vec<_>>();
            super::edits(&chars(term), &chars(word), super::allowed_edits(term))
        };
        assert_eq!(edits("beyonse", "beyonce"), Some(1));
        assert_eq!(edits("skynrd", "skynyrd"), Some(1));
        assert_eq!(edits("metalica", "metallica"), Some(1));
        // Two swapped characters are one mistake.
        assert_eq!(edits("nrivana", "nirvana"), Some(1));
        assert_eq!(edits("radiohaed", "radiohead"), Some(1));
        assert_eq!(edits("radiohhaed", "radiohead"), Some(2));
        assert_eq!(edits("beatls", "beatles"), Some(1));
        // A short term matches only as typed, and only whole words are a mistake off.
        assert_eq!(edits("queem", "queen"), Some(1));
        assert_eq!(edits("lovr", "love"), None);
        assert_eq!(edits("jazz", "jaz"), None);
        assert_eq!(edits("hazard", "hazzards"), None);
        assert_eq!(edits("metalic", "metallica"), None);
    }

    #[test]
    fn a_mistyped_row_ranks_below_every_row_that_holds_the_query() {
        let matcher = super::Matcher::new("beatls");
        let rank = |name: &str| {
            matcher.rank(name, &|| vec![name], &|term, word| {
                super::holds(&[name], None, term, word)
            })
        };
        assert!(rank("Beatls Tribute").expect("exact") < rank("The Beatles").expect("near"));
        assert_eq!(rank("Abba"), None);
    }
}
