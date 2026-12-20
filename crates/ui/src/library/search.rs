use crate::widgets::media_drag::{
    MediaDragSource, install_compact_media_drag_source, install_media_drag_source,
};
use crate::widgets::view_model::item_at_from_item;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use crate::widgets::selection::PlayTarget;
use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::ObjectSubclassIsExt;
use library::ReadCancellation;
use localization::{msgid, tr};
use rufin_core::artwork::ArtworkBinding;
use rufin_core::playback::QueuePlacement;
use rufin_core::plugins::PluginFound;

use crate::favorites::{favorite_button_is_active, set_favorite_button_active};
use crate::library::CatalogUi;
use crate::library::{LibraryField, LibraryLayout};
use crate::widgets::artwork::ArtworkTile;
use crate::widgets::interactions::install_context_menu_openers;
use crate::widgets::mounted_route::{MountedRoute, MountedRouteItemNavigation};

use super::cards;
use super::collection_context::present_track_context_menu;
use super::collections::{
    LibraryCollectionProjection, LibraryPresentationProjection, dynamic_collection_table,
};
use super::grid_cells::{
    CollectionGridCardCell, ReusableCollectionGridCell, collection_grid, install_grid_context,
    install_grid_play,
};
use crate::menus::media_menus::{present_collection_selection_menu, present_row_menu};
use crate::widgets::library_fields::column_fit_width;
use rufin_core::settings::app::{RecentSearchKind, RecentSearchResult};

use super::route_shell::{LibraryPageShell, LibraryToolbarProjection};
use crate::widgets::library_fields::{
    COLLECTION_GRID_MAX_CARD_WIDTH, TrackPresentation, add_field_skeleton_class, column_width,
    opaque_artwork,
};
use crate::widgets::recycled_cells::{RecycledMergedCell, RecycledTextCell, list_cell};
use crate::widgets::view_model::{RowItem, RowList, Rows, connect_row_bind};
use library::SearchSection;
use rufin_core::route::CollectionCategory;
use rufin_core::route::Route;
use rufin_core::route::detail_links::DetailLinks;
use rufin_core::route::detail_links::album_row_artist_links;
use rufin_core::settings::presentation::track_row_field;
use rufin_core::settings::presentation::{album_field, artist_field};
use rufin_core::settings::presentation::{search_section_icon, search_section_title};
use rufin_core::stations::Station;
use rufin_core::view::search_list_key;

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);
pub mod session;
use crate::widgets::lyrics_snippet::LyricsSnippetView;

#[derive(Clone, PartialEq)]
#[expect(clippy::large_enum_variant, reason = "windows of prepared Search rows")]
enum SearchItem {
    Track(library::TrackRow, Option<library::LyricsSnippet>),
    Album(library::AlbumRow),
    Artist(library::ArtistRow),
}

impl library::ShowsState for SearchItem {
    fn state(&self, change: &library::StateChange) -> Option<&library::TrackState> {
        match self {
            Self::Track(row, _) => row.state(change),
            Self::Album(row) => row.state(change),
            Self::Artist(row) => row.state(change),
        }
    }
    fn state_mut(&mut self, change: &library::StateChange) -> Option<&mut library::TrackState> {
        match self {
            Self::Track(row, _) => row.state_mut(change),
            Self::Album(row) => row.state_mut(change),
            Self::Artist(row) => row.state_mut(change),
        }
    }
    fn downloads(&self) -> Option<library::Downloads> {
        match self {
            Self::Track(row, _) => row.downloads(),
            Self::Album(row) => row.downloads(),
            Self::Artist(row) => row.downloads(),
        }
    }
    fn show_downloads(&mut self, read: library::Downloads) -> bool {
        match self {
            Self::Track(row, _) => row.show_downloads(read),
            Self::Album(row) => row.show_downloads(read),
            Self::Artist(row) => row.show_downloads(read),
        }
    }
}

impl SearchItem {
    fn lyrics(&self) -> Option<&library::LyricsSnippet> {
        match self {
            Self::Track(_, snippet) => snippet.as_ref(),
            _ => None,
        }
    }

    fn recent_result(&self) -> RecentSearchResult {
        let (kind, media_uri, artwork_binding) = match self {
            Self::Track(row, _) => (
                RecentSearchKind::Track,
                &row.media_uri,
                &row.artwork_binding,
            ),
            Self::Album(row) => (
                RecentSearchKind::Album,
                &row.media_uri,
                &row.artwork_binding,
            ),
            Self::Artist(row) => (
                RecentSearchKind::Artist,
                &row.media_uri,
                &row.artwork_binding,
            ),
        };
        RecentSearchResult {
            kind,
            media_uri: media_uri.clone(),
            title: self.title().to_owned(),
            subtitle: self.subtitle().to_owned(),
            artwork_binding: artwork_binding.clone(),
        }
    }
    fn drag_source(&self, _: &CatalogUi) -> Option<MediaDragSource> {
        Some(MediaDragSource::capture_target(self.play_target()))
    }
    fn play_target(&self) -> PlayTarget {
        match self {
            Self::Track(row, _) => PlayTarget::of_track(row),
            Self::Album(row) => PlayTarget::of_album(row),
            Self::Artist(row) => PlayTarget::of_artist(row),
        }
    }

    /// The row it shows.
    fn row(&self) -> library::Row {
        match self {
            Self::Track(row, _) => library::Row::Track(row.clone()),
            Self::Album(row) => library::Row::Album(row.clone()),
            Self::Artist(row) => library::Row::Artist(row.clone()),
        }
    }

