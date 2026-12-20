use super::Shell;
use crate::menus::media_menus::remove_playlist_entry_selection;
use crate::playlists::picker;
use crate::widgets::media_drag::MediaDragSource;
use crate::widgets::selection::TrackSelectionSnapshot;
use adw::prelude::*;
use gtk::glib;
use rufin_core::playback::QueuePlacement;
use rufin_core::settings::shortcuts::ShortcutAction;
use std::rc::Rc;
#[derive(Clone, Copy)]
enum SelectionShortcut {
    Play(QueuePlacement),
    AddToPlaylist,
    Download,
    EditMetadata,
    Delete,
}

impl SelectionShortcut {
    fn of(action: ShortcutAction) -> Option<Self> {
        Some(match action {
            ShortcutAction::SelectionPlayNext => Self::Play(QueuePlacement::Next),
            ShortcutAction::SelectionPlayLater => Self::Play(QueuePlacement::Last),
            ShortcutAction::SelectionAddToPlaylist => Self::AddToPlaylist,
            ShortcutAction::SelectionDownload => Self::Download,
            ShortcutAction::SelectionEditMetadata => Self::EditMetadata,
            ShortcutAction::SelectionRemove => Self::Delete,
            _ => return None,
        })
    }
}
impl Shell {
    pub(crate) fn focus_current_route_search(&self) {
        if self.route_keyboard_available()
            && let Some(search) = self.current_route_search()
        {
            search.focus();
        }
    }

    pub(crate) fn focus_topbar_search(&self) {
        if self.transient_route_input_active() {
            return;
        }
        self.chrome.topbar.open_command_center(false);
    }

    fn route_keyboard_available(&self) -> bool {
        self.activity.borrow().is_none()
            && !self.fullscreen_player_visible()
            && !self.transient_route_input_active()
    }

    fn playback_keyboard_available(&self) -> bool {
        !self.transient_route_input_active()
    }

    fn transient_route_input_active(&self) -> bool {
        self.preferences.active_dialog().is_some()
            || self.source.add_server.borrow().is_some()
            || self
                .player_ui
                .selected_lyrics()
                .is_some_and(|lyrics| lyrics.search_dialog.borrow().is_some())
    }

    pub(crate) fn connect_route_keyboard(self: &Rc<Self>) {
        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let shell = Rc::clone(self);
        key.connect_key_pressed(move |_, key, _, state| {
            let current_focus = GtkWindowExt::focus(&shell.chrome.window);
            if current_focus
                .as_ref()
                .is_some_and(|focus| shell.chrome.topbar.contains_search_focus(focus))
            {
                return glib::Propagation::Proceed;
            }
            let pressed = super::shortcuts::pressed_action(&shell, key, state);
            let selection_available = (shell.route_keyboard_available()
                || shell.queue_selection_focused(current_focus.as_ref()))
                && !focus_blocks_selection_shortcut(current_focus.as_ref());
            if selection_available
                && let Some(shortcut) = pressed
                    .as_ref()
                    .and_then(|(action, _)| SelectionShortcut::of(*action))
                && shell.run_selection_shortcut(shortcut, current_focus.as_ref())
            {
                return glib::Propagation::Stop;
            }
            // Enter on a selection does what a double-click on a track does.
            if selection_available
                && matches!(key, gtk::gdk::Key::Return | gtk::gdk::Key::KP_Enter)
                && key_has_no_shortcut_modifiers(state)
            {
                let activation = shell.settings.current.borrow().input.track_activation;
                if let Some(placement) = super::shortcuts::click_placement(activation)
                    && shell.run_selection_shortcut(
                        SelectionShortcut::Play(placement),
                        current_focus.as_ref(),
                    )
                {
                    return glib::Propagation::Stop;
                }
            }
            // A key without modifiers is the window's only while nothing is typed into.
            if let Some((action, combo)) = &pressed
                && combo.is_plain()
                && shell.playback_keyboard_available()
                && !focus_blocks_playback_shortcut(current_focus.as_ref())
                && super::shortcuts::activate(&shell, *action)
            {
                return glib::Propagation::Stop;
            }
            if key_has_no_shortcut_modifiers(state)
                && shell.route_keyboard_available()
                && !focus_blocks_page_navigation(
                    current_focus.as_ref(),
                    &shell.route_viewport.route_host,
                )
                && let Some(direction) = page_navigation_direction(key)
            {
                return shell.navigate_current_route_items(direction);
            }
            let Some(search) = shell.current_route_search() else {
                return glib::Propagation::Proceed;
            };
            if !shell.settings.current.borrow().type_to_search_enabled
                || !shell.route_keyboard_available()
                || key_should_bypass_type_to_search(state)
                || focus_blocks_type_to_search(
                    GtkWindowExt::focus(&shell.chrome.window).as_ref(),
                    &search.search,
                )
            {
                return glib::Propagation::Proceed;
            }
            let Some(character) = key.to_unicode().filter(|character| !character.is_control())
            else {
                return glib::Propagation::Proceed;
            };
            if character.is_whitespace() && search.search.text().trim().is_empty() {
                return glib::Propagation::Proceed;
            }
            let mut position = search.search.position();
            if let Some((start, end)) = search.search.selection_bounds() {
                search.search.delete_text(start, end);
                position = start;
            }
            search
                .search
                .insert_text(&character.to_string(), &mut position);
            search.search.set_position(position);
            search.focus();
            glib::Propagation::Stop
        });
        self.chrome.window.add_controller(key);
    }

