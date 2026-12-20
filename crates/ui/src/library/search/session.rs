use super::*;

fn search_result_matches(
    kind: RecentSearchKind,
    media_uri: &str,
    current: &crate::widgets::mounted_route::RouteCurrentTrack,
) -> bool {
    use rufin_core::collection_context::CollectionTarget;
    let target = match kind {
        RecentSearchKind::Track => return media_uri == current.media_uri,
        RecentSearchKind::Album => CollectionTarget::Album(media_uri.to_owned()),
        RecentSearchKind::Artist => CollectionTarget::Artist {
            id: media_uri.to_owned(),
            album_artist: false,
        },
    };
    current.context.as_ref().is_some_and(|context| {
        rufin_core::collection_context::plays_context(&target.context_id(), &context.context_id)
    })
}

pub struct SearchPreview {
    pub title: String,
    pub subtitle: String,
    pub artwork: ArtworkBinding,
    pub lyrics: Option<library::LyricsSnippet>,
    /// How long it is, for what a plugin found that says so.
    pub duration: String,
}

/// How many results the header's dropdown shows; the Search page lists every one.
pub const SEARCH_PREVIEW_LIMIT: usize = 30;

/// A search result: a track, album or artist as Search shows it, another row of the library,
/// a station, or what a plugin found.
pub(super) enum Found {
    Item(Arc<SearchItem>),
    Row(Arc<library::Row>),
    Station(Arc<Station>),
    Plugin(Arc<PluginFound>),
}

/// What is under the title of a result a plugin found: its subtitle, then the plugin's name.
pub(super) fn found_subtitle(found: &PluginFound) -> String {
    if found.subtitle.is_empty() {
        found.from.clone()
    } else {
        format!("{} · {}", found.subtitle, found.from)
    }
}

/// How long a result a plugin found is, as a track's duration shows; nothing for one that
/// does not say.
pub(super) fn found_duration(found: &PluginFound) -> String {
    found
        .duration_millis
        .map(|millis| rufin_core::settings::presentation::format_duration((millis / 1_000) as u32))
        .unwrap_or_default()
}