    fn media_uri(&self) -> Option<&str> {
        match self {
            Self::Track(row, _) => Some(&row.media_uri),
            _ => None,
        }
    }
    fn title(&self) -> &str {
        match self {
            Self::Track(row, _) => &row.title,
            Self::Album(row) => &row.title,
            Self::Artist(row) => &row.name,
        }
    }
    fn artwork(&self) -> ArtworkBinding {
        let bytes = match self {
            Self::Track(row, _) => &row.artwork_binding,
            Self::Album(row) => &row.artwork_binding,
            Self::Artist(row) => &row.artwork_binding,
        };
        bytes
            .as_deref()
            .map(ArtworkBinding::opaque)
            .unwrap_or_default()
    }
    fn field(&self, field: LibraryField) -> String {
        match self {
            Self::Track(row, _) => track_row_field(row, field),
            Self::Album(row) => album_field(row, field),
            Self::Artist(row) => artist_field(row, field),
        }
    }
    fn field_links(&self, field: LibraryField) -> DetailLinks {
        let text = self.field(field);
        match self {
            Self::Track(row, _) => TrackPresentation::links(row, field),
            Self::Album(row) => match field {
                LibraryField::Artist | LibraryField::AlbumArtist => album_row_artist_links(row),
                LibraryField::Title => {
                    DetailLinks::route(&text, Some(Route::AlbumDetail(row.media_uri.clone())))
                }
                _ => DetailLinks::text(&text),
            },
            Self::Artist(row) if field == LibraryField::Title => {
                DetailLinks::route(&text, Some(Route::ArtistDetail(row.media_uri.clone())))
            }
            _ => DetailLinks::text(&text),
        }
    }
    fn subtitle_links(&self) -> DetailLinks {
        match self {
            Self::Track(row, _) => TrackPresentation::links(row, LibraryField::Artist),
            Self::Album(row) => album_row_artist_links(row),
            _ => DetailLinks::text(self.subtitle()),
        }
    }
    fn subtitle(&self) -> &str {
        match self {
            Self::Track(row, _) => &row.artist,
            Self::Album(row) => &row.artist,
            Self::Artist(_) => "",
        }
    }
    fn has_video(&self) -> bool {
        matches!(self, Self::Track(row, _) if row.has_video)
    }
    fn is_downloaded(&self) -> bool {
        matches!(self, Self::Track(row, _) if crate::widgets::library_fields::TrackPresentation::download_badge(row))
    }
    /// The state its cover shows, its media URI and its source.
    fn marks(&self) -> (&library::TrackState, &str, Option<&str>) {
        match self {
            Self::Track(row, _) => (&row.state, &row.media_uri, row.source_id.as_deref()),
            Self::Album(row) => (&row.state, &row.media_uri, None),
            Self::Artist(row) => (&row.state, &row.media_uri, None),
        }
    }

    fn favorite(&self) -> (library::FavoriteTarget, bool) {
        match self {
            Self::Track(row, _) => (
                library::FavoriteTarget::Track(row.media_uri.clone()),
                row.state.favorite,
            ),
            Self::Album(row) => (
                library::FavoriteTarget::Album(row.media_uri.clone()),
                row.state.favorite,
            ),
            Self::Artist(row) => (
                library::FavoriteTarget::Artist(row.media_uri.clone()),
                row.state.favorite,
            ),
        }
    }
    fn play(&self, shell: &Rc<CatalogUi>, placement: QueuePlacement) {
        shell
            .settings
            .update_app_settings("recent search", |settings| {
                settings.remember_search_result(self.recent_result())
            });
        shell.search_session.play_row(self.row(), placement, shell);
    }
    /// A track plays as a double-click does, any item plays on a middle-click, and an album or
    /// artist opens otherwise, an album artist as one.
    fn activate(&self, shell: &Rc<CatalogUi>) {
        use crate::shell::shell::shortcuts::{middle_clicking, track_placement};
        let route = match self {
            Self::Album(row) => Some(Route::of_album(row)),
            Self::Artist(row) => Some(Route::of_artist(row)),
            Self::Track(..) => None,
        };
        match route.filter(|_| !middle_clicking()) {
            Some(route) => {
                shell
                    .settings
                    .update_app_settings("recent search", |settings| {
                        settings.remember_search_result(self.recent_result())
                    });
                shell.open_route(route);
            }
            None => {
                if let Some(placement) = track_placement(shell) {
                    self.play(shell, placement);
                }
            }
        }
    }
    fn present_context(
        &self,
        target: &gtk::Widget,
        shell: &Rc<CatalogUi>,
        position: Option<(f64, f64)>,
    ) {
        if present_collection_selection_menu(target, shell.shell(), self.play_target(), position) {
            return;
        }
        match self {
            Self::Track(row, _) => {
                present_track_context_menu(target, shell, row.clone(), None, position);
            }
            _ => present_row_menu(target, shell.shell(), self.row(), None, position),
        }
    }
}

struct SearchGridCell {
    snippet: LyricsSnippetView,
    body: CollectionGridCardCell,
    shell: Rc<CatalogUi>,
    cover: ArtworkTile,
    current: Rc<RefCell<Option<SearchItem>>>,
    marks: cards::CollectionGridCoverView,
}

impl SearchGridCell {
    fn new(shell: Rc<CatalogUi>, fields: &[LibraryField]) -> Self {
        let current = Rc::new(RefCell::new(None::<SearchItem>));
        let controls = cards::CollectionGridCoverView::new(msgid("Play"));
        let cover = ArtworkTile::new_elastic_square();
        controls.set_cover(&cover.slot());
        cards::install_cover_marks(
            &shell,
            &current,
            controls.controls(),
            |item: &SearchItem| item.favorite().0,
        );
        let menu = controls.menu();
        let overlay = controls.imp().overlay.get();
        let body = CollectionGridCardCell::new(&shell, fields, &controls);
        install_grid_play(
            &shell,
            &current,
            &body.card,
            [
                controls.controls().play.clone(),
                controls.controls().play_next.clone(),
                controls.controls().play_last.clone(),
            ],
            |shell, item, placement| item.play(shell, placement),
        );
        let open_shell = Rc::downgrade(&shell);
        let open_current = Rc::clone(&current);
        controls.connect_open(move || {
            let Some(shell) = open_shell.upgrade() else {
                return;
            };
            let item = open_current.borrow().clone();
            match item {
                Some(SearchItem::Track(track, _)) => {
                    if let Some(album) = track.links.album_media_uri {
                        shell.open_route(rufin_core::route::Route::AlbumDetail(album));
                    }
                }
                Some(item) => item.activate(&shell),
                None => {}
            }
        });
        let snippet = LyricsSnippetView::new();
        body.card.append(&snippet);
        let drag_current = Rc::clone(&current);
        let drag_shell = Rc::downgrade(&shell);
        let drag_artwork = cover.drag_paintable_source();
        install_compact_media_drag_source(&body.card, &drag_artwork, move || {
            let shell = drag_shell.upgrade()?;
            let item = drag_current.borrow();
            let item = item.as_ref()?;
            Some((item.drag_source(&shell)?, item.title().to_string()))
        });
        install_grid_context(
            &shell,
            &current,
            &menu,
            &overlay,
            &body.card,
            |target, shell, item, point| item.present_context(target, shell, point),
        );
        Self {
            snippet,
            body,
            shell,
            cover,
            current,
            marks: controls,
        }
    }

