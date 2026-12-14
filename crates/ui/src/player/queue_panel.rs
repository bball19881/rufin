//! The queue panel, the same in the right sidebar and in the fullscreen player: its tabs (Up
//! next, Chat in a room, Queues), Up next's row with the count and the tools, and the rows.
//! Select mode turns the row into the selection's and raises its bar over the list's end.
use std::cell::{Cell, RefCell};

use adw::prelude::*;
use localization::{tr, tr_with};

/// The gap between an icon and its name in a tab.
const TAB_NAME_GAP: i32 = 8;

/// The panel's tabs, by their toggle names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum QueueTab {
    UpNext,
    Chat,
    Queues,
}

impl QueueTab {
    const ALL: [Self; 3] = [Self::UpNext, Self::Chat, Self::Queues];

    fn name(self) -> &'static str {
        match self {
            Self::UpNext => "upnext",
            Self::Chat => "chat",
            Self::Queues => "queues",
        }
    }

    fn label(self) -> String {
        tr(match self {
            Self::UpNext => "Up next",
            Self::Chat => "Chat",
            Self::Queues => "Queues",
        })
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.name() == name)
    }
}

pub(crate) struct QueuePanel {
    pub root: gtk::Box,
    pub tabs: adw::ToggleGroup,
    /// The tabs as the resource declares them, which the row's toggles are made from.
    toggles: [adw::Toggle; 3],
    /// Which tabs the row has: Chat comes and goes.
    shown: [Cell<bool>; 3],
    head: gtk::Stack,
    lead: gtk::Stack,
    count: gtk::Label,
    room_name: gtk::Label,
    room_songs: gtk::Label,
    pub undo: gtk::Button,
    search_button: gtk::ToggleButton,
    /// More's entries: Select, Create a playlist from queue, and Scroll to current item.
    pub select_action: gtk::gio::SimpleAction,
    pub playlist_action: gtk::gio::SimpleAction,
    pub scroll_action: gtk::gio::SimpleAction,
    pub clear_button: gtk::Button,
    pub customize_button: gtk::Button,
    pub search: gtk::SearchEntry,
    search_leave: gtk::ToggleButton,
    pub leave_select: gtk::Button,
    selected: gtk::Label,
    pub select_all: gtk::Button,
    body: gtk::Stack,
    /// Up next's rows: the queue's table is built into its scroller.
    pub list: gtk::Box,
    pub loading: adw::Spinner,
    chat_host: adw::Bin,
    queues_host: adw::Bin,
    rise: gtk::Revealer,
    pub move_up: gtk::Button,
    pub move_down: gtk::Button,
    pub add_to: gtk::Button,
    pub remove: gtk::Button,
    pub(crate) header: crate::widgets::table_header::ColumnViewHeader,
    pub(crate) width_fit: RefCell<Option<crate::widgets::table_sizing::ColumnViewWidthFit>>,
    /// The rows' round marks, shown in Select mode.
    pub(crate) marks: RefCell<Option<gtk::ColumnViewColumn>>,
    /// The tabs not open show their icon alone: the row cannot fit every name.
    tight: Cell<bool>,
    /// The width the tab row has.
    tabs_room: Cell<i32>,
    chat_label: RefCell<String>,
}