/// How a section's results show: tracks, albums and artists as Search's own rows, the other
/// kinds as their lists show them, stations as the Radio page's cards, what plugins found as
/// rows of its own.
pub(super) fn section_kind(section: SearchSection) -> SectionKind {
    match section {
        SearchSection::Tracks
        | SearchSection::Albums
        | SearchSection::Artists
        | SearchSection::AlbumArtists => SectionKind::Items,
        SearchSection::Genres
        | SearchSection::Moods
        | SearchSection::Playlists
        | SearchSection::SmartPlaylists => SectionKind::Rows,
        SearchSection::Stations => SectionKind::Stations,
        SearchSection::Plugins => SectionKind::Plugins,
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum SectionKind {
    Items,
    Rows,
    Stations,
    Plugins,
}

/// The results of one section.
#[derive(Clone)]
pub(super) enum SectionRows {
    Items(Rows<SearchItem>),
    Rows(Rows<library::Row>),
    Stations(Rows<Station>),
    Plugins(Rows<PluginFound>),
}

/// The first rows a section read.
enum Seed {
    Items(Vec<SearchItem>),
    Rows(Vec<library::Row>),
    Stations(Vec<Station>),
    Plugins(Vec<PluginFound>),
}

impl SectionRows {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Items(rows) => rows.len(),
            Self::Rows(rows) => rows.len(),
            Self::Stations(rows) => rows.len(),
            Self::Plugins(rows) => rows.len(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn found(&self, index: usize) -> Option<Found> {
        match self {
            Self::Items(rows) => rows.ready(index).map(Found::Item),
            Self::Rows(rows) => rows.ready(index).map(Found::Row),
            Self::Stations(rows) => rows.ready(index).map(Found::Station),
            Self::Plugins(rows) => rows.ready(index).map(Found::Plugin),
        }
    }

    fn list_model(&self) -> crate::widgets::view_model::RowList {
        match self {
            Self::Items(rows) => rows.list_model(),
            Self::Rows(rows) => rows.list_model(),
            Self::Stations(rows) => rows.list_model(),
            Self::Plugins(rows) => rows.list_model(),
        }
    }

    /// Shows `len` results with `seed` first, or none when the section was not searched.
    fn replace(&self, len: usize, seed: Option<Seed>, same: bool) {
        match (self, seed) {
            (Self::Items(rows), Some(Seed::Items(seed))) => rows.replace(len, 0, seed, same),
            (Self::Rows(rows), Some(Seed::Rows(seed))) => rows.replace(len, 0, seed, same),
            (Self::Stations(rows), Some(Seed::Stations(seed))) => rows.replace(len, 0, seed, same),
            (Self::Plugins(rows), Some(Seed::Plugins(seed))) => rows.replace(len, 0, seed, same),
            (Self::Items(rows), _) => rows.replace(len, 0, Vec::new(), same),
            (Self::Rows(rows), _) => rows.replace(len, 0, Vec::new(), same),
            (Self::Stations(rows), _) => rows.replace(len, 0, Vec::new(), same),
            (Self::Plugins(rows), _) => rows.replace(len, 0, Vec::new(), same),
        }
    }

    fn on_read(&self, handler: Rc<dyn Fn()>) {
        match self {
            Self::Items(rows) => rows.on_read(handler),
            Self::Rows(rows) => rows.on_read(handler),
            Self::Stations(rows) => rows.on_read(handler),
            Self::Plugins(rows) => rows.on_read(handler),
        }
    }

    fn show_changes(
        &self,
        source: &rufin_core::runtime::SourceHandle,
        changed: &rufin_core::source::feed::Changed,
        view: Option<&rufin_core::view::View>,
    ) {
        match self {
            Self::Items(rows) => rows.show_changes(source, changed, view),
            Self::Rows(rows) => rows.show_changes(source, changed, view),
            Self::Stations(_) | Self::Plugins(_) => {}
        }
    }
}

/// What a Search page found and the first rows of each section it shows.
type FoundPage = (Arc<rufin_core::view::View>, Vec<(SearchSection, Seed)>);

/// The first window of `section`'s results of the Search page `view`, from `range`.
async fn read_section(
    view: &rufin_core::view::View,
    section: SearchSection,
    range: std::ops::Range<usize>,
    cancel: &ReadCancellation,
) -> library::LibraryResult<Seed> {
    Ok(match section_kind(section) {
        SectionKind::Items => Seed::Items(search_items(
            view.search_rows(section, range, cancel).await?,
        )),
        SectionKind::Rows => Seed::Rows(
            (view.search_rows(section, range, cancel).await?)
                .into_iter()
                .map(|(row, _)| row)
                .collect(),
        ),
        SectionKind::Stations => Seed::Stations(view.search_stations(range, cancel).await?),
        SectionKind::Plugins => Seed::Plugins(view.search_found(range)),
    })
}

/// The Search page `view` with the first window of each section's rows.
async fn found(
    view: Arc<rufin_core::view::View>,
    cancel: &ReadCancellation,
) -> library::LibraryResult<FoundPage> {
    let mut seeds = Vec::new();
    for section in view.search_sections() {
        let seed = read_section(
            &view,
            section,
            0..crate::widgets::view_model::WINDOW,
            cancel,
        )
        .await?;
        seeds.push((section, seed));
    }
    Ok((view, seeds))
}

/// How many rows `section` lists: the results found so far, and one more that stands for
/// the server's next page while it may hold more.
fn listed(view: &rufin_core::view::View, section: SearchSection) -> usize {
    let (len, more) = view.search_len(section);
    len + usize::from(more)
}

/// One current query shared by the header and the Search route.
pub struct SearchSession {
    source: rufin_core::runtime::SourceHandle,
    runtime: tokio::runtime::Handle,
    /// The Search page that found the shown results; it says what a committed change means
    /// for them, and their rows read their windows from it.
    view: Rc<RefCell<Option<Arc<rufin_core::view::View>>>>,
    /// The library the search runs or waits in.
    searched_in: RefCell<Option<rufin_core::runtime::SelectedLibrary>>,
    query: RefCell<String>,
    mode: Cell<library::SearchMode>,
    /// The results of every section by [`SearchSection::index`], which the header and the
    /// Search page show; a section the search did not show has none.
    pub(super) rows: Vec<SectionRows>,
    /// The sections the shown results are of, in their order.
    sections: RefCell<Vec<SearchSection>>,
    /// The rows the header shows, held so their window stays read wherever the page scrolls.
    previewed: RefCell<Vec<RowItem>>,
    status: Cell<&'static str>,
    pub(super) revision: Cell<u64>,
    generation: Cell<u64>,
    debounce: RefCell<Option<glib::SourceId>>,
    cancellation: RefCell<Option<ReadCancellation>>,
    observers: RefCell<Vec<Weak<dyn Fn()>>>,
    /// The section the Search page shows.
    pub(super) section: Cell<SearchSection>,
}

impl SearchSession {
    /// Shows what the Search page `view` found, `seeds` its first rows. The same search read
    /// again keeps its rows in place until their windows are read, so their selection stays.
    fn show_found(
        &self,
        view: Option<Arc<rufin_core::view::View>>,
        seeds: Vec<(SearchSection, Seed)>,
    ) {
        let same = match (&view, &*self.view.borrow()) {
            (Some(view), Some(previous)) => view.same_list(previous),
            _ => false,
        };
        self.view.replace(view.clone());
        let mut seeds = seeds;
        let sections = seeds
            .iter()
            .map(|(section, _)| *section)
            .collect::<Vec<_>>();
        for section in SearchSection::ALL {
            let seed = (seeds.iter().position(|(seeded, _)| *seeded == section))
                .map(|at| seeds.swap_remove(at).1);
            let len = match (&view, &seed) {
                (Some(view), Some(_)) => listed(view, section),
                _ => 0,
            };
            self.rows[section.index()].replace(len, seed, same);
        }
        if !sections.is_empty() && !sections.contains(&self.section.get()) {
            self.section.set(sections[0]);
        }
        self.sections.replace(sections);
        self.previewed.replace(
            self.rows
                .iter()
                .flat_map(|rows| {
                    let list = rows.list_model();
                    (0..SEARCH_PREVIEW_LIMIT.min(rows.len()) as u32)
                        .filter_map(move |position| list.item(position).and_downcast())
                })
                .collect(),
        );
    }

    /// Takes the length of `section` after a read of its rows, which may have found the
    /// server's next page or the end of its results.
    fn take_len(&self, section: SearchSection) {
        let Some(view) = self.view.borrow().clone() else {
            return;
        };
        let rows = &self.rows[section.index()];
        let len = listed(&view, section);
        if rows.len() == len {
            return;
        }
        let emptied = rows.is_empty() != (len == 0);
        rows.replace(len, None, true);
        if emptied {
            self.revision.set(self.revision.get().wrapping_add(1));
            self.notify();
        }
    }

    /// The read result at `index` of `section`.
    fn found_at(&self, section: SearchSection, index: usize) -> Option<Found> {
        self.rows[section.index()].found(index)
    }

    /// The read track, album or artist at `index` of `section`.
    fn item(&self, section: SearchSection, index: usize) -> Option<Arc<SearchItem>> {
        match self.found_at(section, index)? {
            Found::Item(item) => Some(item),
            _ => None,
        }
    }

    /// The sections the shown results are of, in their order.
    pub fn sections(&self) -> Vec<SearchSection> {
        self.sections.borrow().clone()
    }

    pub fn new(
        source: rufin_core::runtime::SourceHandle,
        runtime: tokio::runtime::Handle,
    ) -> Rc<Self> {
        let view = Rc::new(RefCell::new(None::<Arc<rufin_core::view::View>>));
        let rows = SearchSection::ALL
            .into_iter()
            .map(|section| {
                let view = Rc::clone(&view);
                let read = move |range, cancel: ReadCancellation| {
                    let view = view.borrow().clone();
                    async move {
                        let Some(view) = view else {
                            return Ok(None);
                        };
                        read_section(&view, section, range, &cancel)
                            .await
                            .map(Some)
                            .map_err(|error| error.to_string())
                    }
                };
                let runtime = runtime.clone();
                match section_kind(section) {
                    SectionKind::Items => SectionRows::Items(Rows::paged(
                        runtime,
                        0,
                        Rc::new(move |range, cancel| {
                            let read = read(range, cancel);
                            Box::pin(async move {
                                Ok(match read.await? {
                                    Some(Seed::Items(items)) => items,
                                    _ => Vec::new(),
                                })
                            })
                        }),
                    )),
                    SectionKind::Rows => SectionRows::Rows(Rows::paged(
                        runtime,
                        0,
                        Rc::new(move |range, cancel| {
                            let read = read(range, cancel);
                            Box::pin(async move {
                                Ok(match read.await? {
                                    Some(Seed::Rows(rows)) => rows,
                                    _ => Vec::new(),
                                })
                            })
                        }),
                    )),
                    SectionKind::Stations => SectionRows::Stations(Rows::paged(
                        runtime,
                        0,
                        Rc::new(move |range, cancel| {
                            let read = read(range, cancel);
                            Box::pin(async move {
                                Ok(match read.await? {
                                    Some(Seed::Stations(stations)) => stations,
                                    _ => Vec::new(),
                                })
                            })
                        }),
                    )),
                    SectionKind::Plugins => SectionRows::Plugins(Rows::paged(
                        runtime,
                        0,
                        Rc::new(move |range, cancel| {
                            let read = read(range, cancel);
                            Box::pin(async move {
                                Ok(match read.await? {
                                    Some(Seed::Plugins(found)) => found,
                                    _ => Vec::new(),
                                })
                            })
                        }),
                    )),
                }
            })
            .collect::<Vec<_>>();
        Rc::new_cyclic(|session: &Weak<Self>| {
            for (section, rows) in SearchSection::ALL.into_iter().zip(&rows) {
                let session = session.clone();
                rows.on_read(Rc::new(move || {
                    if let Some(session) = session.upgrade() {
                        session.take_len(section);
                    }
                }));
            }
            Self {
                source,
                runtime,
                view,
                searched_in: RefCell::new(None),
                query: RefCell::new(String::new()),
                mode: Cell::new(library::SearchMode::Title),
                rows,
                sections: RefCell::new(Vec::new()),
                previewed: Default::default(),
                status: Cell::new("initial"),
                revision: Cell::new(0),
                generation: Cell::new(0),
                debounce: RefCell::new(None),
                cancellation: RefCell::new(None),
                observers: RefCell::new(Vec::new()),
                section: Cell::new(SearchSection::Tracks),
            }
        })
    }
}

impl SearchSession {
    /// Plays a recent search result at `placement` as core plays it outside a page.
    pub fn play_recent(
        result: &RecentSearchResult,
        catalog: &Rc<CatalogUi>,
        placement: QueuePlacement,
    ) {
        catalog
            .settings
            .update_app_settings("recent search", |settings| {
                settings.remember_search_result(result.clone())
            });
        let media_uri = result.media_uri.clone();
        let source = catalog.products.source.clone();
        crate::menus::media_menus::play_when_read(catalog.shell(), async move {
            let selected = source.selected_library();
            let cancel = ReadCancellation::new();
            source
                .play_uri(&media_uri, selected.as_ref(), placement, false, &cancel)
                .await
                .map(Some)
                .map_err(|error| error.to_string())
        });
    }

    /// Opens a recent album or artist result; a track plays.
    pub fn activate_recent(result: &RecentSearchResult, catalog: &Rc<CatalogUi>) {
        let Some(route) = Route::of_uri(&result.media_uri) else {
            Self::play_recent(result, catalog, QueuePlacement::Now);
            return;
        };
        catalog
            .settings
            .update_app_settings("recent search", |settings| {
                settings.remember_search_result(result.clone())
            });
        catalog.open_route(route);
    }

    pub fn observe(&self, callback: impl Fn() + 'static) -> Rc<dyn Fn()> {
        let callback: Rc<dyn Fn()> = Rc::new(callback);
        self.observers.borrow_mut().push(Rc::downgrade(&callback));
        callback
    }

    fn notify(&self) {
        let callbacks: Vec<_> = self
            .observers
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        self.observers
            .borrow_mut()
            .retain(|observer| observer.strong_count() != 0);
        for callback in callbacks {
            callback();
        }
    }

    pub fn query(&self) -> String {
        self.query.borrow().clone()
    }

    pub fn mode(&self) -> library::SearchMode {
        self.mode.get()
    }

    pub fn set_mode(self: &Rc<Self>, mode: library::SearchMode) {
        if self.mode.replace(mode) == mode {
            return;
        }
        if mode == library::SearchMode::Lyrics {
            self.section.set(SearchSection::Tracks);
        }
        self.schedule();
    }

    pub fn status(&self) -> &'static str {
        self.status.get()
    }

    pub fn set_section(&self, section: SearchSection) {
        self.section.set(section);
        self.notify();
    }

    /// Searches again when what Search shows changed: where it looks or its sections.
    pub fn follow_settings(self: &Rc<Self>) {
        if !self.query.borrow().is_empty() {
            self.refresh();
        }
    }

    pub fn set_query(self: &Rc<Self>, query: &str) {
        let query = query.trim();
        if *self.query.borrow() == query {
            return;
        }
        self.query.replace(query.to_owned());
        self.schedule();
    }

    fn cancel(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        if let Some(source) = self.debounce.borrow_mut().take() {
            source.remove();
        }
        if let Some(cancellation) = self.cancellation.borrow_mut().take() {
            cancellation.cancel();
        }
    }

    pub fn refresh(self: &Rc<Self>) {
        self.schedule();
        self.submit();
    }

    fn schedule(self: &Rc<Self>) {
        self.cancel();
        self.searched_in.replace(self.source.selected_library());
        self.show_found(None, Vec::new());
        self.revision.set(self.revision.get().wrapping_add(1));
        if self.query.borrow().is_empty()
            || (rufin_core::route::Route::Search.requires_selected_source(self.mode())
                && self.source.selected_library().is_none())
            || (self.mode() == library::SearchMode::Lyrics
                && self.query.borrow().chars().nth(1).is_none())
        {
            self.status.set("initial");
        } else {
            self.status.set("loading");
            let weak = Rc::downgrade(self);
            self.debounce.replace(Some(glib::timeout_add_local_once(
                SEARCH_DEBOUNCE,
                move || {
                    if let Some(session) = weak.upgrade() {
                        session.debounce.borrow_mut().take();
                        session.submit();
                    }
                },
            )));
        }
        self.notify();
    }

    /// Enter also submits a one-character lyric query, but never repeats a running or finished query.
    pub fn submit(self: &Rc<Self>) {
        let single_lyric = self.mode() == library::SearchMode::Lyrics
            && self.status.get() == "initial"
            && !self.query.borrow().is_empty();
        if (self.status.get() != "loading" && !single_lyric) || self.cancellation.borrow().is_some()
        {
            return;
        }
        if let Some(source) = self.debounce.borrow_mut().take() {
            source.remove();
        }
        let generation = self.generation.get();
        let cancellation = ReadCancellation::new();
        self.cancellation.replace(Some(cancellation.clone()));
        if single_lyric {
            self.status.set("loading");
            self.revision.set(self.revision.get().wrapping_add(1));
            self.notify();
        }
        let options = rufin_core::view::OpenOptions {
            filter: self.query(),
            search_mode: self.mode(),
            ..Default::default()
        };
        let source = self.source.clone();
        let reading = self.source.reading();
        let selected = self.source.selected_library();
        let task = self.runtime.spawn(async move {
            let opened = source
                .open(
                    Route::Search,
                    selected,
                    options,
                    library::RouteSeedWindow::top(),
                    true,
                    &cancellation,
                )
                .await?;
            found(opened.view, &cancellation).await
        });
        self.show(task, reading, generation);
    }

    /// Handles a committed change as the Search page that found the results says: shows it
    /// in them, reads them again keeping them shown, or searches again in the library
    /// selected now. A search still running hears of the change from its own read.
    pub fn apply_changed(self: &Rc<Self>, changed: &rufin_core::source::feed::Changed) {
        let view = self.view.borrow().clone();
        for rows in &self.rows {
            rows.show_changes(&self.source, changed, view.as_deref());
        }
        let current = self.source.selected_library();
        let Some(view) = view else {
            // A search that found nothing yet, such as one waiting for a source, runs again
            // when core says the Search page opens again.
            let searched_in = self.searched_in.borrow().clone();
            if rufin_core::view::refresh_unread(
                &Route::Search,
                searched_in.as_ref(),
                current.as_ref(),
                changed,
            ) == rufin_core::view::Refresh::Reopen
            {
                self.refresh();
            }
            return;
        };
        match view.refresh(current.as_ref(), changed) {
            rufin_core::view::Refresh::Nothing => {}
            rufin_core::view::Refresh::Reread => self.reread(view),
            rufin_core::view::Refresh::Reopen => self.refresh(),
        }
    }

    /// Reads the Search page `view` again, keeping its results shown until then.
    fn reread(self: &Rc<Self>, view: Arc<rufin_core::view::View>) {
        self.cancel();
        let generation = self.generation.get();
        let cancellation = ReadCancellation::new();
        self.cancellation.replace(Some(cancellation.clone()));
        let reading = self.source.reading();
        let task = self.runtime.spawn(async move {
            let opened = view
                .reread(
                    view.options().clone(),
                    library::RouteSeedWindow::top(),
                    &cancellation,
                )
                .await?;
            found(opened.view, &cancellation).await
        });
        self.show(task, reading, generation);
    }

    /// Shows what the Search page `task` reads, unless another read started since, with what
    /// changed while it read.
    fn show(
        self: &Rc<Self>,
        task: tokio::task::JoinHandle<library::LibraryResult<FoundPage>>,
        reading: rufin_core::shown::Reading,
        generation: u64,
    ) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task
                .await
                .map_err(|error| error.to_string())
                .and_then(|found| found.map_err(|error| error.to_string()));
            let Some(session) = weak.upgrade() else {
                return;
            };
            if session.generation.get() != generation {
                return;
            }
            session.cancellation.borrow_mut().take();
            match result {
                Ok((view, seeds)) => {
                    session.show_found(Some(view), seeds);
                    session.status.set("results");
                    // What committed while it searched reaches the results as any other change.
                    if let Some(missed) = reading.missed() {
                        session.apply_changed(&missed);
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "failed to load Search results");
                    session.status.set("error");
                }
            }
            session.revision.set(session.revision.get().wrapping_add(1));
            session.notify();
        });
    }

    /// The first results of each section the header shows, in the sections' order: a share
    /// of [`SEARCH_PREVIEW_LIMIT`] each, tracks taking two places to the others' one.
    pub fn previews(&self) -> Vec<(SearchSection, Vec<SearchPreview>)> {
        let sections = self.sections();
        // The rows read from the top; the one that stands for a next page is not one.
        let lengths = sections
            .iter()
            .map(|section| {
                (0..SEARCH_PREVIEW_LIMIT)
                    .take_while(|position| self.found_at(*section, *position).is_some())
                    .count()
            })
            .collect::<Vec<_>>();
        let mut counts = vec![0; sections.len()];
        let mut total = 0;
        while total < SEARCH_PREVIEW_LIMIT {
            let previous = total;
            for (index, section) in sections.iter().enumerate() {
                let places = if *section == SearchSection::Tracks {
                    2
                } else {
                    1
                };
                for _ in 0..places {
                    if total < SEARCH_PREVIEW_LIMIT && counts[index] < lengths[index] {
                        counts[index] += 1;
                        total += 1;
                    }
                }
            }
            if total == previous {
                break;
            }
        }
        sections
            .into_iter()
            .zip(counts)
            .map(|(section, count)| {
                let previews = (0..count)
                    .filter_map(|position| self.found_at(section, position))
                    .map(|found| preview(&found))
                    .collect();
                (section, previews)
            })
            .collect()
    }

    /// Opens result `index` of `section`: a track or station plays, what a plugin found runs
    /// its first action, another result opens its page.
    pub fn activate(&self, section: SearchSection, index: usize, catalog: &Rc<CatalogUi>) {
        match self.found_at(section, index) {
            Some(Found::Item(item)) => item.activate(catalog),
            Some(Found::Row(row)) => {
                if let Some(route) = Route::of_row(&row) {
                    catalog.open_route(route);
                }
            }
            Some(Found::Station(station)) => {
                crate::library::radio::play_card(catalog.shell(), &station, None);
            }
            Some(Found::Plugin(found)) => run_first(catalog.shell(), &found),
            None => {}
        }
    }

    /// Whether choosing result `index` of `section` does anything: what a plugin found that
    /// offers no action does nothing.
    pub fn chooses(&self, section: SearchSection, index: usize) -> bool {
        match self.found_at(section, index) {
            Some(Found::Plugin(found)) => !found.actions.is_empty(),
            Some(_) => true,
            None => false,
        }
    }

    /// Plays result `row` at `placement` as the Search page that found it plays its rows.
    pub(super) fn play_row(
        &self,
        row: library::Row,
        placement: QueuePlacement,
        catalog: &CatalogUi,
    ) {
        let Some(view) = self.view.borrow().clone() else {
            return;
        };
        crate::menus::media_menus::play_when_read(catalog.shell(), async move {
            let cancel = ReadCancellation::new();
            view.play(&row, 0, placement, false, &cancel)
                .await
                .map_err(|error| error.to_string())
        });
    }

    pub fn play(
        &self,
        section: SearchSection,
        index: usize,
        catalog: &Rc<CatalogUi>,
        placement: QueuePlacement,
    ) {
        match self.found_at(section, index) {
            Some(Found::Item(item)) => item.play(catalog, placement),
            Some(Found::Row(row)) => self.play_row((*row).clone(), placement, catalog),
            Some(Found::Station(station)) => {
                crate::library::radio::play_card(catalog.shell(), &station, None);
            }
            // Rufin plays nothing of what a plugin found: its first action runs.
            Some(Found::Plugin(found)) => run_first(catalog.shell(), &found),
            None => {}
        }
    }

    pub fn preview_matches(
        &self,
        section: SearchSection,
        index: usize,
        current: &crate::widgets::mounted_route::RouteCurrentTrack,
    ) -> bool {
        self.item(section, index).is_some_and(|item| {
            let (kind, uri) = match &*item {
                SearchItem::Track(row, _) => (RecentSearchKind::Track, row.media_uri.as_str()),
                SearchItem::Album(row) => (RecentSearchKind::Album, row.media_uri.as_str()),
                SearchItem::Artist(row) => (RecentSearchKind::Artist, row.media_uri.as_str()),
            };
            search_result_matches(kind, uri, current)
        })
    }

    pub fn recent_matches(
        result: &RecentSearchResult,
        current: &crate::widgets::mounted_route::RouteCurrentTrack,
    ) -> bool {
        search_result_matches(result.kind, &result.media_uri, current)
    }

    /// The library row of a result, when it is read; a station has none, nor has what a
    /// plugin found.
    fn row(&self, section: SearchSection, index: usize) -> Option<library::Row> {
        match self.found_at(section, index)? {
            Found::Item(item) => Some(item.row()),
            Found::Row(row) => Some((*row).clone()),
            Found::Station(_) | Found::Plugin(_) => None,
        }
    }

    /// Whether result `index` of `section` has a menu: a station has none, nor has what a
    /// plugin found that offers no action.
    pub fn has_menu(&self, section: SearchSection, index: usize) -> bool {
        match self.found_at(section, index) {
            Some(Found::Plugin(found)) => !found.actions.is_empty(),
            Some(Found::Station(_)) | None => false,
            Some(Found::Item(_) | Found::Row(_)) => true,
        }
    }

    /// What the menu of result `index` of `section` offers, as rows for a surface that lists
    /// them itself.
    pub fn menu_rows(
        &self,
        section: SearchSection,
        index: usize,
        target: &gtk::Widget,
        shell: &Rc<crate::shell::shell::Shell>,
    ) -> Vec<(String, Option<gtk::gio::Icon>, Rc<dyn Fn()>)> {
        use crate::menus::media_menus::{found_actions, row_actions};
        match self.found_at(section, index) {
            Some(Found::Plugin(found)) => found_actions(target, shell, &found),
            _ => (self.row(section, index))
                .map(|row| row_actions(target, shell, &row))
                .unwrap_or_default(),
        }
    }

    pub fn present_context(
        self: &Rc<Self>,
        section: SearchSection,
        index: usize,
        target: &gtk::Widget,
        catalog: &Rc<CatalogUi>,
    ) {
        match self.found_at(section, index) {
            Some(Found::Item(item)) => item.present_context(target, catalog, None),
            Some(Found::Row(row)) => {
                present_row_menu(target, catalog.shell(), (*row).clone(), None, None)
            }
            Some(Found::Plugin(found)) => {
                crate::menus::media_menus::present_found_menu(target, catalog.shell(), &found, None)
            }
            Some(Found::Station(_)) | None => {}
        }
    }
}