    fn bind_current_artwork(&self) {
        let Some(item) = self.current.borrow().as_ref().cloned() else {
            return;
        };
        self.cover
            .widget()
            .remove_css_class("collection-grid-cover-skeleton");
        self.shell.artwork.bind_artwork_tile(
            &self.cover,
            item.artwork(),
            COLLECTION_GRID_MAX_CARD_WIDTH,
        );
    }

    fn release_artwork(&self) {
        self.shell.artwork.clear_artwork_tile(&self.cover);
        self.cover
            .widget()
            .add_css_class("collection-grid-cover-skeleton");
        self.cover.widget().set_opacity(1.0);
    }
}

impl ReusableCollectionGridCell<SearchItem> for SearchGridCell {
    fn widget(&self) -> gtk::Widget {
        self.body.widget()
    }

    fn bind(&self, _: u32, item: SearchItem) {
        self.snippet.bind(item.lyrics());
        self.body
            .bind_playing_target(&self.shell, Some(item.play_target()));
        self.body
            .bind(item.title(), |field| item.field_links(field));
        let (state, media_uri, source_id) = item.marks();
        cards::bind_cover_marks(
            &self.shell,
            self.marks.controls(),
            Some(state.favorite),
            Some(state.rating),
            media_uri,
            source_id,
        );
        *self.current.borrow_mut() = Some(item);
        self.bind_current_artwork();
    }

    fn clear(&self) {
        self.release_artwork();
        self.snippet.bind(None);
        self.body.clear();
        cards::clear_cover_marks(self.marks.controls());
        self.current.take();
    }

    fn set_ready(&self, ready: bool) {
        self.body.set_ready(ready);
    }

    fn apply_fields(&self, fields: &[LibraryField]) {
        self.body.card.remove(&self.snippet);
        self.body.replace_fields(&self.shell, fields);
        self.body.card.append(&self.snippet);
        if let Some(item) = self.current.borrow().as_ref() {
            self.body
                .bind(item.title(), |field| item.field_links(field));
        }
    }
}

struct SearchRouteProjection {
    root: gtk::Widget,
    shell: Weak<CatalogUi>,
    search: gtk::SearchEntry,
    session: Rc<session::SearchSession>,
    observer: RefCell<Option<Rc<dyn Fn()>>>,
    revision: Cell<Option<u64>>,
    status: gtk::Stack,
    /// The tabs of the sections the results are of.
    results: adw::ViewStack,
    /// The sections the tabs are of, in their order.
    tabs: RefCell<Vec<SearchSection>>,
    /// Set while the tabs are made again, which chooses no section.
    making_tabs: Cell<bool>,
    result_page: gtk::Stack,
    toolbar_host: gtk::Box,
    category_host: gtk::Box,
    search_modes: gtk::Box,
    modes: [gtk::ToggleButton; 2],
    playing: crate::widgets::recycled_cells::TrackRowPlayingIndicator,
    active: RefCell<Option<SearchPresentation>>,
}

/// The shown section's results: as a list or grid with its list's toolbar, the Radio page's
/// station cards, or the rows of what plugins found.
struct SearchPresentation {
    section: SearchSection,
    content: gtk::Widget,
    shown: SectionPresentation,
}

enum SectionPresentation {
    Collection {
        collection: LibraryCollectionProjection,
        toolbar: LibraryToolbarProjection,
        navigation: MountedRouteItemNavigation,
    },
    Stations(StationGrid),
    /// What plugins found, with what takes the keyboard into its rows.
    Plugins(MountedRouteItemNavigation),
}

/// The station cards of Search's Stations section, as the Radio page lays them out.
struct StationGrid {
    grid: gtk::FlowBox,
    cards: Rc<RefCell<Vec<super::radio::StationCard>>>,
    /// The revision of the results the cards show.
    revision: Cell<Option<u64>>,
}

impl StationGrid {
    fn new(shell: &Rc<CatalogUi>) -> (Self, gtk::Widget) {
        let grid = gtk::FlowBox::builder()
            .homogeneous(false)
            .selection_mode(gtk::SelectionMode::None)
            .activate_on_single_click(true)
            .column_spacing(10)
            .row_spacing(10)
            .valign(gtk::Align::Start)
            .build();
        grid.add_css_class("station-grid");
        let cards = Rc::new(RefCell::new(Vec::<super::radio::StationCard>::new()));
        let (activated, weak) = (Rc::downgrade(&cards), Rc::downgrade(shell));
        grid.connect_child_activated(move |_, child| {
            let (Some(cards), Some(shell)) = (activated.upgrade(), weak.upgrade()) else {
                return;
            };
            let station = (cards.borrow().iter())
                .find(|card| card.child == *child)
                .map(|card| card.station.borrow().clone());
            if let Some(station) = station {
                super::radio::play_card(shell.shell(), &station, None);
            }
        });
        let columns = Rc::new(Cell::new(0));
        let laid = grid.downgrade();
        let inset = super::collections::library_route_inset(grid.clone().upcast());
        let owner = crate::widgets::layout::width_allocation_owner(&inset, move |width| {
            if let Some(grid) = laid.upgrade() {
                let width = width - super::route_layout::PRIMARY_ROUTE_HORIZONTAL_INSET;
                super::radio::lay_out_station_grid(&grid, width, columns.get());
                columns.set(super::radio::station_columns(width));
            }
        });
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&owner)
            .build();
        (
            Self {
                grid,
                cards,
                revision: Cell::new(None),
            },
            scroller.upcast(),
        )
    }

    /// Shows the stations `rows` hold, once for each revision of the results.
    fn show(&self, shell: &Rc<CatalogUi>, rows: &session::SectionRows, revision: u64) {
        if self.revision.replace(Some(revision)) == Some(revision) {
            return;
        }
        let compact = shell
            .settings
            .current
            .borrow()
            .application
            .radio
            .compact_cards;
        self.grid.remove_all();
        let cards = (0..rows.len())
            .filter_map(|index| match rows {
                session::SectionRows::Stations(stations) => stations.ready(index),
                _ => None,
            })
            .map(|station| {
                let card = super::radio::station_card(shell.shell(), &station, None, compact);
                self.grid.append(&card.child);
                card
            })
            .collect();
        self.cards.replace(cards);
    }
}

crate::composite_box!(
    pub SearchFoundRow,
    search_found_row_imp,
    "RufinSearchFoundRow",
    "/app/rufin/rufin/ui/routes/search_found_row.ui",
    {
        cover: crate::widgets::recycled_cells::RecycledArtworkCell,
        title: gtk::Label,
        subtitle: gtk::Label,
        duration: gtk::Label,
    }
);

/// The side of a found row's picture.
const FOUND_COVER_SIZE: i32 = 48;

