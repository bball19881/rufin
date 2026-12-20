//! What the command center finds: the first results of each section Search shows for what is
//! typed.

use super::*;
use library::{ReadCancellation, SearchSection};
use rufin_core::route::Route;
use rufin_core::settings::app::{RecentSearchKind, RecentSearchResult};
use rufin_core::settings::presentation;

/// How many results of each section the command center lists, as on GTK.
const SHOWN: usize = 30;

pub(super) fn routes() -> Router<ProductHandles> {
    Router::new().route("/api/search", get(find)).route(
        "/api/search/recent",
        get(recent).post(remember).delete(forget),
    )
}

/// The results opened from a search, newest first, as every client lists them.
async fn recent(State(products): State<ProductHandles>) -> Result<Response<Body>, Error> {
    let settings = products.settings.load();
    let results = settings.recent_search_results.iter().map(|result| {
        json!({"kind":result.kind,"uri":result.media_uri,"title":result.title,"subtitle":result.subtitle})
    });
    Ok(json_response(
        StatusCode::OK,
        json!({"results":results.collect::<Vec<_>>()}),
    ))
}

/// Remembers a result that was opened or played from the search, with its cover.
async fn remember(
    State(products): State<ProductHandles>,
    request: Request<Body>,
) -> Result<Response<Body>, Error> {
    #[derive(Deserialize)]
    struct Input {
        kind: RecentSearchKind,
        uri: String,
        title: String,
        #[serde(default)]
        subtitle: String,
    }
    let input: Input = body(request).await?;
    let artwork_binding = products
        .library
        .artwork_bindings(std::slice::from_ref(&input.uri), &ReadCancellation::new())
        .await
        .map_err(internal)?
        .pop()
        .flatten();
    let settings = products.settings.clone();
    let changed = crate::language::blocking(move || {
        settings.remember_search_result(RecentSearchResult {
            kind: input.kind,
            media_uri: input.uri,
            title: input.title,
            subtitle: input.subtitle,
            artwork_binding,
        })
    })
    .await
    .map_err(internal)?
    .map_err(internal)?;
    Ok(json_response(StatusCode::OK, json!({"changed":changed})))
}

/// Forgets the result `kind` and `uri` name, or with neither all of them.
async fn forget(
    State(products): State<ProductHandles>,
    request: Request<Body>,
) -> Result<Response<Body>, Error> {
    #[derive(Deserialize)]
    struct Input {
        kind: Option<RecentSearchKind>,
        uri: Option<String>,
    }
    let input: Input = body(request).await?;
    let one = input.kind.zip(input.uri);
    let settings = products.settings.clone();
    let changed = crate::language::blocking(move || match one {
        Some((kind, uri)) => settings.remove_search_result(kind, &uri),
        None => settings.clear_search_results(),
    })
    .await
    .map_err(internal)?
    .map_err(internal)?;
    Ok(json_response(StatusCode::OK, json!({"changed":changed})))
}

/// A result a plugin found, as Search lists it: `from` is the plugin's name, and each of
/// `actions` runs with POST /api/plugins {operation: "found", plugin, function, row}, `row`
/// being the result's own, handed back as it is.
pub(super) fn found_json(
    products: &ProductHandles,
    found: &rufin_core::plugins::PluginFound,
) -> Value {
    // Its length as a track's is written.
    let duration = found
        .duration_millis
        .map(|millis| rufin_core::settings::presentation::format_duration((millis / 1000) as u32));
    json!({
        "from":found.from,"title":found.title,"subtitle":found.subtitle,
        "duration_ms":found.duration_millis,"duration":duration,
        "picture":found.artwork_binding.as_deref().map(media::picture),
        "artwork_previews":artwork_previews(products, found.artwork_binding.iter()),
        "actions":found.actions,"row":found.row,
    })
}

/// The first results `q` finds of each section Search shows, in their order, by title or, with
/// `mode=lyrics`, tracks by their lyrics; each row as a page lists it, a track with the lyrics
/// that matched, and each station as the Radio page lists it. `page` is the Search page of the
/// same query.
async fn find(
    State(products): State<ProductHandles>,
    Query(parameters): Query<HashMap<String, String>>,
) -> Result<Response<Body>, Error> {
    let mut token = page::PageToken::selected(&products);
    token.route = Route::Search;
    token.options.filter = parameters
        .get("q")
        .map(|query| query.trim().to_owned())
        .unwrap_or_default();
    if parameters.get("mode").map(String::as_str) == Some("lyrics") {
        token.options.search_mode = library::SearchMode::Lyrics;
    }
    if token.options.filter.is_empty() {
        return Ok(json_response(StatusCode::OK, json!({"sections":[]})));
    }
    let opened = page::open(&products, token, 0, 0).await?;
    let settings = products.settings.load();
    let cancel = ReadCancellation::new();
    let mut sections = Vec::new();
    for section in opened.view.search_sections() {
        let title = localization::tr(presentation::search_section_title(section));
        if section == SearchSection::Stations {
            let stations = opened
                .view
                .search_stations(0..SHOWN, &cancel)
                .await
                .map_err(page::read_error)?;
            let stations = stations
                .iter()
                .map(|station| crate::stations::station_json(&products, station));
            sections.push(
                json!({"section":section,"title":title,"stations":stations.collect::<Vec<_>>()}),
            );
            continue;
        }
        if section == SearchSection::Plugins {
            let found = opened.view.search_found(0..SHOWN);
            let found = found.iter().map(|found| found_json(&products, found));
            sections
                .push(json!({"section":section,"title":title,"found":found.collect::<Vec<_>>()}));
            continue;
        }
        let rows = opened
            .view
            .search_rows(section, 0..SHOWN, &cancel)
            .await
            .map_err(page::read_error)?;
        let rows = rows.iter().map(|(row, lyrics)| {
            let mut item = browser::row_data(
                &products,
                row,
                true,
                &rufin_core::menu::menu(&products.source, &settings, row),
                &opened.token,
                Some(&opened.view),
            );
            if let Some(lyrics) = lyrics {
                item["lyrics"] = page::lyrics_json(lyrics);
            }
            item
        });
        sections.push(json!({"section":section,"title":title,"rows":rows.collect::<Vec<_>>()}));
    }
    Ok(json_response(
        StatusCode::OK,
        json!({"sections":sections,"page":opened.token}),
    ))
}