/// Runs the first action of a result a plugin found; one that offers none does nothing.
pub(super) fn run_first(shell: &crate::shell::shell::Shell, found: &PluginFound) {
    if let Some(action) = found.actions.first() {
        crate::menus::media_menus::run_found(shell, found, action);
    }
}

/// How the header shows a result: its name, what is under it and its picture.
fn preview(found: &Found) -> SearchPreview {
    let opaque = |binding: &Option<Vec<u8>>| {
        binding
            .as_deref()
            .map(ArtworkBinding::opaque)
            .unwrap_or_default()
    };
    match found {
        Found::Item(item) => SearchPreview {
            title: item.title().to_owned(),
            subtitle: item.subtitle().to_owned(),
            artwork: item.artwork(),
            lyrics: item.lyrics().cloned(),
            duration: String::new(),
        },
        Found::Row(row) => {
            let (title, artwork) = match &**row {
                library::Row::Tag(tag) => (tag.name.clone(), opaque(&tag.artwork_binding)),
                library::Row::Playlist(library::PlaylistListRow::Playlist(playlist)) => (
                    playlist.name.clone(),
                    crate::widgets::library_fields::playlist_artwork(playlist)
                        .into_iter()
                        .next()
                        .unwrap_or_default(),
                ),
                library::Row::Playlist(library::PlaylistListRow::SmartPlaylist(smart)) => {
                    (smart.name.clone(), opaque(&smart.artwork_binding))
                }
                _ => (String::new(), ArtworkBinding::default()),
            };
            SearchPreview {
                title,
                subtitle: String::new(),
                artwork,
                lyrics: None,
                duration: String::new(),
            }
        }
        Found::Station(station) => SearchPreview {
            title: station.name.clone(),
            subtitle: station.description.clone(),
            artwork: opaque(&station.artwork_binding),
            lyrics: None,
            duration: String::new(),
        },
        Found::Plugin(found) => SearchPreview {
            title: found.title.clone(),
            subtitle: found_subtitle(found),
            artwork: opaque(&found.artwork_binding),
            lyrics: None,
            duration: found_duration(found),
        },
    }
}

impl Drop for SearchSession {
    fn drop(&mut self) {
        self.cancel();
    }
}