/// What plugins found, as Search's Plugins section lists it: a row each, in the order core
/// gives them. A click or Enter on a row runs its first action, and its menu lists them all.
fn found_list(
    shell: &Rc<CatalogUi>,
    found: &Rows<PluginFound>,
) -> (MountedRouteItemNavigation, gtk::Widget) {
    crate::widgets::recycled_cells::RecycledArtworkCell::ensure_type();
    let model = found.list_model();
    let factory = gtk::SignalListItemFactory::new();
    let setup_shell = Rc::downgrade(shell);
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = SearchFoundRow::new();
        // One without a picture shows the plugin icon on the fallback tile.
        row.imp().cover.artwork().area.add_css_class("plugin-cover");
        let (context_shell, context_item) = (setup_shell.clone(), item.downgrade());
        install_context_menu_openers(
            &row,
            Rc::new(move |target, position| {
                if let (Some(shell), Some(item)) = (context_shell.upgrade(), context_item.upgrade())
                    && let Some(found) = item_at_from_item::<PluginFound>(&item)
                {
                    crate::menus::media_menus::present_found_menu(
                        target,
                        shell.shell(),
                        &found,
                        position,
                    );
                }
            }),
        );
        item.set_selectable(false);
        item.set_child(Some(&row));
    });
    let bind_shell = Rc::downgrade(shell);
    connect_row_bind(&factory, move |item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let (Some(shell), Some(row)) = (bind_shell.upgrade(), list_cell::<SearchFoundRow>(item))
        else {
            return;
        };
        let found = item_at_from_item::<PluginFound>(item);
        let cover = row.imp().cover.artwork();
        match &found {
            Some(found) => shell.artwork.bind_artwork_tile(
                &cover,
                opaque_artwork(found.artwork_binding.as_deref()),
                FOUND_COVER_SIZE,
            ),
            None => shell.artwork.clear_artwork_tile(&cover),
        }
        let title = found.as_ref().map_or("", |found| found.title.as_str());
        let subtitle = (found.as_ref())
            .map(session::found_subtitle)
            .unwrap_or_default();
        let duration = (found.as_ref())
            .map(session::found_duration)
            .unwrap_or_default();
        row.imp().title.set_text(title);
        row.imp().subtitle.set_text(&subtitle);
        row.imp().duration.set_text(&duration);
        row.imp().duration.set_visible(!duration.is_empty());
        item.set_activatable((found.as_ref()).is_some_and(|found| !found.actions.is_empty()));
        item.set_accessible_label(title);
        item.set_accessible_description(&subtitle);
    });
    let clear_shell = Rc::downgrade(shell);
    factory.connect_unbind(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>()
            && let (Some(shell), Some(row)) =
                (clear_shell.upgrade(), list_cell::<SearchFoundRow>(item))
        {
            shell.artwork.clear_artwork_tile(&row.imp().cover.artwork());
        }
    });
    let list = gtk::ListView::new(
        Some(gtk::NoSelection::new(Some(model.clone()))),
        Some(factory),
    );
    list.add_css_class("track-table");
    list.add_css_class("search-found-list");
    list.set_single_click_activate(true);
    crate::widgets::localization::bind_widget_accessible_label(
        &list,
        search_section_title(SearchSection::Plugins),
    );
    let activate_shell = Rc::downgrade(shell);
    list.connect_activate(move |list, position| {
        if let (Some(shell), Some(model)) = (activate_shell.upgrade(), list.model())
            && let Some(found) =
                crate::widgets::view_model::item_at::<PluginFound>(&model, position)
        {
            session::run_first(shell.shell(), &found);
        }
    });
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    let navigation = Rc::new(move |direction| {
        if !matches!(direction, gtk::DirectionType::Up | gtk::DirectionType::Down) {
            return glib::Propagation::Stop;
        }
        if list.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN) {
            return glib::Propagation::Proceed;
        }
        if let Some(position) = crate::widgets::mounted_route::item_navigation_entry_position(
            gtk::INVALID_LIST_POSITION,
            model.n_items(),
            direction,
        ) {
            list.scroll_to(position, gtk::ListScrollFlags::FOCUS, None);
            list.grab_focus();
        }
        glib::Propagation::Stop
    }) as MountedRouteItemNavigation;
    (navigation, scroller.upcast())
}

crate::composite_box!(
    pub SearchRouteView,
    search_route_view_imp,
    "RufinSearchRouteView",
    "/app/rufin/rufin/ui/routes/search.ui",
    {
        toolbar_host: gtk::Box,
        category_host: gtk::Box,
        search_modes: gtk::Box,
        by_title: gtk::ToggleButton,
        by_lyrics: gtk::ToggleButton,
        status: gtk::Stack,
        result_page: gtk::Stack,
    }
);

/// The name of a section's tab.
fn section_name(section: SearchSection) -> String {
    format!("{section:?}")
}

impl SearchRouteProjection {
    fn new(shell: &Rc<CatalogUi>) -> Rc<Self> {
        let wrapper = SearchRouteView::new();
        let search = shell.chrome.topbar.search.clone();
        let results = adw::ViewStack::builder()
            .hexpand(true)
            .vexpand(true)
            .build();
        let switcher = adw::ViewSwitcher::builder()
            .policy(adw::ViewSwitcherPolicy::Wide)
            .stack(&results)
            .build();
        switcher.set_halign(gtk::Align::Start);
        wrapper.imp().category_host.append(&switcher);
        let toolbar_host = wrapper.imp().toolbar_host.get();
        let status = wrapper.imp().status.get();
        let result_page = wrapper.imp().result_page.get();
        let category_host = wrapper.imp().category_host.get();
        let search_modes = wrapper.imp().search_modes.get();
        let modes = [wrapper.imp().by_title.get(), wrapper.imp().by_lyrics.get()];

        let projection = Rc::new(Self {
            root: wrapper.upcast(),
            shell: Rc::downgrade(shell),
            search,
            session: Rc::clone(&shell.search_session),
            observer: RefCell::new(None),
            revision: Cell::new(None),
            status,
            results,
            tabs: RefCell::new(Vec::new()),
            making_tabs: Cell::new(false),
            result_page,
            toolbar_host,
            category_host,
            search_modes,
            modes,
            playing: crate::widgets::recycled_cells::TrackRowPlayingIndicator::new(),
            active: RefCell::new(None),
        });
        projection.connect();
        projection.show_tabs();
        projection.mount_section(projection.session.section.get());
        projection.register_now_playing(shell);
        projection.sync();
        projection
    }