    fn run_selection_shortcut(
        self: &Rc<Self>,
        shortcut: SelectionShortcut,
        focus: Option<&gtk::Widget>,
    ) -> bool {
        if matches!(shortcut, SelectionShortcut::Delete) {
            return self.remove_focused_selection(focus);
        }
        if self.queue_selection_focused(focus) {
            let Some(queue) = self.player_ui.selected_queue() else {
                return false;
            };
            let Some(selection) = queue.selected_rows() else {
                return false;
            };
            match shortcut {
                SelectionShortcut::Play(placement) => {
                    crate::menus::media_menus::place_queue_selection(
                        &self.products.playback,
                        selection.selection,
                        placement,
                    );
                }
                SelectionShortcut::AddToPlaylist => {
                    picker::present(
                        self,
                        MediaDragSource::media_uris(selection.media_uris.iter().cloned()),
                    );
                }
                SelectionShortcut::Download | SelectionShortcut::EditMetadata => return false,
                SelectionShortcut::Delete => unreachable!(),
            }
            return true;
        }
        if let Some(selection) = self.current_playlist_entry_selection_snapshot() {
            match shortcut {
                SelectionShortcut::Play(placement) => {
                    selection.play(&self.products.playback, placement, false)
                }
                SelectionShortcut::AddToPlaylist => {
                    picker::present(self, MediaDragSource::playlist_entries(selection))
                }
                SelectionShortcut::Download => crate::menus::media_menus::download(
                    self,
                    &MediaDragSource::playlist_entries(selection),
                    false,
                ),
                SelectionShortcut::EditMetadata => {
                    crate::editors::metadata::present_track_metadata_dialog(self, selection.input)
                }
                SelectionShortcut::Delete => unreachable!(),
            }
            return true;
        }
        let Some(selection) = self.focused_track_selection(focus) else {
            return false;
        };
        match shortcut {
            SelectionShortcut::Play(placement) => {
                selection.play(&self.products.playback, placement, false)
            }
            SelectionShortcut::AddToPlaylist => {
                picker::present(self, MediaDragSource::selection(selection))
            }
            SelectionShortcut::Download => crate::menus::media_menus::download(
                self,
                &MediaDragSource::selection(selection),
                false,
            ),
            SelectionShortcut::EditMetadata => {
                crate::editors::metadata::present_track_metadata_dialog(self, selection.input)
            }
            SelectionShortcut::Delete => unreachable!(),
        }
        true
    }

