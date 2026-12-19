use crate::runtime::SelectedLibrary;
use crate::settings::app::SearchScope;
use library::{
    LibraryError, LibraryResult, ReadCancellation, SearchFound, SearchMode, SearchRequest,
    SearchSection, SourceKey,
};

/// What a search found, of which sections, and who found it. A server's results come a page
/// of each kind at a time and stay the set and order it gave; the Catalog's are every match.
#[derive(Clone, Debug, Default)]
pub(crate) struct Searched {
    pub found: SearchFound,
    /// Where the server's next page of each kind (tracks, albums, artists) starts, for a kind
    /// it may hold more of; None when the server found none of the results.
    pub next: Option<[Option<usize>; 3]>,
    /// The sections the search shows, in their order: the ones Search is set to show, or
    /// Tracks when it searched lyrics.
    pub sections: Vec<SearchSection>,
    pub scope: SearchScope,
}

/// What `query` finds in the sections and the scope Search is set to: titles, from the
/// selected source's server where it searches live and Search looks there, else from the
/// Catalog; or lyrics, which the Catalog matches.
pub(crate) async fn search(
    owner: &super::SourceOwner,
    selected: Option<&SelectedLibrary>,
    mode: SearchMode,
    query: &str,
    cancel: &ReadCancellation,
) -> LibraryResult<Searched> {
    let (scope, sections) = {
        let settings = owner.shared.settings.committed();
        let application = &settings.application;
        (
            application.search_scope,
            application.search_sections.clone(),
        )
    };
    let sections = match mode {
        SearchMode::Lyrics => vec![SearchSection::Tracks],
        SearchMode::Title => sections,
    };
    let mut searched = Searched {
        sections,
        scope,
        ..Searched::default()
    };
    if mode == SearchMode::Title
        && scope == SearchScope::Live
        && let Some(selected) = selected
    {
        let offsets =
            SearchSection::SERVER.map(|section| searched.sections.contains(&section).then_some(0));
        let page = match offsets.iter().any(Option::is_some) {
            true => server_page(owner, selected, query, offsets, cancel).await?,
            false => None,
        };
        match page {
            Some(Ok(page)) => {
                for (index, section) in SearchSection::SERVER.into_iter().enumerate() {
                    searched.found.keys[section.index()] = page.keys[index].clone();
                }
                searched.next = Some(std::array::from_fn(|index| {
                    (offsets[index].is_some() && page.more[index]).then_some(library::SEARCH_PAGE)
                }));
            }
            // The Catalog answers instead. A server that does not connect shows as unreachable.
            Some(Err(sources::SourceError::Network(error))) => {
                tracing::debug!(%error, "the server did not answer a search");
            }
            Some(Err(error)) => tracing::warn!(%error, "the server could not search"),
            None => {}
        }
    }
    let matched = matched(owner, selected, mode, query, &searched, cancel).await?;
    merge(&mut searched, matched);
    Ok(searched)
}

/// The results of `previous` again: the ones its server found as they stay in the Catalog,
/// and the Catalog's matched anew.
pub(crate) async fn again(
    owner: &super::SourceOwner,
    selected: Option<&SelectedLibrary>,
    mode: SearchMode,
    query: &str,
    previous: &Searched,
    cancel: &ReadCancellation,
) -> LibraryResult<Searched> {
    let mut searched = previous.clone();
    if searched.next.is_some() {
        searched.found = owner.shared.catalog.search_held(&previous.found);
    }
    let matched = matched(owner, selected, mode, query, &searched, cancel).await?;
    merge(&mut searched, matched);
    Ok(searched)
}

/// The sections of `searched` its server did not find.
fn catalog_sections(searched: &Searched) -> Vec<SearchSection> {
    (searched.sections.iter().copied())
        .filter(|section| searched.next.is_none() || !SearchSection::SERVER.contains(section))
        .collect()
}

/// Puts what the Catalog `matched` of the sections the server did not find into `searched`.
fn merge(searched: &mut Searched, matched: SearchFound) {
    let mut matched = matched;
    for section in catalog_sections(searched) {
        searched.found.keys[section.index()] = std::mem::take(&mut matched.keys[section.index()]);
    }
    searched.found.lyrics = matched.lyrics;
}

/// A page of what the server of the selected source finds for `query`: of each kind `offsets`
/// asks for, the results from that offset. None for a source with no server to search.
pub(crate) async fn server_page(
    owner: &super::SourceOwner,
    selected: &SelectedLibrary,
    query: &str,
    offsets: [Option<usize>; 3],
    cancel: &ReadCancellation,
) -> LibraryResult<Option<sources::SourceResult<sources::SearchPage>>> {
    let Some(source) = owner.cached_client(&selected.source_id) else {
        return Ok(None);
    };
    let folder = selected
        .music_folder_key
        .zip(selected.music_folder_object_id.as_deref());
    tokio::select! {
        result = source.live_search(&owner.shared.catalog, query, offsets, folder) => Ok(result),
        () = cancel.cancelled() => Err(LibraryError::ReadCancelled),
    }
}

/// What `query` matches in the Catalog of the sections of `searched` its server did not find:
/// in the selected source and music folder when Search looks live, else in every source, a
/// music folder narrowing its own source's tracks. Titles match only the tracks with a copy
/// on this device of a server that does not answer: a found track plays alone, with nothing
/// to pass on to.
async fn matched(
    owner: &super::SourceOwner,
    selected: Option<&SelectedLibrary>,
    mode: SearchMode,
    query: &str,
    searched: &Searched,
    cancel: &ReadCancellation,
) -> LibraryResult<SearchFound> {
    let catalog = &owner.shared.catalog;
    let folder = selected.and_then(|selected| selected.music_folder_key);
    let source = match searched.scope {
        SearchScope::Live => selected.map(|selected| selected.source_key),
        SearchScope::Full => None,
    };
    let request = SearchRequest::new(query).in_source(source);
    if mode == SearchMode::Lyrics {
        return catalog
            .search_tracks_by_lyrics(&request, folder, cancel)
            .await;
    }
    if searched.scope == SearchScope::Live && source.is_none() {
        return Err(LibraryError::InvalidRequest("No source selected".into()));
    }
    let request = request.offline(offline(owner, source));
    catalog
        .search(folder, &request, &catalog_sections(searched), cancel)
        .await
}

/// The sources among `source`, or every source, whose server does not answer and whose files
/// this device does not reach through a folder mapping.
fn offline(owner: &super::SourceOwner, source: Option<SourceKey>) -> Vec<SourceKey> {
    let settings = owner.shared.settings.load();
    (settings.sources.configured.iter())
        .filter(|configured| configured.local_access.is_none())
        .map(|configured| &configured.configuration.source_id)
        .filter(|id| {
            owner
                .cached_client(id)
                .is_some_and(|client| client.is_unreachable())
        })
        .filter_map(|id| owner.shared.catalog.source_key(id))
        .filter(|key| source.is_none_or(|source| source == *key))
        .collect()
}