    /// The tabs of the sections the results are of, or of the ones Search shows while there
    /// are none.
    fn show_tabs(&self) {
        let mut sections = self.session.sections();
        if sections.is_empty() {
            sections = match self.shell.upgrade() {
                Some(shell) => shell
                    .settings
                    .current
                    .borrow()
                    .application
                    .search_sections
                    .clone(),
                None => return,
            };
        }
        if *self.tabs.borrow() == sections {
            return;
        }
        self.tabs.replace(sections.clone());
        self.making_tabs.set(true);
        while let Some(page) = self.results.first_child() {
            self.results.remove(&page);
        }
        for section in &sections {
            let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
            self.results.add_titled_with_icon(
                &page,
                Some(&section_name(*section)),
                &tr(search_section_title(*section)),
                search_section_icon(*section),
            );
        }
        let section = self.session.section.get();
        let shown = if sections.contains(&section) {
            section
        } else {
            sections[0]
        };
        self.results.set_visible_child_name(&section_name(shown));
        self.making_tabs.set(false);
        self.session.section.set(shown);
        self.mount_section(shown);
    }

    fn connect(self: &Rc<Self>) {
        for (button, mode) in self
            .modes
            .iter()
            .zip([library::SearchMode::Title, library::SearchMode::Lyrics])
        {
            let session = Rc::downgrade(&self.session);
            button.connect_toggled(move |button| {
                if button.is_active()
                    && let Some(session) = session.upgrade()
                {
                    session.set_mode(mode);
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.observer.replace(Some(self.session.observe(move || {
            if let Some(projection) = weak.upgrade() {
                projection.sync();
            }
        })));
        let weak = Rc::downgrade(self);
        self.results.connect_visible_child_notify(move |results| {
            let Some(projection) = weak
                .upgrade()
                .filter(|projection| !projection.making_tabs.get())
            else {
                return;
            };
            let Some(section) = results.visible_child_name().and_then(|name| {
                (projection.tabs.borrow().iter())
                    .find(|section| section_name(**section) == name.as_str())
                    .copied()
            }) else {
                return;
            };
            projection.mount_section(section);
            projection.session.section.set(section);
        });
    }

    fn mount_section(&self, section: SearchSection) {
        if self.active.borrow().as_ref().map(|active| active.section) == Some(section) {
            return;
        }
        if let Some(previous) = self.active.borrow_mut().take() {
            if let SectionPresentation::Collection { toolbar, .. } = &previous.shown {
                self.toolbar_host.remove(&toolbar.widget());
            }
            self.result_page.remove(&previous.content);
        }
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let rows = self.session.rows[section.index()].clone();
        let presentation = match (&rows, search_list_key(section)) {
            (session::SectionRows::Plugins(found), _) => {
                let (navigation, content) = found_list(&shell, found);
                SearchPresentation {
                    section,
                    content,
                    shown: SectionPresentation::Plugins(navigation),
                }
            }
            (session::SectionRows::Stations(_), _) | (_, None) => {
                let (grid, content) = StationGrid::new(&shell);
                grid.show(&shell, &rows, self.session.revision.get());
                SearchPresentation {
                    section,
                    content,
                    shown: SectionPresentation::Stations(grid),
                }
            }
            (session::SectionRows::Items(items), Some(key)) => {
                let collection = search_collection(
                    &shell,
                    items.list_model(),
                    section,
                    key,
                    (section == SearchSection::Tracks).then(|| self.playing.clone()),
                );
                self.collection_presentation(&shell, section, key, collection)
            }
            (session::SectionRows::Rows(rows), Some(key)) => {
                let collection = match section {
                    SearchSection::Genres | SearchSection::Moods => {
                        <library::TagRow as super::named_collections::CollectionRow>::projection(
                            &shell,
                            rows.clone(),
                            key,
                        )
                    }
                    _ => <library::PlaylistListRow as super::named_collections::CollectionRow>::projection(
                        &shell,
                        rows.clone(),
                        key,
                    ),
                };
                self.collection_presentation(&shell, section, key, collection)
            }
        };
        if let SectionPresentation::Collection { toolbar, .. } = &presentation.shown {
            self.toolbar_host.append(&toolbar.widget());
        }
        self.result_page
            .add_named(&presentation.content, Some("results"));
        self.active.replace(Some(presentation));
        self.show_results(!rows.is_empty());
    }

    fn collection_presentation(
        &self,
        shell: &Rc<CatalogUi>,
        section: SearchSection,
        key: crate::library::LibraryListKey,
        collection: LibraryCollectionProjection,
    ) -> SearchPresentation {
        // Results list best first: the page has no sort of its own.
        let toolbar = shell.library_toolbar_projection_without_detail(key, None, &[]);
        SearchPresentation {
            section,
            content: collection.scrolling_widget(),
            shown: SectionPresentation::Collection {
                navigation: collection.item_navigation(),
                collection,
                toolbar,
            },
        }
    }

    fn register_now_playing(&self, shell: &Rc<CatalogUi>) {
        let session::SectionRows::Items(rows) =
            self.session.rows[SearchSection::Tracks.index()].clone()
        else {
            return;
        };
        let indicator = self.playing.clone();
        shell.register_current_route_track_selection(Rc::new(move |current| {
            // Among the rows read; a row read later shows it as it binds.
            let position = current
                .and_then(|current| {
                    rows.ready_position(|item| item.media_uri() == Some(&current.media_uri))
                })
                .unwrap_or(gtk::INVALID_LIST_POSITION);
            indicator.set_current(current.map(|current| current.media_uri.as_str()), position);
            indicator.set_paused(current.is_some_and(|current| current.paused));
            true
        }));
    }

    fn show_results(&self, has_results: bool) {
        self.result_page
            .set_visible_child_name(if has_results { "results" } else { "empty" });
    }

    fn sync(&self) {
        let lyrics = self.session.mode() == library::SearchMode::Lyrics;
        self.modes[usize::from(lyrics)].set_active(true);
        self.search_modes
            .set_visible(!self.session.query().is_empty());
        self.category_host.set_visible(!lyrics);
        self.show_tabs();
        self.results
            .set_visible_child_name(&section_name(self.session.section.get()));
        if self.revision.replace(Some(self.session.revision.get()))
            == Some(self.session.revision.get())
        {
            return;
        }
        if let (Some(active), Some(shell)) = (self.active.borrow().as_ref(), self.shell.upgrade()) {
            let rows = &self.session.rows[active.section.index()];
            if let SectionPresentation::Stations(grid) = &active.shown {
                grid.show(&shell, rows, self.session.revision.get());
            }
            self.show_results(!rows.is_empty());
        }
        self.status.set_visible_child_name(self.session.status());
    }

    fn resume(&self) {
        self.sync();
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        if let Some(active) = self.active.borrow().as_ref()
            && let SectionPresentation::Collection {
                collection,
                toolbar,
                ..
            } = &active.shown
            && let Some(key) = search_list_key(active.section)
        {
            let settings = shell.settings.current.borrow().library_list(key);
            collection.apply_settings(&settings);
            toolbar.apply(key, &settings);
        }
    }

    /// Shows the next section's tab.
    fn cycle_category(&self) {
        if self.session.mode() == library::SearchMode::Lyrics {
            return;
        }
        let tabs = self.tabs.borrow().clone();
        let Some(current) = self.active.borrow().as_ref().map(|active| active.section) else {
            return;
        };
        let at = tabs.iter().position(|section| *section == current);
        if let Some(next) = at.map(|at| tabs[(at + 1) % tabs.len()]) {
            self.results.set_visible_child_name(&section_name(next));
        }
    }

    fn cycle_layout(&self) {
        if let Some(active) = self.active.borrow().as_ref()
            && let SectionPresentation::Collection { toolbar, .. } = &active.shown
        {
            toolbar.cycle_layout();
        }
    }
}

fn collection_category_tabs(
    pages: [gtk::Widget; 3],
    active: CollectionCategory,
) -> (adw::ViewStack, adw::ViewSwitcher) {
    let stack = adw::ViewStack::builder()
        .hexpand(true)
        .vexpand(true)
        .build();
    for (category, page) in CollectionCategory::ALL.into_iter().zip(pages) {
        stack.add_titled_with_icon(
            &page,
            Some(category.name()),
            &tr(category.title()),
            category.icon_name(),
        );
    }
    stack.set_visible_child_name(active.name());
    let switcher = adw::ViewSwitcher::builder()
        .policy(adw::ViewSwitcherPolicy::Wide)
        .stack(&stack)
        .build();
    switcher.set_halign(gtk::Align::Start);
    (stack, switcher)
}

impl CatalogUi {
    pub fn install_favorite_category_tabs(
        self: &Rc<Self>,
        active: CollectionCategory,
        page: &mut LibraryPageShell,
    ) {
        let category_pages =
            CollectionCategory::ALL.map(|_| gtk::Box::new(gtk::Orientation::Vertical, 0).upcast());
        let (pages, switcher) = collection_category_tabs(category_pages, active);
        page.set_category_switcher(&switcher);

        let shell = Rc::downgrade(self);
        pages.connect_visible_child_notify(move |pages| {
            let Some(category) = pages
                .visible_child_name()
                .as_deref()
                .map(CollectionCategory::from_name)
            else {
                return;
            };
            if category != active
                && let Some(shell) = shell.upgrade()
            {
                shell.set_favorite_category(category);
            }
        });
        let shell = Rc::downgrade(self);
        page.set_tab_cycle(Rc::new(move || {
            if let Some(shell) = shell.upgrade() {
                shell.cycle_favorite_category();
            }
        }));
    }

    pub fn search_route(self: &Rc<Self>) -> MountedRoute {
        let projection = SearchRouteProjection::new(self);
        let layout_projection = Rc::downgrade(&projection);
        let layout_cycle = Rc::new(move || {
            if let Some(projection) = layout_projection.upgrade() {
                projection.cycle_layout();
            }
        });
        let tab_projection = Rc::downgrade(&projection);
        let tab_cycle = Rc::new(move || {
            if let Some(projection) = tab_projection.upgrade() {
                projection.cycle_category();
            }
        });
        let resume_projection = Rc::clone(&projection);
        let navigation_projection = Rc::downgrade(&projection);
        let navigation = Rc::new(move |direction| {
            navigation_projection
                .upgrade()
                .and_then(|projection| {
                    projection
                        .active
                        .borrow()
                        .as_ref()
                        .and_then(|active| match &active.shown {
                            SectionPresentation::Collection { navigation, .. }
                            | SectionPresentation::Plugins(navigation) => {
                                Some(navigation(direction))
                            }
                            SectionPresentation::Stations(_) => None,
                        })
                })
                .unwrap_or(glib::Propagation::Stop)
        });

        MountedRoute::new(
            projection.root.clone(),
            Rc::new(move || resume_projection.resume()),
        )
        .with_search_provider({
            let search = projection.search.clone();
            let shell = Rc::downgrade(&self.shell());
            // Typing on the page goes to the command center's entry, which opens at the field.
            let open: crate::widgets::mounted_route::MountedRouteCommand = Rc::new(move || {
                if let Some(shell) = shell.upgrade() {
                    shell.chrome.topbar.open_command_center(true);
                }
            });
            Rc::new(move || {
                Some(crate::widgets::mounted_route::MountedRouteSearchTarget {
                    search: search.clone(),
                    focus: Some(Rc::clone(&open)),
                })
            })
        })
        .with_layout_cycle(layout_cycle)
        .with_tab_cycle(tab_cycle)
        .with_item_navigation(navigation)
    }
}

fn search_collection(
    shell: &Rc<CatalogUi>,
    model: RowList,
    section: SearchSection,
    key: crate::library::LibraryListKey,
    playing: Option<crate::widgets::recycled_cells::TrackRowPlayingIndicator>,
) -> LibraryCollectionProjection {
    let settings = shell.settings.current.borrow().library_list(key);
    let selection = crate::widgets::selection::PositionSelectionModel::new(model.clone());
    let selected_model = model.downgrade();
    selection.set_collection_selection(Box::new(move |clicked, positions| {
        let model = selected_model.upgrade()?;
        let (iter, first) = gtk::BitsetIter::init_first(positions)?;
        let targets = std::iter::once(first)
            .chain(iter)
            .filter_map(|position| {
                crate::widgets::view_model::item_at::<SearchItem>(&model, position)
            })
            .map(|item| item.play_target())
            .collect::<Vec<_>>();
        targets.iter().any(|target| target == clicked).then_some(
            crate::widgets::media_drag::CollectionTargets::Ready(targets),
        )
    }));
    let shell = Rc::clone(shell);
    LibraryCollectionProjection::new(
        settings,
        Rc::new(move |layout| match layout {
            LibraryLayout::Grid => {
                let fields = shell
                    .settings
                    .current
                    .borrow()
                    .library_list(key)
                    .grid_fields;
                let cell_shell = Rc::clone(&shell);
                let activate_shell = Rc::clone(&shell);
                let grid = collection_grid(
                    model.clone(),
                    Some(selection.clone().upcast()),
                    &fields,
                    move |fields| SearchGridCell::new(Rc::clone(&cell_shell), fields),
                    move |_, item: SearchItem| item.activate(&activate_shell),
                );
                LibraryPresentationProjection::Grid(grid)
            }
            LibraryLayout::Row | LibraryLayout::Detail => {
                let fields = shell.settings.current.borrow().library_list(key).row_fields;
                let activate_shell = Rc::clone(&shell);
                let table = dynamic_collection_table(
                    &shell,
                    key,
                    model.clone(),
                    &fields,
                    Vec::new(),
                    {
                        let column_shell = Rc::clone(&shell);
                        let playing = playing.clone();
                        move |field| {
                            search_column(&column_shell, section, key, field, playing.as_ref())
                        }
                    },
                    move |field| {
                        if section == SearchSection::Tracks {
                            super::columns::track_column_fit_width(key, field)
                        } else {
                            column_fit_width(field, column_width(field))
                        }
                    },
                    Some(Box::new(move |_, item: SearchItem| {
                        item.activate(&activate_shell)
                    })),
                    Some(selection.clone().upcast()),
                    shell.table_initial_width(0),
                )
                // Search results keep their ranking.
                .without_header_sort();
                LibraryPresentationProjection::Row(table)
            }
        }),
    )
}

fn search_column(
    shell: &Rc<CatalogUi>,
    section: SearchSection,
    key: crate::library::LibraryListKey,
    field: LibraryField,
    playing: Option<&crate::widgets::recycled_cells::TrackRowPlayingIndicator>,
) -> gtk::ColumnViewColumn {
    if field == LibraryField::RowIndex {
        if section == SearchSection::Tracks
            && let Some(playing) = playing
        {
            return super::columns::mapped_track_row_index_column_with_width::<SearchItem, _>(
                super::columns::track_column_width(key, field),
                playing.clone(),
                SearchItem::media_uri,
                |position, item| {
                    matches!(item, SearchItem::Track(..)).then(|| (position + 1).to_string())
                },
            );
        }
        return super::columns::row_index_column_with_width(column_width(field));
    }
    if field == LibraryField::Image {
        return super::columns::artwork_column::<SearchItem, _>(
            shell,
            rufin_core::settings::presentation::library_field_title(field),
            column_width(field),
            SearchItem::artwork,
            None,
        );
    }
    if field == LibraryField::TitleMerged {
        let width = if section == SearchSection::Tracks {
            super::columns::track_column_fit_width(key, field)
        } else {
            column_width(field)
        };
        return search_merged_column(shell, section, width, playing.cloned());
    }
    if matches!(field, LibraryField::Favorite | LibraryField::Tools) {
        return search_actions_column(shell, field);
    }
    let playing = (field == LibraryField::Title)
        .then(|| playing.cloned())
        .flatten();
    let factory = gtk::SignalListItemFactory::new();
    let setup_shell = Rc::clone(shell);
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let cell = RecycledTextCell::new();
        let label = cell.label();
        if field == LibraryField::Title {
            cell.lyrics();
        }
        if field == LibraryField::Title && section == SearchSection::Tracks {
            cell.set_spacing(5);
        }
        label.set_halign(gtk::Align::Fill);
        label.set_hexpand(true);
        add_field_skeleton_class(&label, field);
        cell.enable_links(setup_shell.route_navigation());
        let context_shell = Rc::downgrade(&setup_shell);
        let context_item = item.downgrade();
        install_context_menu_openers(
            &cell,
            Rc::new(move |target, position| {
                if let (Some(shell), Some(item)) = (context_shell.upgrade(), context_item.upgrade())
                    && let Some(value) = item_at_from_item::<SearchItem>(&item)
                {
                    value.present_context(target, &shell, position);
                }
            }),
        );
        let drag_item = item.downgrade();
        let drag_shell = Rc::downgrade(&setup_shell);
        install_media_drag_source(&cell, move || {
            let shell = drag_shell.upgrade()?;
            let item = drag_item.upgrade()?;
            let row = item_at_from_item::<SearchItem>(&item)?;
            Some((row.drag_source(&shell)?, row.title().to_string()))
        });
        item.set_child(Some(&cell));
    });
    let bind_playing = playing.clone();
    connect_row_bind(&factory, move |item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(cell) = list_cell::<RecycledTextCell>(item) else {
            return;
        };
        if let Some(row) = item_at_from_item::<SearchItem>(item) {
            cell.bind_links(row.field_links(field));
            if field == LibraryField::Title {
                cell.lyrics().bind(row.lyrics());
            }
            if let Some(playing) = bind_playing.as_ref() {
                if let Some(uri) = row.media_uri() {
                    playing.bind(cell.label().upcast_ref(), item.position(), &uri);
                }
            }
        } else {
            if let Some(playing) = bind_playing.as_ref() {
                playing.unbind(cell.label().upcast_ref());
            }
            cell.clear();
        }
    });
    factory.connect_unbind(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>()
            && let Some(cell) = list_cell::<RecycledTextCell>(item)
        {
            if let Some(playing) = playing.as_ref() {
                playing.unbind(cell.label().upcast_ref());
            }
            cell.clear();
        }
    });
    gtk::ColumnViewColumn::new(
        Some(rufin_core::settings::presentation::library_field_title(
            field,
        )),
        Some(factory),
    )
}