impl QueuePanel {
    pub(crate) fn new(sidebar: bool) -> Self {
        let resource = "player/queue_panel.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            panel: gtk::Box,
            tabs: adw::ToggleGroup,
            upnext_tab: adw::Toggle,
            chat_tab: adw::Toggle,
            queues_tab: adw::Toggle,
            head: gtk::Stack,
            lead: gtk::Stack,
            count: gtk::Label,
            room_name: gtk::Label,
            room_songs: gtk::Label,
            undo: gtk::Button,
            search_button: gtk::ToggleButton,
            more_button: gtk::Button,
            clear_button: gtk::Button,
            customize_button: gtk::Button,
            search: gtk::SearchEntry,
            search_leave: gtk::ToggleButton,
            leave_select: gtk::Button,
            selected: gtk::Label,
            select_all: gtk::Button,
            body: gtk::Stack,
            list: gtk::Box,
            loading: adw::Spinner,
            chat_host: adw::Bin,
            queues_host: adw::Bin,
            rise: gtk::Revealer,
            select_bar: gtk::Box,
            move_up: gtk::Button,
            move_down: gtk::Button,
            add_to: gtk::Button,
            remove: gtk::Button,
        });
        if sidebar {
            panel.add_css_class("sidebar");
        }
        crate::widgets::controls::configure_search_entry(&search);
        // Chat joins the row only in a room.
        tabs.remove(&chat_tab);
        customize_button.set_visible(sidebar);
        let select_action = gtk::gio::SimpleAction::new("select", None);
        let playlist_action = gtk::gio::SimpleAction::new("create-playlist", None);
        let scroll_action = gtk::gio::SimpleAction::new("scroll-to-current", None);
        let actions = gtk::gio::SimpleActionGroup::new();
        actions.add_action(&select_action);
        actions.add_action(&playlist_action);
        actions.add_action(&scroll_action);
        panel.insert_action_group("queue-panel", Some(&actions));
        let menu = gtk::gio::Menu::new();
        for (label, action, icon) in [
            (tr("Select"), "select", "rufin-selection-mode-symbolic"),
            (
                tr("Create a playlist from queue"),
                "create-playlist",
                "rufin-playlists-symbolic",
            ),
            (
                tr("Scroll to current item"),
                "scroll-to-current",
                "rufin-find-location-symbolic",
            ),
        ] {
            let item =
                gtk::gio::MenuItem::new(Some(&label), Some(&format!("queue-panel.{action}")));
            item.set_icon(&gtk::gio::ThemedIcon::new(icon));
            menu.append_item(&item);
        }
        // A plain button as its neighbours are, which opens the menu; the rows show their icons
        // each time it opens, as the menu builds them anew.
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(&more_button);
        popover.connect_show(crate::widgets::interactions::show_native_menu_icons);
        more_button.connect_clicked(move |_| popover.popup());
        rise.set_child(Some(&select_bar));
        let this = Self {
            root: panel,
            tabs,
            toggles: [upnext_tab, chat_tab, queues_tab],
            shown: [true, false, true].map(Cell::new),
            head,
            lead,
            count,
            room_name,
            room_songs,
            undo,
            search_button,
            select_action,
            playlist_action,
            scroll_action,
            clear_button,
            customize_button,
            search,
            search_leave,
            leave_select,
            selected,
            select_all,
            body,
            list,
            loading,
            chat_host,
            queues_host,
            rise,
            move_up,
            move_down,
            add_to,
            remove,
            header: crate::widgets::table_header::ColumnViewHeader::new(),
            width_fit: RefCell::new(None),
            marks: RefCell::new(None),
            tight: Cell::new(false),
            tabs_room: Cell::new(0),
            chat_label: RefCell::new(tr("Chat")),
        };
        this.show_tab();
        this
    }

    pub(crate) fn tab(&self) -> QueueTab {
        (self.tabs.active_name())
            .and_then(|name| QueueTab::from_name(&name))
            .unwrap_or(QueueTab::UpNext)
    }

    pub(crate) fn set_tab(&self, tab: QueueTab) {
        if self.tab() != tab {
            self.tabs.set_active_name(Some(tab.name()));
        }
    }

    /// Shows what the open tab holds: each tab's page owns everything below the tabs.
    pub(crate) fn show_tab(&self) {
        let tab = self.tab();
        if tab != QueueTab::UpNext && self.selecting() {
            self.set_selecting(false);
        }
        self.body.set_visible_child_name(tab.name());
        self.sync_tab_labels();
    }

    /// Each tab shows its icon and name; only where the row cannot fit every name do the tabs
    /// not open show their icon alone, with the name in their tooltip.
    fn sync_tab_labels(&self) {
        let open = self.tab();
        // The row's natural width with every name: what it needs now, and the names it hides.
        let hidden: i32 = QueueTab::ALL
            .iter()
            .filter_map(|tab| {
                self.tabs
                    .toggle_by_name(tab.name())
                    .map(|toggle| (tab, toggle))
            })
            .filter(|(_, toggle)| toggle.label().is_none())
            .map(|(tab, _)| {
                let label = match tab {
                    QueueTab::Chat => self.chat_label.borrow().clone(),
                    tab => tab.label(),
                };
                self.tabs.create_pango_layout(Some(&label)).pixel_size().0 + TAB_NAME_GAP
            })
            .sum();
        let needed = self.tabs.measure(gtk::Orientation::Horizontal, -1).1 + hidden;
        let room = self.tabs_room.get();
        self.tight.set(room > 0 && needed > room);
        for tab in QueueTab::ALL {
            let Some(toggle) = self.tabs.toggle_by_name(tab.name()) else {
                continue;
            };
            let label = match tab {
                QueueTab::Chat => self.chat_label.borrow().clone(),
                tab => tab.label(),
            };
            toggle.set_tooltip(&label);
            let shown = (!self.tight.get() || tab == open).then_some(label.as_str());
            if toggle.label().as_deref() != shown {
                toggle.set_label(shown);
            }
        }
    }

    /// Adds or takes away a tab, keeping the row's order and the open tab.
    fn show_toggle(&self, index: usize, shown: bool) {
        if self.shown[index].replace(shown) == shown {
            return;
        }
        // The row is rebuilt in order; the open tab changes once, when it is done.
        let open = self.tabs.active_name();
        let _frozen = self.tabs.freeze_notify();
        self.tabs.remove_all();
        // A toggle taken out of the row does not come back: each comes in anew.
        for (toggle, shown) in self.toggles.iter().zip(&self.shown) {
            if shown.get() {
                let mut fresh = adw::Toggle::builder().name(toggle.name().as_str());
                if let Some(icon) = toggle.icon_name() {
                    fresh = fresh.icon_name(icon.as_str());
                }
                self.tabs.add(fresh.build());
            }
        }
        if let Some(open) = open {
            self.tabs.set_active_name(Some(&open));
        }
        self.sync_tab_labels();
    }

    /// The chat's tab is there while in a room, its label counting what is unread.
    pub(crate) fn set_chat(&self, room: bool, unread: usize) {
        if !room && self.tab() == QueueTab::Chat {
            self.set_tab(QueueTab::UpNext);
        }
        self.show_toggle(1, room);
        self.chat_label.replace(match unread {
            0 => tr("Chat"),
            unread => tr_with("Chat ({count})", &[("count", &unread.to_string())]),
        });
        self.sync_tab_labels();
    }

    /// The count row: the queue's length, or in a room its name over what the listener has.
    pub(crate) fn show_count(&self, total: usize, room: Option<&rufin_core::room::RoomView>) {
        self.count
            .set_text(&localization::track_count_text(total as u64));
        match room {
            Some(room) => {
                self.lead.set_visible_child_name("room");
                self.room_name.set_text(&room.name);
                let songs = tr_with(
                    "You have {have} of {songs} songs",
                    &[
                        ("have", &room.have.to_string()),
                        ("songs", &room.songs.to_string()),
                    ],
                );
                self.room_songs.set_text(&songs);
                self.room_songs.set_tooltip_text(Some(&songs));
                self.room_name.set_tooltip_text(Some(&room.name));
                self.undo.set_visible(room.undo);
                // Only the host clears a room's queue.
                self.clear_button.set_sensitive(room.hosting);
            }
            None => {
                self.lead.set_visible_child_name("count");
                self.undo.set_visible(false);
                self.clear_button.set_sensitive(true);
            }
        }
    }

    pub(crate) fn searching(&self) -> bool {
        self.search_button.is_active()
    }

    /// Search: the field takes the row; Search, still on, leaves it and clears the field.
    fn set_searching(&self, searching: bool) {
        if self.search_button.is_active() != searching {
            self.search_button.set_active(searching);
        }
        if self.search_leave.is_active() != searching {
            self.search_leave.set_active(searching);
        }
        if searching {
            self.head.set_visible_child_name("search");
            self.search.grab_focus();
        } else {
            self.search.set_text("");
            if !self.selecting() {
                self.head.set_visible_child_name("idle");
            }
        }
    }

    pub(crate) fn selecting(&self) -> bool {
        self.root.has_css_class("selecting")
    }

    /// Select mode, where Up next stands: the count row becomes the selection's, every row shows
    /// its mark, and the selection's bar rises over the list's end.
    pub(crate) fn set_selecting(&self, selecting: bool) {
        if self.selecting() == selecting {
            return;
        }
        if selecting {
            self.root.add_css_class("selecting");
        } else {
            self.root.remove_css_class("selecting");
        }
        self.head.set_visible_child_name(if selecting {
            "select"
        } else if self.searching() {
            "search"
        } else {
            "idle"
        });
        if let Some(marks) = self.marks.borrow().as_ref() {
            marks.set_visible(selecting);
        }
        // The marks' column takes its width from the others while it shows.
        if let Some(fit) = self.width_fit.borrow().as_ref() {
            fit.refit();
        }
        self.rise.set_reveal_child(selecting);
    }

    /// What Select mode's row and bar say about the selection.
    pub(crate) fn show_selection(&self, picked: u32, first: bool, last: bool) {
        self.selected.set_text(&tr_with(
            "{count} selected",
            &[("count", &picked.to_string())],
        ));
        self.move_up.set_sensitive(picked > 0 && !first);
        self.move_down.set_sensitive(picked > 0 && !last);
        self.add_to.set_sensitive(picked > 0);
        self.remove.set_sensitive(picked > 0);
    }

    /// Puts the chat or the queues' list, which the panels share, into this panel.
    pub(crate) fn host_shared(&self, chat: &gtk::Widget, queues: &gtk::Widget) {
        host(&self.chat_host, chat);
        host(&self.queues_host, queues);
    }

    /// Binds what the panel does by itself: tabs, Search and leaving Select mode.
    pub(crate) fn connect(self: &std::rc::Rc<Self>) {
        // The tabs follow the room their row has.
        if let Some(parent) = self.tabs.parent().and_downcast::<gtk::Box>() {
            let weak = std::rc::Rc::downgrade(self);
            parent.remove(&self.tabs);
            let owner = crate::widgets::layout::allocation_owner(&self.tabs, move |width, _| {
                if let Some(panel) = weak.upgrade() {
                    let room = width - panel.tabs.margin_start() - panel.tabs.margin_end();
                    if panel.tabs_room.replace(room) != room {
                        panel.sync_tab_labels();
                    }
                }
            });
            owner.set_halign(gtk::Align::Fill);
            parent.prepend(&owner);
        }
        let weak = std::rc::Rc::downgrade(self);
        self.tabs.connect_active_name_notify(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.show_tab();
            }
        });
        let weak = std::rc::Rc::downgrade(self);
        self.search_button.connect_toggled(move |button| {
            if let Some(panel) = weak.upgrade() {
                panel.set_searching(button.is_active());
            }
        });
        let weak = std::rc::Rc::downgrade(self);
        self.search_leave.connect_toggled(move |button| {
            if let Some(panel) = weak.upgrade() {
                panel.set_searching(button.is_active());
            }
        });
        let weak = std::rc::Rc::downgrade(self);
        self.search.connect_stop_search(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.set_searching(false);
            }
        });
    }
}

/// Moves `widget` into `bin`, out of the other panel's.
pub(crate) fn host(bin: &adw::Bin, widget: &impl IsA<gtk::Widget>) {
    let widget = widget.as_ref();
    if widget.parent().as_ref() == Some(bin.upcast_ref()) {
        return;
    }
    if let Some(parent) = widget.parent() {
        if let Some(other) = parent.downcast_ref::<adw::Bin>() {
            other.set_child(gtk::Widget::NONE);
        } else if let Some(other) = parent.downcast_ref::<gtk::Box>() {
            other.remove(widget);
        }
    }
    bin.set_child(Some(widget));
}
