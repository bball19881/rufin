use super::*;
use library::SearchSection;
use rufin_core::settings::app::{RecentSearchKind, RecentSearchResult, SearchScope};
use rufin_core::settings::presentation::{search_scope_text, search_section_title};
use rufin_core::view::search_list_key;

/// How many results of each kind a search reads as it opens; the rest read as the page scrolls.
const FIRST_RESULTS: usize = 64;

/// The row fields `section`'s rows show: those of its list, none for stations and for what
/// plugins found.
fn section_fields(
    settings: &rufin_core::settings::Settings,
    section: SearchSection,
) -> Vec<LibraryField> {
    search_list_key(section).map_or_else(Vec::new, |key| settings.library_list(key).row_fields)
}

/// Search results `range` of `section` of the Search page `view`; each row shows the row
/// `fields` of its section's list, as GTK's search does, a station is the Radio page's, and what
/// a plugin found is the plugin's own.
async fn search_rows(
    view: &rufin_core::view::View,
    fields: &[LibraryField],
    section: SearchSection,
    range: std::ops::Range<usize>,
    cancel: &library::ReadCancellation,
) -> Result<Vec<AndroidBrowseRow>, AndroidError> {
    if section == SearchSection::Stations {
        let stations = view.search_stations(range, cancel).await.map_err(error)?;
        return Ok(stations
            .into_iter()
            .map(AndroidBrowseRow::station)
            .collect());
    }
    let first = range.start;
    if section == SearchSection::Plugins {
        return Ok((view.search_found(range).into_iter().enumerate())
            .map(|(index, found)| AndroidBrowseRow::found(found, first + index))
            .collect());
    }
    let rows = (view.search_rows(section, range, cancel).await).map_err(error)?;
    Ok(rows
        .into_iter()
        .enumerate()
        .map(|(index, (row, lyrics_snippet))| AndroidBrowseRow {
            lyrics_snippet,
            ..shown_row(row, fields, first + index)
        })
        .collect())
}

/// Where Search looks, as Preferences › Library offers it: its name and what it says of it.
#[derive(uniffi::Record)]
pub struct AndroidSearchScope {
    pub scope: SearchScope,
    pub title: String,
    pub subtitle: String,
}

/// The places Search can look, in their order.
#[uniffi::export]
pub fn search_scopes() -> Vec<AndroidSearchScope> {
    SearchScope::ALL
        .into_iter()
        .map(|scope| {
            let (title, subtitle) = search_scope_text(scope);
            AndroidSearchScope {
                scope,
                title: localization::tr(title),
                subtitle: localization::tr(subtitle),
            }
        })
        .collect()
}

impl AndroidLibrary {
    /// The results the Search page `read` reads, with what commits while it reads.
    async fn found<F>(
        self: Arc<Self>,
        read: impl FnOnce(library::ReadCancellation) -> F + Send + 'static,
    ) -> Result<AndroidSearch, AndroidError>
    where
        F: std::future::Future<Output = library::LibraryResult<rufin_core::view::Opened>>
            + Send
            + 'static,
    {
        let reading = AndroidReading::new(self.source.reading());
        let fields = {
            let settings = self.settings.load();
            SearchSection::ALL.map(|section| section_fields(&settings, section))
        };
        let library = Arc::clone(&self);
        run_read(&self.runtime, move |cancel| async move {
            let view = read(cancel.clone()).await.map_err(error)?.view;
            let mut kinds = Vec::new();
            for section in view.search_sections() {
                let fields = &fields[section.index()];
                let rows = search_rows(&view, fields, section, 0..FIRST_RESULTS, &cancel).await?;
                let (count, more) = view.search_len(section);
                kinds.push(AndroidSearchKind {
                    section,
                    title: localization::tr(search_section_title(section)),
                    rows,
                    count: count as u64,
                    more,
                });
            }
            Ok(AndroidSearch {
                kinds,
                view: library.view_of(view),
                reading,
            })
        })
        .await
    }
}

/// What a search found of one section: its title, its first rows, how many it found so far, and
/// whether its server may hold more, which rows past them ask for. A station's row carries the
/// station, and a row of what plugins found carries what the plugin found.
#[derive(uniffi::Record)]
pub struct AndroidSearchKind {
    pub section: SearchSection,
    pub title: String,
    pub rows: Vec<AndroidBrowseRow>,
    pub count: u64,
    pub more: bool,
}