fn search_merged_column(
    shell: &Rc<CatalogUi>,
    section: SearchSection,
    width: i32,
    playing: Option<crate::widgets::recycled_cells::TrackRowPlayingIndicator>,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    let setup_shell = Rc::clone(shell);
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let cell = RecycledMergedCell::new(
            setup_shell.route_navigation(),
            &setup_shell.downloads,
            48,
            section == SearchSection::Tracks,
        );
        cell.lyrics();
        let title = cell.title();
        if section == SearchSection::Tracks {
            title.add_css_class("track-list-title");
        }
        let subtitle = cell.subtitle();
        if section == SearchSection::Tracks {
            subtitle.add_css_class("artist-label");
            subtitle.add_css_class("table-link-label");
        } else {
            subtitle.add_css_class("muted");
        }
        let context_shell = Rc::downgrade(&setup_shell);
        let context_item = item.downgrade();
        install_context_menu_openers(
            &cell,
            Rc::new(move |target, position| {
                if let (Some(shell), Some(item)) = (context_shell.upgrade(), context_item.upgrade())
                    && let Some(value) = item_at_from_item::<SearchItem>(&item)
                {
                    value.present_context(target, &shell, position);
                }
            }),
        );
        let drag_item = item.downgrade();
        let drag_shell = Rc::downgrade(&setup_shell);
        install_media_drag_source(&cell, move || {
            let shell = drag_shell.upgrade()?;
            let item = drag_item.upgrade()?;
            let row = item_at_from_item::<SearchItem>(&item)?;
            Some((row.drag_source(&shell)?, row.title().to_string()))
        });
        item.set_child(Some(&cell));
    });
    let bind_shell = Rc::clone(shell);
    let bind_playing = playing.clone();
    connect_row_bind(&factory, move |item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(cell) = list_cell::<RecycledMergedCell>(item) else {
            return;
        };
        let cover = cell.cover();
        let title = cell.title();
        let Some(value) = item_at_from_item::<SearchItem>(item) else {
            bind_shell.artwork.clear_artwork_tile(&cover);
            title.set_text("");
            cell.clear_subtitle();
            cell.lyrics().bind(None);
            if let Some(downloaded) = cell.downloaded() {
                bind_shell.downloads.clear_download_badge(&downloaded);
            }
            if let Some(playing) = bind_playing.as_ref() {
                playing.unbind(title.upcast_ref());
            }
            return;
        };
        bind_shell
            .artwork
            .bind_artwork_tile(&cover, value.artwork(), 48);
        title.set_text(value.title());
        cell.lyrics().bind(value.lyrics());
        cell.bind_subtitle(value.subtitle_links());
        cell.subtitle().set_visible(!value.subtitle().is_empty());
        if let Some(downloaded) = cell.downloaded() {
            bind_shell
                .downloads
                .bind_download_badge(&downloaded, value.is_downloaded());
        }
        cell.set_video(value.has_video());
        if let Some(playing) = bind_playing.as_ref() {
            if let Some(uri) = value.media_uri() {
                playing.bind(title.upcast_ref(), item.position(), &uri);
            }
        }
    });
    let clear_shell = Rc::clone(shell);
    factory.connect_unbind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let Some(cell) = list_cell::<RecycledMergedCell>(item) {
            let title = cell.title();
            clear_shell.artwork.clear_artwork_tile(&cell.cover());
            title.set_text("");
            cell.clear_subtitle();
            cell.lyrics().bind(None);
            if let Some(downloaded) = cell.downloaded() {
                clear_shell.downloads.clear_download_badge(&downloaded);
            }
            if let Some(playing) = playing.as_ref() {
                playing.unbind(title.upcast_ref());
            }
        }
    });
    let column = gtk::ColumnViewColumn::new(Some(&tr("Title")), Some(factory));
    column.set_fixed_width(width);
    column
}