    fn remove_focused_selection(self: &Rc<Self>, focus: Option<&gtk::Widget>) -> bool {
        if self.queue_selection_focused(focus) {
            let Some(selection) = self
                .player_ui
                .selected_queue()
                .and_then(|queue| queue.selected_rows())
            else {
                return false;
            };
            self.products.playback.remove_many(selection.selection);
            return true;
        }
        self.current_playlist_entry_selection_snapshot()
            .is_some_and(|selection| remove_playlist_entry_selection(self, selection))
    }

    fn focused_track_selection(
        &self,
        _focus: Option<&gtk::Widget>,
    ) -> Option<TrackSelectionSnapshot> {
        self.current_route_track_selection_snapshot()
    }

    fn queue_selection_focused(&self, focus: Option<&gtk::Widget>) -> bool {
        focus.is_some_and(|focus| {
            focus.is_ancestor(&self.player_ui.right_panel.queue.root)
                || focus.is_ancestor(&self.player_ui.views.fullscreen_player.queue.root)
        })
    }
}
fn key_should_bypass_type_to_search(state: gtk::gdk::ModifierType) -> bool {
    state.intersects(
        gtk::gdk::ModifierType::ALT_MASK
            | gtk::gdk::ModifierType::CONTROL_MASK
            | gtk::gdk::ModifierType::SUPER_MASK
            | gtk::gdk::ModifierType::HYPER_MASK
            | gtk::gdk::ModifierType::META_MASK,
    )
}

fn key_has_no_shortcut_modifiers(state: gtk::gdk::ModifierType) -> bool {
    !state.intersects(
        gtk::gdk::ModifierType::SHIFT_MASK
            | gtk::gdk::ModifierType::ALT_MASK
            | gtk::gdk::ModifierType::CONTROL_MASK
            | gtk::gdk::ModifierType::SUPER_MASK
            | gtk::gdk::ModifierType::HYPER_MASK
            | gtk::gdk::ModifierType::META_MASK,
    )
}

fn page_navigation_direction(key: gtk::gdk::Key) -> Option<gtk::DirectionType> {
    match key {
        gtk::gdk::Key::Up => Some(gtk::DirectionType::Up),
        gtk::gdk::Key::Down => Some(gtk::DirectionType::Down),
        gtk::gdk::Key::Left => Some(gtk::DirectionType::Left),
        gtk::gdk::Key::Right => Some(gtk::DirectionType::Right),
        _ => None,
    }
}

fn focus_blocks_playback_shortcut(focus: Option<&gtk::Widget>) -> bool {
    focus.is_some_and(|focus| focus_is_text_input(focus) || focus_is_in_dialog(focus))
}

fn focus_blocks_selection_shortcut(focus: Option<&gtk::Widget>) -> bool {
    focus.is_some_and(|focus| focus_is_text_input(focus) || focus_is_in_dialog(focus))
}

/// Arrows move through the page's items only from inside the page, or with nothing focused;
/// elsewhere they stay GTK's, which moves through the sidebar, a toolbar or a list.
fn focus_blocks_page_navigation(focus: Option<&gtk::Widget>, page: &impl IsA<gtk::Widget>) -> bool {
    focus.is_some_and(|focus| {
        !focus.is_ancestor(page)
            || focus_is_text_input(focus)
            || focus.is::<gtk::Range>()
            || focus.ancestor(gtk::Range::static_type()).is_some()
            || focus.is::<gtk::DropDown>()
            || focus.ancestor(gtk::DropDown::static_type()).is_some()
    })
}

fn focus_is_in_dialog(focus: &gtk::Widget) -> bool {
    focus.is::<adw::Dialog>() || focus.ancestor(adw::Dialog::static_type()).is_some()
}

fn focus_is_text_input(focus: &gtk::Widget) -> bool {
    focus.is::<gtk::Editable>()
        || focus.is::<gtk::TextView>()
        || focus.ancestor(gtk::Editable::static_type()).is_some()
        || focus.ancestor(gtk::TextView::static_type()).is_some()
}

fn focus_blocks_type_to_search(focus: Option<&gtk::Widget>, search: &gtk::SearchEntry) -> bool {
    let Some(focus) = focus else {
        return false;
    };
    focus.is_ancestor(search) || focus_is_text_input(focus) || focus_is_in_dialog(focus)
}