/// A search's results by section, in the order the page shows them, the Search page that found them and what committed while
/// it searched.
#[derive(uniffi::Record)]
pub struct AndroidSearch {
    pub kinds: Vec<AndroidSearchKind>,
    pub view: Arc<AndroidView>,
    pub reading: Arc<AndroidReading>,
}

#[uniffi::export]
impl AndroidView {
    /// A Search page's results of `section` from `offset`, at most `limit` and 256, and what
    /// committed while they read. Fewer than `limit` are the last ones.
    pub async fn search_rows(
        self: Arc<Self>,
        section: SearchSection,
        offset: u64,
        limit: u32,
    ) -> Result<AndroidRows, AndroidError> {
        let runtime = self.runtime.clone();
        let reading = AndroidReading::new(self.source.reading());
        let fields = section_fields(&self.settings.load(), section);
        run_read(&runtime, move |cancel| async move {
            let offset = usize::try_from(offset).map_err(error)?;
            let range = offset..offset + limit.min(256) as usize;
            Ok(AndroidRows {
                rows: search_rows(&self.view, &fields, section, range, &cancel).await?,
                reading,
            })
        })
        .await
    }
}

#[uniffi::export]
impl AndroidLibrary {
    /// Searches `text` in the library selected now; the page it opens says when a committed
    /// change, also one that committed while it searched, means it reads its results again.
    pub async fn search(
        self: Arc<Self>,
        text: String,
        mode: library::SearchMode,
    ) -> Result<AndroidSearch, AndroidError> {
        let options = OpenOptions {
            filter: text,
            search_mode: mode,
            layout: Some(LibraryLayout::Row),
            ..Default::default()
        };
        let selected = self.source.selected_library();
        let source = self.source.clone();
        self.found(move |cancel| async move {
            source
                .open(
                    Route::Search,
                    selected,
                    options,
                    library::RouteSeedWindow::top(),
                    true,
                    &cancel,
                )
                .await
        })
        .await
    }

    /// Reads the Search page `view` again, as its refresh asked.
    pub async fn search_again(
        self: Arc<Self>,
        view: Arc<AndroidView>,
    ) -> Result<AndroidSearch, AndroidError> {
        let view = Arc::clone(&view.view);
        self.found(move |cancel| async move {
            view.reread(
                view.options().clone(),
                library::RouteSeedWindow::top(),
                &cancel,
            )
            .await
        })
        .await
    }

    /// The remembered search results as saved, each with the library row it names while the
    /// library holds it.
    pub async fn recent_search_results(&self) -> Result<Vec<AndroidRecentResult>, AndroidError> {
        let recent = self.settings.load().recent_search_results.clone();
        let catalog = self.catalog.clone();
        run_read(&self.runtime, move |cancel| async move {
            catalog.loaded().await;
            let uris = recent
                .iter()
                .map(|row| row.media_uri.clone())
                .collect::<Vec<_>>();
            let tracks = catalog
                .tracks_by_uris(&uris, &cancel)
                .await
                .map_err(error)?;
            let collections = catalog.items(&uris.iter().map(String::as_str).collect::<Vec<_>>());
            let items = uris
                .iter()
                .zip(collections)
                .filter_map(|(uri, item)| {
                    item.or_else(|| {
                        let track = tracks.iter().find(|track| track.media_uri == *uri)?;
                        Some(library::Item::Track {
                            key: track.track_key,
                            entry: None,
                        })
                    })
                })
                .collect::<Vec<_>>();
            let mut rows = catalog
                .rows_of(&items, true, &cancel)
                .await
                .map_err(error)?;
            Ok(recent
                .into_iter()
                .map(|result| {
                    let row = rows.iter().position(|row| match row {
                        Row::Track(track) => track.media_uri == result.media_uri,
                        Row::Album(album) => album.media_uri == result.media_uri,
                        Row::Artist(artist) => artist.media_uri == result.media_uri,
                        _ => false,
                    });
                    AndroidRecentResult {
                        route: Route::of_uri(&result.media_uri),
                        row: row.map(|at| rows.swap_remove(at).into()),
                        result,
                    }
                })
                .collect())
        })
        .await
    }

    pub fn remember_search_result(&self, row: RecentSearchResult) -> Result<bool, AndroidError> {
        self.settings.remember_search_result(row).map_err(error)
    }

    pub fn remove_search_result(
        &self,
        kind: RecentSearchKind,
        media_uri: String,
    ) -> Result<bool, AndroidError> {
        self.settings
            .remove_search_result(kind, &media_uri)
            .map_err(error)
    }

    pub fn clear_search_results(&self) -> Result<bool, AndroidError> {
        self.settings.clear_search_results().map_err(error)
    }
}