fn search_actions_column(shell: &Rc<CatalogUi>, field: LibraryField) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    let setup_shell = Rc::clone(shell);
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let actions = crate::widgets::recycled_cells::row_action_cell(field, "Favorite");
        let context_shell = Rc::downgrade(&setup_shell);
        let context_item = item.downgrade();
        install_context_menu_openers(
            &actions,
            Rc::new(move |target, position| {
                if let (Some(shell), Some(item)) = (context_shell.upgrade(), context_item.upgrade())
                    && let Some(value) = item_at_from_item::<SearchItem>(&item)
                {
                    value.present_context(target, &shell, position);
                }
            }),
        );
        item.set_child(Some(&actions));
        let Some(button) = crate::widgets::recycled_cells::row_favorite_button(item) else {
            return;
        };
        let click_shell = Rc::clone(&setup_shell);
        let click_item = item.downgrade();
        button.connect_clicked(move |button| {
            let Some((target, _)) = click_item
                .upgrade()
                .and_then(|item| item_at_from_item::<SearchItem>(&item))
                .as_ref()
                .map(SearchItem::favorite)
            else {
                return;
            };
            click_shell.set_favorite(target, !favorite_button_is_active(button));
        });
    });
    connect_row_bind(&factory, move |item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(value) = item_at_from_item::<SearchItem>(item) else {
            return;
        };
        let Some(button) = crate::widgets::recycled_cells::row_favorite_button(item) else {
            return;
        };
        set_favorite_button_active(&button, value.favorite().1);
    });
    factory.connect_unbind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let Some(button) = crate::widgets::recycled_cells::row_favorite_button(item) {
            set_favorite_button_active(&button, false);
            button.set_sensitive(false);
        }
    });
    crate::widgets::recycled_cells::row_action_column(field, &factory)
}

/// The rows of a Search page as the results the page and the header show.
fn search_items(rows: Vec<(library::Row, Option<library::LyricsSnippet>)>) -> Vec<SearchItem> {
    rows.into_iter()
        .filter_map(|(row, lyrics)| match row {
            library::Row::Track(row) => Some(SearchItem::Track(row, lyrics)),
            library::Row::Album(row) => Some(SearchItem::Album(row)),
            library::Row::Artist(row) => Some(SearchItem::Artist(row)),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collection_tabs_cycle_tracks_albums_and_artists() {
        assert_eq!(
            CollectionCategory::Tracks.next(),
            CollectionCategory::Albums
        );
        assert_eq!(
            CollectionCategory::Albums.next(),
            CollectionCategory::Artists
        );
        assert_eq!(
            CollectionCategory::Artists.next(),
            CollectionCategory::Tracks
        );
    }

    #[test]
    fn accepted_search_metadata_keeps_its_exact_route_link() {
        let artist_key = library::ArtistKey::from_raw(7);
        let item = SearchItem::Artist(library::ArtistRow {
            artist_key,
            source_key: library::SourceKey::from_raw(3),
            source_name: String::new(),
            object_id: "artist-object".to_string(),
            media_uri: library::source_entity_uri(
                &library::SourceId::new("source"),
                "artist",
                "artist-object",
            ),
            artwork_binding: None,
            album_artist: false,
            name: "Performer".to_string(),
            sort_text: "performer".to_string(),
            state: library::TrackState {
                favorite: false,
                rating: None,
                play_count: 0,
                last_played: None,
                ..Default::default()
            },
            summary: library::CollectionSummary {
                album_count: 1,
                track_count: 1,
                duration_millis: 1,
                downloaded_count: 0,
                ..Default::default()
            },
        });
        assert_eq!(
            item.field_links(LibraryField::Title),
            DetailLinks::route(
                "Performer",
                Some(Route::ArtistDetail(library::source_entity_uri(
                    &library::SourceId::new("source"),
                    "artist",
                    "artist-object"
                )))
            )
        );
    }
}
