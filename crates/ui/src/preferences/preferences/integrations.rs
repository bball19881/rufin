//! Integrations: where Rufin scrobbles, looks covers and lyrics up, shows what plays and reads
//! remote folders. Wide windows list them beside the open one's page; narrow windows open each
//! page from the list.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use adw::prelude::*;
use localization::{tr, tr_with};
use rufin_core::plugins::{PluginOwner, ProviderRow};
use rufin_core::presence::DisplayType;
use rufin_core::runtime::{
    ScrobblingAccount, ScrobblingConnection, ScrobblingConnectionEvent, ScrobblingPreferences,
    ScrobblingProtocol, ScrobblingServerPreferences, ScrobblingServerRequest,
};
use rufin_core::settings::{ApplicationPreferences, IrohRelay, Settings, SettingsSection};

use super::reorder_row::{ProviderList, ReorderRowPresentation, reorder_row};
use super::source::login::IntegrationKind;
use super::{PreferencesNavigationControls, ScrobblingCredentialDrafts, show_discord_flatpak_help};
use crate::shell::shell::Shell;
use crate::widgets::settings::follow_while_mapped;

const LASTFM_API_CREATE_URL: &str = "https://www.last.fm/api/account/create";
const LISTENBRAINZ_TOKEN_URL: &str = "https://listenbrainz.org/settings/";
const FANART_KEY_URL: &str = "https://fanart.tv/get-an-api-key/";
const LIST_WIDTH: i32 = 272;

/// A scrobbling account's row: its status and the button that connects it.
#[derive(Clone)]
struct Account {
    row: adw::ActionRow,
    action: gtk::Button,
}

impl Account {
    fn set_status(&self, status: &str) {
        self.row.set_subtitle(status);
    }

    /// Connect is the primary action until the account is connected.
    fn show(&self, connected: bool, status: &str) {
        if !self.action.is_sensitive() {
            return;
        }
        self.set_status(status);
        self.action.set_label(&if connected {
            tr("Reconnect")
        } else {
            tr("Connect")
        });
        if connected {
            self.action.remove_css_class("suggested-action");
        } else {
            self.action.add_css_class("suggested-action");
        }
    }
}

/// An integration in the list.
struct ListItem {
    id: String,
    row: gtk::ListBoxRow,
    name: gtk::Label,
    status: gtk::Label,
    chevron: gtk::Image,
}

impl ListItem {
    fn new(id: &str, name: &str) -> Self {
        let resource = "preferences/integration_row.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            row: gtk::ListBoxRow,
            row_name: gtk::Label,
            row_status: gtk::Label,
            row_chevron: gtk::Image,
        });
        row_name.set_label(name);
        Self {
            id: id.to_owned(),
            row,
            name: row_name,
            status: row_status,
            chevron: row_chevron,
        }
    }

    fn show(&self, status: &str) {
        self.status.set_label(status);
    }
}

/// The drive a plugin adds, or the plugin of saved drive connections that no plugin adds now:
/// its page of connections, entered from the list after WebDAV and SMB.
struct DriveFolders {
    plugin: String,
    page: adw::PreferencesPage,
    group: adw::PreferencesGroup,
    add: adw::ActionRow,
}

/// A drive's entry and page, by its plugin.
fn drive_folders_id(plugin: &str) -> String {
    format!("drive:{plugin}")
}

/// The entry whose page lists `connection`: WebDAV, SMB or its drive's.
fn folder_kind_id(connection: &rufin_core::source::FileIntegration) -> Option<String> {
    match connection.kind.as_str() {
        "plugin" => connection.plugin.as_deref().map(drive_folders_id),
        kind => Some(kind.to_owned()),
    }
}

/// A scrobbling server the user added, with its page.
struct ServerItem {
    id: String,
    item: ListItem,
    page: adw::PreferencesPage,
    account: Account,
    url: adw::ActionRow,
    /// An Audioscrobbler server's username and password, shown while it is signed out.
    sign_in: [adw::EntryRow; 2],
    enabled: adw::SwitchRow,
    now_playing: adw::SwitchRow,
}

struct Integrations {
    shell: Rc<Shell>,
    controls: PreferencesNavigationControls,
    navigation: gtk::glib::WeakRef<adw::NavigationView>,
    detail_page: adw::NavigationPage,
    split: gtk::Box,
    list_scroller: gtk::ScrolledWindow,
    sections: gtk::Box,
    separator: gtk::Separator,
    details: gtk::Stack,
    lists: [gtk::ListBox; 5],
    items: RefCell<Vec<ListItem>>,
    servers: RefCell<Vec<ServerItem>>,
    /// The scrobblers plugins add, each an entry that opens its plugin's own page.
    plugin_scrobblers: RefCell<Vec<ListItem>>,
    add_server_row: gtk::ListBoxRow,
    /// The built-in accounts, with the group of their Disconnect row.
    accounts: [(&'static str, Account, adw::PreferencesGroup); 3],
    /// Remote folder rows by connection, with the entry of their kind.
    folders: RefCell<Vec<(sources::SourceId, String, adw::ActionRow)>>,
    folder_groups: [(adw::PreferencesGroup, adw::ActionRow); 2],
    drives: RefCell<Vec<DriveFolders>>,
    /// The lyrics providers, by id.
    lyrics: Rc<ProviderGroup>,
    narrow: Cell<Option<bool>>,
}

pub(super) fn page(
    shell: &Rc<Shell>,
    drafts: &ScrobblingCredentialDrafts,
    controls: &PreferencesNavigationControls,
) -> gtk::Widget {
    let resource = "preferences/integrations.ui";
    let builder = crate::ui_resource::builder(resource);
    crate::objects!(builder, resource, {
        navigation: adw::NavigationView,
        detail_page: adw::NavigationPage,
        split: gtk::Box,
        list_scroller: gtk::ScrolledWindow,
        sections: gtk::Box,
        split_separator: gtk::Separator,
        details: gtk::Stack,
        scrobbling_list: gtk::ListBox,
        lookups_list: gtk::ListBox,
        presence_list: gtk::ListBox,
        folders_list: gtk::ListBox,
        network_list: gtk::ListBox,
        relay_mode: adw::ComboRow,
        relay_address: adw::EntryRow,
        relay_public_link: adw::ActionRow,
        relay_privacy_link: adw::ActionRow,
        relay_host_link: adw::ActionRow,
        lastfm_account: adw::ActionRow,
        lastfm_connect: gtk::Button,
        listenbrainz_account: adw::ActionRow,
        listenbrainz_connect: gtk::Button,
        librefm_account: adw::ActionRow,
        librefm_connect: gtk::Button,
        lastfm_disconnect_group: adw::PreferencesGroup,
        listenbrainz_disconnect_group: adw::PreferencesGroup,
        librefm_disconnect_group: adw::PreferencesGroup,
        webdav_group: adw::PreferencesGroup,
        smb_group: adw::PreferencesGroup,
        add_webdav: adw::ActionRow,
        add_smb: adw::ActionRow,
        lyrics_providers: adw::PreferencesGroup,
    });
    let [lastfm, listenbrainz, librefm] = [
        (lastfm_account, lastfm_connect),
        (listenbrainz_account, listenbrainz_connect),
        (librefm_account, librefm_connect),
    ]
    .map(|(row, action)| Account { row, action });

    let entries = [
        (&scrobbling_list, "lastfm", "Last.fm".into()),
        (&scrobbling_list, "listenbrainz", "ListenBrainz".into()),
        (&scrobbling_list, "librefm", "Libre.fm".into()),
        (&scrobbling_list, "add_server", tr("Add server")),
        (&lookups_list, "metadata", tr("Metadata")),
        (&lookups_list, "lyrics", tr("Lyrics")),
        (&presence_list, "discord", "Discord".into()),
        (&presence_list, "links", tr("Page links")),
        (&presence_list, "now_playing_files", tr("Now playing files")),
        (&folders_list, "webdav", tr("WebDAV / Nextcloud")),
        (&folders_list, "smb", tr("SMB / Samba")),
        (&network_list, "iroh_relay", tr("Iroh relay")),
    ];
    let mut items = Vec::new();
    for (list, id, name) in entries {
        let item = ListItem::new(id, &name);
        list.append(&item.row);
        items.push(item);
    }
    let add_server_row = items[3].row.clone();
    items[3].show(&tr("ListenBrainz or Audioscrobbler API"));

    let lyrics = lyrics_provider_group(shell, &lyrics_providers);
    let state = Rc::new(Integrations {
        shell: Rc::clone(shell),
        controls: controls.clone(),
        navigation: navigation.downgrade(),
        detail_page,
        split,
        list_scroller,
        sections,
        separator: split_separator,
        details,
        lists: [
            scrobbling_list,
            lookups_list,
            presence_list,
            folders_list,
            network_list,
        ],
        items: RefCell::new(items),
        servers: RefCell::new(Vec::new()),
        plugin_scrobblers: RefCell::new(Vec::new()),
        add_server_row,
        accounts: [
            ("lastfm", lastfm.clone(), lastfm_disconnect_group),
            (
                "listenbrainz",
                listenbrainz.clone(),
                listenbrainz_disconnect_group,
            ),
            ("librefm", librefm.clone(), librefm_disconnect_group),
        ],
        folders: RefCell::new(Vec::new()),
        folder_groups: [(webdav_group, add_webdav), (smb_group, add_smb)],
        drives: RefCell::new(Vec::new()),
        lyrics,
        narrow: Cell::new(None),
    });

    bind_scrobbling(&state, &builder, drafts, &lastfm, &listenbrainz, &librefm);
    bind_add_server(&state, &builder);
    bind_metadata(shell, &builder);
    bind_lyrics(&state, &builder);
    bind_presence(shell, &builder);
    super::now_playing_files::bind(shell, &builder);
    bind_folders(&state);

    for list in &state.lists {
        let weak = Rc::downgrade(&state);
        list.connect_row_activated(move |_, row| {
            if let Some(state) = weak.upgrade() {
                state.open(row);
            }
        });
    }
    let weak = Rc::downgrade(&state);
    state.details.connect_visible_child_name_notify(move |_| {
        if let Some(state) = weak.upgrade() {
            state.show_selection();
        }
    });
    controls.set_navigation(&navigation);
    controls.set_nested_page_visible(false);
    let popped_controls = controls.clone();
    navigation.connect_popped(move |_, _| popped_controls.set_nested_page_visible(false));
    if let Some(split) = controls.categories_split() {
        let weak = Rc::downgrade(&state);
        split.connect_collapsed_notify(move |split| {
            if let Some(state) = weak.upgrade() {
                state.set_narrow(split.is_collapsed());
            }
        });
        state.set_narrow(split.is_collapsed());
    } else {
        state.set_narrow(false);
    }
    state.details.set_visible_child_name("lastfm");
    state.show_selection();
    state.open_requested();
    // The drives follow plugins as they come and go.
    let (plugins, weak) = (shell.products.plugins.clone(), Rc::downgrade(&state));
    follow_while_mapped(
        &navigation,
        move || plugins.changes(),
        move |_| {
            if let Some(state) = weak.upgrade() {
                state.sync_folders();
            }
        },
    );
    let weak = Rc::downgrade(&state);
    navigation.connect_map(move |_| {
        if let Some(state) = weak.upgrade() {
            state.open_requested();
            state.sync_plugin_scrobblers();
        }
    });

    super::open_link(&relay_public_link, shell, RELAY_PUBLIC_URL);
    super::open_link(&relay_privacy_link, shell, RELAY_PRIVACY_URL);
    super::open_link(&relay_host_link, shell, RELAY_HOST_URL);
    let save = |shell: &Rc<Shell>, choice: IrohRelay| {
        if shell.products.settings.iroh_relay() == choice {
            return;
        }
        if let Err(error) = shell.products.settings.set_iroh_relay(choice) {
            (shell.control_feedback).show_feedback_toast(error.to_string());
        }
    };
    // Off and the public relays are saved as they are chosen; a custom relay once its
    // address is applied.
    let (weak, address_row) = (Rc::downgrade(shell), relay_address.downgrade());
    relay_mode.connect_selected_notify(move |mode| {
        if let Some(address) = address_row.upgrade() {
            address.set_visible(mode.selected() == 2);
        }
        let choice = match mode.selected() {
            0 => IrohRelay::Off,
            1 => IrohRelay::Public,
            _ => return,
        };
        if let Some(shell) = weak.upgrade() {
            save(&shell, choice);
        }
    });
    let weak = Rc::downgrade(shell);
    relay_address.connect_apply(move |address| {
        if let Some(shell) = weak.upgrade() {
            let url = address.text().trim().into();
            save(&shell, IrohRelay::Custom { url });
        }
    });

    // Other preference updates should leave the relay form's draft alone.
    let shown_relay = RefCell::new(None);
    let refresh_state = Rc::clone(&state);
    shell
        .settings
        .refresh_while_mapped(&navigation, move |settings: &Settings| {
            refresh_state.refresh(settings);
            let relay = refresh_state.shell.products.settings.iroh_relay();
            if shown_relay.borrow().as_ref() != Some(&relay) {
                let (mode, label) = match &relay {
                    IrohRelay::Off => (0, tr("Off")),
                    IrohRelay::Public => (1, tr("Public relays")),
                    IrohRelay::Custom { .. } => (2, tr("Custom URL")),
                };
                relay_mode.set_selected(mode);
                relay_address.set_text(relay.custom_url().unwrap_or_default());
                refresh_state.item("iroh_relay").show(&label);
                shown_relay.replace(Some(relay));
            }
        });
    navigation.upcast()
}

impl Integrations {
    fn item_id(&self, row: &gtk::ListBoxRow) -> Option<String> {
        self.items
            .borrow()
            .iter()
            .chain(self.servers.borrow().iter().map(|server| &server.item))
            .find(|item| &item.row == row)
            .map(|item| item.id.clone())
    }

    /// One entry per scrobbler a plugin adds, in the list before Add server.
    fn sync_plugin_scrobblers(&self) {
        let rows = self.shell.products.plugins.scrobbler_rows();
        let mut items = self.plugin_scrobblers.borrow_mut();
        items.retain(|item| {
            let stays = rows.iter().any(|row| row.id == item.id);
            if !stays {
                self.lists[0].remove(&item.row);
            }
            stays
        });
        for row in rows {
            if !items.iter().any(|item| item.id == row.id) {
                let item = ListItem::new(&row.id, &row.name);
                // It leads to another page, wide or narrow.
                item.chevron.set_visible(true);
                self.lists[0].insert(&item.row, self.add_server_row.index());
                items.push(item);
            }
            let item = items
                .iter()
                .find(|item| item.id == row.id)
                .expect("plugin entry");
            item.show(&row.status);
        }
    }

    fn open(&self, row: &gtk::ListBoxRow) {
        // A plugin's scrobbler has its settings and its switch on the plugin's own page.
        let plugin = self
            .plugin_scrobblers
            .borrow()
            .iter()
            .find(|item| &item.row == row)
            .map(|item| item.id.clone());
        if let Some(plugin) = plugin {
            self.shell.preferences.plugin.replace(Some(plugin));
            super::present_preferences_dialog_with_page(
                &self.shell,
                super::PreferencesPageKind::Plugins,
                false,
                false,
            );
            return;
        }
        if let Some(id) = self.item_id(row) {
            self.open_id(&id);
        }
    }

    /// Opens the integration another surface asked for, such as the relay from Rooms.
    fn open_requested(&self) {
        if let Some(id) = self.shell.preferences.integration.take() {
            self.open_id(&id);
            self.show_selection();
        }
    }

    fn open_id(&self, id: &str) {
        self.details.set_visible_child_name(id);
        if self.narrow.get() == Some(true)
            && let Some(navigation) = self.navigation.upgrade()
        {
            navigation.push(&self.detail_page);
            self.controls.set_nested_page_visible(true);
        }
    }

    /// The list marks the open page on wide windows, and the narrow page takes its title.
    fn show_selection(&self) {
        let Some(child) = self.details.visible_child() else {
            return;
        };
        self.detail_page
            .set_title(&self.details.page(&child).title().unwrap_or_default());
        let Some(id) = self.details.visible_child_name() else {
            return;
        };
        let items = self.items.borrow();
        let servers = self.servers.borrow();
        let row = items
            .iter()
            .chain(servers.iter().map(|server| &server.item))
            .find(|item| item.id == id.as_str())
            .map(|item| item.row.clone());
        for list in &self.lists {
            match &row {
                Some(row)
                    if self.narrow.get() != Some(true)
                        && row
                            .parent()
                            .is_some_and(|parent| &parent == list.upcast_ref::<gtk::Widget>()) =>
                {
                    list.select_row(Some(row))
                }
                _ => list.unselect_all(),
            }
        }
    }

    fn set_narrow(&self, narrow: bool) {
        if self.narrow.replace(Some(narrow)) == Some(narrow) {
            return;
        }
        let details = self.details.clone().upcast::<gtk::Widget>();
        if narrow {
            if details.parent().is_some() {
                self.split.remove(&details);
            }
            self.detail_page.set_child(Some(&details));
        } else {
            if let Some(navigation) = self.navigation.upgrade() {
                while navigation.pop() {}
            }
            self.controls.set_nested_page_visible(false);
            if self.detail_page.child().is_some() {
                self.detail_page.set_child(None::<&gtk::Widget>);
                self.split.append(&details);
            }
        }
        self.separator.set_visible(!narrow);
        if narrow {
            self.sections.remove_css_class("side");
        } else {
            self.sections.add_css_class("side");
        }
        let margin = if narrow { 0 } else { 8 };
        self.details.set_margin_start(margin);
        self.details.set_margin_end(margin);
        self.list_scroller.set_hexpand(narrow);
        self.list_scroller
            .set_width_request(if narrow { -1 } else { LIST_WIDTH });
        // Beside the open page a row is tinted as the open one; alone, it points at its page.
        for list in &self.lists {
            list.set_selection_mode(if narrow {
                gtk::SelectionMode::None
            } else {
                gtk::SelectionMode::Single
            });
        }
        for item in self.items.borrow().iter() {
            item.chevron.set_visible(narrow);
        }
        for server in self.servers.borrow().iter() {
            server.item.chevron.set_visible(narrow);
        }
        self.show_selection();
    }

    fn item(&self, id: &str) -> std::cell::Ref<'_, ListItem> {
        std::cell::Ref::map(self.items.borrow(), |items| {
            items
                .iter()
                .find(|item| item.id == id)
                .expect("integration")
        })
    }

    /// Every row's status and every page that depends on saved state.
    fn refresh(self: &Rc<Self>, settings: &Settings) {
        let preferences = self.shell.products.scrobbling.preferences();
        let accounts = [
            (
                preferences.lastfm.connected,
                preferences.lastfm.saved,
                preferences.lastfm.username.as_str(),
            ),
            (
                preferences.listenbrainz.connected,
                preferences.listenbrainz.saved,
                preferences.listenbrainz.username.as_str(),
            ),
            (
                preferences.librefm.connected,
                preferences.librefm.saved,
                preferences.librefm.username.as_str(),
            ),
        ];
        for ((id, account, disconnect), (connected, saved, username)) in
            self.accounts.iter().zip(accounts)
        {
            account.show(connected, &connection_subtitle(connected, username));
            disconnect.set_visible(saved);
            self.item(id).show(&account_status(connected, username));
        }
        self.sync_servers(&preferences);

        let metadata = settings.application.external_metadata_enabled;
        self.item("metadata").show(&if metadata {
            tr("Covers, artist images, tags")
        } else {
            tr("Off")
        });
        let lyrics = &settings.lyrics.preferences;
        let rows = self.shell.products.plugins.lyrics_provider_rows();
        let providers = lyrics
            .external_lyrics_providers
            .iter()
            .filter_map(|provider| rows.iter().find(|row| &row.id == provider))
            .map(|row| row.title.clone())
            .collect::<Vec<_>>();
        self.item("lyrics")
            .show(&if lyrics.external_lyrics_enabled {
                providers.join(", ")
            } else {
                tr("Off")
            });
        let presence = settings.rich_presence.enabled;
        self.item("discord").show(&if presence {
            tr("Rich Presence on")
        } else {
            tr("Off")
        });
        let links = &settings.application.external_site_links;
        let services = [
            (links.lastfm, "Last.fm".to_owned()),
            (links.musicbrainz, "MusicBrainz".to_owned()),
            (links.server, tr("Server")),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect::<Vec<_>>();
        self.item("links").show(&if links.enabled {
            services.join(", ")
        } else {
            tr("Off")
        });
        let files = &settings.now_playing_files;
        self.item("now_playing_files")
            .show(&match (files.enabled, files.folder.is_empty()) {
                (false, _) => tr("Off"),
                (true, true) => tr("Choose a folder"),
                (true, false) => files.folder.clone(),
            });
        self.sync_folders();
    }

    /// One page per added server, in the list before Add server.
    fn sync_servers(self: &Rc<Self>, preferences: &ScrobblingPreferences) {
        self.sync_plugin_scrobblers();
        let gone = {
            let mut servers = self.servers.borrow_mut();
            let (kept, gone): (Vec<_>, Vec<_>) = servers.drain(..).partition(|server| {
                preferences
                    .servers
                    .iter()
                    .any(|candidate| candidate.id == server.id)
            });
            *servers = kept;
            gone
        };
        for server in gone {
            if self.details.visible_child_name().as_deref() == Some(server.id.as_str()) {
                self.details.set_visible_child_name("lastfm");
            }
            self.lists[0].remove(&server.item.row);
            self.details.remove(&server.page);
        }
        for server in &preferences.servers {
            if !self
                .servers
                .borrow()
                .iter()
                .any(|item| item.id == server.id)
            {
                let item = self.add_server_page(server);
                self.servers.borrow_mut().push(item);
            }
            let servers = self.servers.borrow();
            let item = servers
                .iter()
                .find(|item| item.id == server.id)
                .expect("server page");
            let protocol = protocol_title(server.protocol);
            item.account.show(
                server.connected,
                &format!(
                    "{} · {protocol}",
                    connection_subtitle(server.connected, &server.username)
                ),
            );
            // An Audioscrobbler server signs in again with its username and password once its
            // session stops working.
            let audioscrobbler = server.protocol == ScrobblingProtocol::Audioscrobbler;
            if audioscrobbler {
                item.account.action.set_label(&tr("Sign in again"));
            }
            item.account
                .action
                .set_visible(!audioscrobbler || !server.connected);
            for row in &item.sign_in {
                row.set_visible(audioscrobbler && !server.connected);
            }
            item.item.show(&format!(
                "{} · {protocol}",
                account_status(server.connected, &server.username)
            ));
            item.url.set_subtitle(&server.url);
            item.enabled.set_active(server.enabled);
            item.now_playing.set_active(server.now_playing_enabled);
        }
    }

    fn add_server_page(self: &Rc<Self>, server: &ScrobblingServerPreferences) -> ServerItem {
        let resource = "preferences/scrobbling_server.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            server_page: adw::PreferencesPage,
            server_account: adw::ActionRow,
            server_connect: gtk::Button,
            server_protocol: gtk::Label,
            server_url: adw::ActionRow,
            server_token: adw::PasswordEntryRow,
            server_username: adw::EntryRow,
            server_password: adw::PasswordEntryRow,
            server_enabled: adw::SwitchRow,
            server_now_playing: adw::SwitchRow,
            server_remove: adw::ButtonRow,
        });
        server_page.set_title(&server.name);
        let account = Account {
            row: server_account,
            action: server_connect,
        };
        server_protocol.set_label(&protocol_title(server.protocol));
        let listenbrainz = server.protocol == ScrobblingProtocol::ListenBrainz;
        server_token.set_visible(listenbrainz);
        server_username.set_text(&server.username);
        let item = ListItem::new(&server.id, &server.name);
        item.chevron.set_visible(self.narrow.get() == Some(true));
        let position = self.add_server_row.index();
        self.lists[0].insert(&item.row, position);
        self.details
            .add_titled(&server_page, Some(&server.id), &server.name);

        let id = server.id.clone();
        for (row, field) in [
            (
                &server_enabled,
                (|server: &mut ScrobblingServerPreferences| &mut server.enabled)
                    as fn(&mut ScrobblingServerPreferences) -> &mut bool,
            ),
            (&server_now_playing, |server| {
                &mut server.now_playing_enabled
            }),
        ] {
            let shell = Rc::clone(&self.shell);
            let id = id.clone();
            row.connect_active_notify(move |row| {
                shell.update_scrobbling_settings("scrobbling server setting", |preferences| {
                    preferences
                        .servers
                        .iter_mut()
                        .find(|server| server.id == id)
                        .is_some_and(|server| replace_if_changed(field(server), row.is_active()))
                });
            });
        }
        let connect: Rc<dyn Fn()> = {
            let weak = Rc::downgrade(self);
            let account = account.clone();
            let rows = (
                server_token.downgrade(),
                server_username.downgrade(),
                server_password.downgrade(),
            );
            let id = id.clone();
            Rc::new(move || {
                let (Some(state), Some(token), Some(username), Some(password)) = (
                    weak.upgrade(),
                    rows.0.upgrade(),
                    rows.1.upgrade(),
                    rows.2.upgrade(),
                ) else {
                    return;
                };
                let (username, secret) = if listenbrainz {
                    (String::new(), token.text())
                } else {
                    (username.text().trim().to_string(), password.text())
                };
                state.sign_in_server(
                    &account,
                    id.clone(),
                    username,
                    secret.to_string(),
                    &password,
                );
            })
        };
        let account_connect = Rc::clone(&connect);
        account.action.connect_clicked(move |_| account_connect());
        let apply_connect = Rc::clone(&connect);
        server_token.connect_apply(move |_| apply_connect());
        server_password.connect_entry_activated(move |_| connect());
        let weak = Rc::downgrade(self);
        server_remove.connect_activated(move |row| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            row.set_sensitive(false);
            let id = id.clone();
            let row = row.downgrade();
            gtk::glib::spawn_future_local(async move {
                match state.shell.products.scrobbling.remove_server(id).await {
                    Ok(preferences) => state.sync_servers(&preferences),
                    Err(error) => {
                        state
                            .shell
                            .control_feedback
                            .show_feedback_toast(error.to_string());
                        if let Some(row) = row.upgrade() {
                            row.set_sensitive(true);
                        }
                    }
                }
            });
        });
        ServerItem {
            id: server.id.clone(),
            item,
            page: server_page,
            account,
            url: server_url,
            sign_in: [server_username, server_password.upcast()],
            enabled: server_enabled,
            now_playing: server_now_playing,
        }
    }

    /// The account opens its sign-in page in the browser and waits for it.
    fn connect_browser(
        self: &Rc<Self>,
        account: &Account,
        request: ScrobblingConnection,
        opening: String,
    ) {
        account.action.set_sensitive(false);
        account.set_status(&opening);
        let state = Rc::clone(self);
        let account = account.clone();
        gtk::glib::spawn_future_local(async move {
            let result = connect_scrobbling(&state.shell, request).await;
            account.action.set_sensitive(true);
            match result {
                Ok(username) => account.show(true, &connection_subtitle(true, &username)),
                Err(error) => account.set_status(&error),
            }
            let settings = state.shell.settings.current.borrow().clone();
            state.refresh(&settings);
        });
    }

    fn connect_listenbrainz(self: &Rc<Self>, account: &Account, token: String) {
        account.action.set_sensitive(false);
        account.set_status(&tr("Checking the user token..."));
        let state = Rc::clone(self);
        let account = account.clone();
        gtk::glib::spawn_future_local(async move {
            let result = state
                .shell
                .products
                .scrobbling
                .connect_listenbrainz(token)
                .await;
            account.action.set_sensitive(true);
            if let Err(error) = result {
                account.set_status(&error.to_string());
                return;
            }
            let settings = state.shell.settings.current.borrow().clone();
            state.refresh(&settings);
        });
    }

    /// Forgets the account; `forgotten` runs once it is gone.
    fn disconnect(
        self: &Rc<Self>,
        row: &adw::ButtonRow,
        account: ScrobblingAccount,
        forgotten: impl FnOnce() + 'static,
    ) {
        row.set_sensitive(false);
        let state = Rc::clone(self);
        let row = row.downgrade();
        gtk::glib::spawn_future_local(async move {
            let result = state.shell.products.scrobbling.disconnect(account).await;
            if let Some(row) = row.upgrade() {
                row.set_sensitive(true);
            }
            match result {
                Ok(_) => forgotten(),
                Err(error) => state
                    .shell
                    .control_feedback
                    .show_feedback_toast(error.to_string()),
            }
            let settings = state.shell.settings.current.borrow().clone();
            state.refresh(&settings);
        });
    }

    /// Signs in to an added server again; the password row is emptied once it is used.
    fn sign_in_server(
        self: &Rc<Self>,
        account: &Account,
        id: String,
        username: String,
        secret: String,
        password: &adw::PasswordEntryRow,
    ) {
        account.action.set_sensitive(false);
        account.set_status(&tr("Signing in..."));
        let state = Rc::clone(self);
        let account = account.clone();
        let password = password.downgrade();
        gtk::glib::spawn_future_local(async move {
            let result = state
                .shell
                .products
                .scrobbling
                .sign_in_server(id, username, secret)
                .await;
            account.action.set_sensitive(true);
            if let Some(password) = password.upgrade() {
                password.set_text("");
            }
            match result {
                Ok(preferences) => state.sync_servers(&preferences),
                Err(error) => account.set_status(&error.to_string()),
            }
        });
    }

    /// The remote folder connections of each kind, before its Add row.
    fn sync_folders(self: &Rc<Self>) {
        let connections = self.shell.products.source.file_integrations();
        let kinds = connections.iter().map(folder_kind_id).collect::<Vec<_>>();
        self.folders.borrow_mut().retain(|(id, kind, row)| {
            let keep = (connections.iter().zip(&kinds))
                .any(|(connection, of)| &connection.id == id && of.as_ref() == Some(kind));
            if !keep && let Some(group) = self.folder_group(kind) {
                group.remove(row);
            }
            keep
        });
        self.sync_drives(&connections);
        let drives = (self.drives.borrow().iter())
            .map(|drive| drive_folders_id(&drive.plugin))
            .collect::<Vec<_>>();
        for kind in ["webdav".to_owned(), "smb".to_owned()]
            .into_iter()
            .chain(drives)
        {
            let Some((group, add)) = self.folder_group(&kind).zip(self.folder_add(&kind)) else {
                continue;
            };
            let ours = (connections.iter().zip(&kinds))
                .filter(|(_, of)| of.as_ref() == Some(&kind))
                .map(|(connection, _)| connection)
                .collect::<Vec<_>>();
            self.item(&kind)
                .show(&localization::folder_count_text(ours.len() as u64));
            for connection in ours {
                if let Some((_, _, row)) = self
                    .folders
                    .borrow()
                    .iter()
                    .find(|(id, _, _)| id == &connection.id)
                {
                    if row.title() != connection.name {
                        row.set_title(&connection.name);
                    }
                    continue;
                }
                let resource = "preferences/source/file_integration.ui";
                let builder = crate::ui_resource::builder(resource);
                let row: adw::ActionRow =
                    crate::ui_resource::object(&builder, resource, "connection");
                row.set_title(&connection.name);
                let weak = Rc::downgrade(self);
                let id = connection.id.clone();
                row.connect_activated(move |row| {
                    let Some(state) = weak.upgrade() else {
                        return;
                    };
                    let shell = &state.shell;
                    match shell.products.source.editable(id.clone()) {
                        Ok(Some(saved)) => {
                            let refresh = Rc::downgrade(&state);
                            super::source::login::present_saved_integration(
                                shell,
                                row,
                                saved,
                                Rc::new(move || {
                                    if let Some(state) = refresh.upgrade() {
                                        state.sync_folders();
                                    }
                                }),
                            )
                        }
                        Ok(None) => {}
                        Err(error) => shell
                            .control_feedback
                            .show_feedback_toast(error.to_string()),
                    }
                });
                group.remove(&add);
                group.add(&row);
                group.add(&add);
                self.folders
                    .borrow_mut()
                    .push((connection.id.clone(), kind.clone(), row));
            }
        }
    }

    fn folder_group(&self, kind: &str) -> Option<adw::PreferencesGroup> {
        match kind {
            "webdav" => Some(self.folder_groups[0].0.clone()),
            "smb" => Some(self.folder_groups[1].0.clone()),
            _ => (self.drives.borrow().iter())
                .find(|drive| drive_folders_id(&drive.plugin) == kind)
                .map(|drive| drive.group.clone()),
        }
    }

    fn folder_add(&self, kind: &str) -> Option<adw::ActionRow> {
        match kind {
            "webdav" => Some(self.folder_groups[0].1.clone()),
            "smb" => Some(self.folder_groups[1].1.clone()),
            _ => (self.drives.borrow().iter())
                .find(|drive| drive_folders_id(&drive.plugin) == kind)
                .map(|drive| drive.add.clone()),
        }
    }

    /// One entry per drive after WebDAV and SMB: the drives plugins add, then the plugins of
    /// saved drive connections that no plugin adds now, by their id.
    fn sync_drives(self: &Rc<Self>, connections: &[rufin_core::source::FileIntegration]) {
        let installed = self.shell.products.plugins.drive_rows();
        let mut shown = (installed.iter())
            .map(|drive| (drive.id.clone(), Some(drive)))
            .collect::<Vec<_>>();
        for plugin in (connections.iter())
            .filter(|connection| connection.kind == "plugin")
            .filter_map(|connection| connection.plugin.clone())
        {
            if !shown.iter().any(|(id, _)| id == &plugin) {
                shown.push((plugin, None));
            }
        }
        let gone = {
            let mut drives = self.drives.borrow_mut();
            let (kept, gone): (Vec<_>, Vec<_>) = drives
                .drain(..)
                .partition(|drive| shown.iter().any(|(id, _)| id == &drive.plugin));
            *drives = kept;
            gone
        };
        for drive in gone {
            let id = drive_folders_id(&drive.plugin);
            if self.details.visible_child_name().as_deref() == Some(id.as_str()) {
                self.details.set_visible_child_name("webdav");
            }
            self.details.remove(&drive.page);
            self.items.borrow_mut().retain(|item| {
                let stays = item.id != id;
                if !stays {
                    self.lists[3].remove(&item.row);
                }
                stays
            });
        }
        for (position, (plugin, row)) in shown.into_iter().enumerate() {
            let id = drive_folders_id(&plugin);
            if !self
                .drives
                .borrow()
                .iter()
                .any(|drive| drive.plugin == plugin)
            {
                let drive = self.add_drive_page(&plugin);
                self.drives.borrow_mut().push(drive);
            }
            let title = row.map_or(plugin.as_str(), |row| row.title.as_str());
            let (entry, name) = {
                let item = self.item(&id);
                (item.row.clone(), item.name.clone())
            };
            name.set_label(title);
            let (page, group, add) = (self.drives.borrow().iter())
                .find(|drive| drive.plugin == plugin)
                .map(|drive| (drive.page.clone(), drive.group.clone(), drive.add.clone()))
                .expect("drive page");
            page.set_title(title);
            self.details.page(&page).set_title(title);
            group.set_description(Some(&tr_with(
                "Remote folders on {name}",
                &[("name", title)],
            )));
            add.set_title(&tr_with("Add {name} folder", &[("name", title)]));
            // Only an installed plugin makes new connections to its drive.
            add.set_visible(row.is_some());
            // After WebDAV and SMB, in this order.
            let at = position as i32 + 2;
            if entry.index() != at {
                self.lists[3].remove(&entry);
                self.lists[3].insert(&entry, at);
            }
        }
        self.show_selection();
    }

    fn add_drive_page(self: &Rc<Self>, plugin: &str) -> DriveFolders {
        let resource = "preferences/drive_folders.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            page: adw::PreferencesPage,
            group: adw::PreferencesGroup,
            add: adw::ActionRow,
        });
        let id = drive_folders_id(plugin);
        let item = ListItem::new(&id, plugin);
        item.chevron.set_visible(self.narrow.get() == Some(true));
        self.lists[3].append(&item.row);
        self.items.borrow_mut().push(item);
        self.details.add_titled(&page, Some(&id), plugin);
        let (weak, id) = (Rc::downgrade(self), plugin.to_owned());
        add.connect_activated(move |row| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            let Some(drive) = (state.shell.products.plugins.drive_rows().into_iter())
                .find(|drive| drive.id == id)
            else {
                return;
            };
            state.add_folder(row, &IntegrationKind::Drive(drive));
        });
        DriveFolders {
            plugin: plugin.to_owned(),
            page,
            group,
            add,
        }
    }

    /// A new connection of `kind`, listed once it is saved.
    fn add_folder(self: &Rc<Self>, row: &adw::ActionRow, kind: &IntegrationKind) {
        let refresh = Rc::downgrade(self);
        super::source::login::present_new_integration(
            &self.shell,
            row,
            kind,
            Rc::new(move |_| {
                if let Some(state) = refresh.upgrade() {
                    state.sync_folders();
                }
            }),
        );
    }
}

fn protocol_title(protocol: ScrobblingProtocol) -> String {
    match protocol {
        ScrobblingProtocol::ListenBrainz => tr("ListenBrainz API"),
        ScrobblingProtocol::Audioscrobbler => tr("Audioscrobbler API"),
    }
}

pub(super) fn account_status(connected: bool, username: &str) -> String {
    match (connected, username.trim()) {
        (false, _) => tr("Not connected"),
        (true, "") => tr("Connected"),
        (true, username) => username.to_owned(),
    }
}

pub fn connection_subtitle(connected: bool, username: &str) -> String {
    match (connected, username.trim()) {
        (false, _) => tr("Not connected"),
        (true, "") => tr("Connected"),
        (true, username) => tr_with("Connected as {username}", &[("username", username)]),
    }
}

fn replace_if_changed(current: &mut bool, next: bool) -> bool {
    if *current == next {
        return false;
    }
    *current = next;
    true
}

const RELAY_PUBLIC_URL: &str = "https://docs.iroh.computer/iroh-services/relays/public";
const RELAY_PRIVACY_URL: &str = "https://iroh.computer/legal";
const RELAY_HOST_URL: &str = "https://docs.iroh.computer/iroh-services/relays/self-hosted";

fn bind_switch(
    row: &adw::SwitchRow,
    shell: &Rc<Shell>,
    warning_action: &'static str,
    field: fn(&mut ScrobblingPreferences) -> &mut bool,
    initial: &ScrobblingPreferences,
) {
    row.set_active(*field(&mut initial.clone()));
    let shell = Rc::clone(shell);
    row.connect_active_notify(move |row| {
        shell.update_scrobbling_settings(warning_action, |preferences| {
            replace_if_changed(field(preferences), row.is_active())
        });
    });
}

fn bind_scrobbling(
    state: &Rc<Integrations>,
    builder: &gtk::Builder,
    drafts: &ScrobblingCredentialDrafts,
    lastfm: &Account,
    listenbrainz: &Account,
    librefm: &Account,
) {
    let resource = "preferences/integrations.ui";
    crate::objects!(builder, resource, {
        lastfm_enabled: adw::SwitchRow,
        lastfm_now_playing: adw::SwitchRow,
        lastfm_api_key: adw::PasswordEntryRow,
        lastfm_api_secret: adw::PasswordEntryRow,
        lastfm_api_link: adw::ActionRow,
        listenbrainz_token: adw::PasswordEntryRow,
        listenbrainz_token_link: adw::ActionRow,
        listenbrainz_enabled: adw::SwitchRow,
        listenbrainz_now_playing: adw::SwitchRow,
        librefm_enabled: adw::SwitchRow,
        librefm_now_playing: adw::SwitchRow,
        lastfm_disconnect: adw::ButtonRow,
        listenbrainz_disconnect: adw::ButtonRow,
        librefm_disconnect: adw::ButtonRow,
    });
    let shell = &state.shell;
    let preferences = shell.products.scrobbling.preferences();
    bind_switch(
        &lastfm_enabled,
        shell,
        "Last.fm scrobbling setting",
        |p| &mut p.lastfm.enabled,
        &preferences,
    );
    bind_switch(
        &lastfm_now_playing,
        shell,
        "Last.fm now playing setting",
        |p| &mut p.lastfm.now_playing_enabled,
        &preferences,
    );
    bind_switch(
        &listenbrainz_enabled,
        shell,
        "ListenBrainz scrobbling setting",
        |p| &mut p.listenbrainz.enabled,
        &preferences,
    );
    bind_switch(
        &listenbrainz_now_playing,
        shell,
        "ListenBrainz now playing setting",
        |p| &mut p.listenbrainz.now_playing_enabled,
        &preferences,
    );
    bind_switch(
        &librefm_enabled,
        shell,
        "Libre.fm scrobbling setting",
        |p| &mut p.librefm.enabled,
        &preferences,
    );
    bind_switch(
        &librefm_now_playing,
        shell,
        "Libre.fm now playing setting",
        |p| &mut p.librefm.now_playing_enabled,
        &preferences,
    );
    super::open_link(&lastfm_api_link, shell, LASTFM_API_CREATE_URL);
    super::open_link(&listenbrainz_token_link, shell, LISTENBRAINZ_TOKEN_URL);

    // Typed keys survive the page being built again until they are saved.
    lastfm_api_key.set_text(&drafts.borrow().lastfm.api_key);
    let key_drafts = drafts.clone();
    lastfm_api_key.connect_text_notify(move |row| {
        key_drafts.borrow_mut().lastfm.api_key = row.text().to_string();
    });
    let key_shell = Rc::clone(shell);
    lastfm_api_key.connect_apply(move |row| {
        key_shell.save_scrobbling_credential(
            "Last.fm API key setting",
            rufin_core::scrobbling::ScrobblingCredentialEdit::LastFm {
                api_key: Some(row.text().trim().to_string()),
                api_secret: None,
            },
        );
    });
    lastfm_api_secret.set_text(&drafts.borrow().lastfm.api_secret);
    let secret_drafts = drafts.clone();
    lastfm_api_secret.connect_text_notify(move |row| {
        secret_drafts.borrow_mut().lastfm.api_secret = row.text().to_string();
    });
    let secret_shell = Rc::clone(shell);
    lastfm_api_secret.connect_apply(move |row| {
        secret_shell.save_scrobbling_credential(
            "Last.fm shared secret setting",
            rufin_core::scrobbling::ScrobblingCredentialEdit::LastFm {
                api_key: None,
                api_secret: Some(row.text().trim().to_string()),
            },
        );
    });
    listenbrainz_token.set_text(&drafts.borrow().listenbrainz.user_token);
    let token_drafts = drafts.clone();
    listenbrainz_token.connect_text_notify(move |row| {
        token_drafts.borrow_mut().listenbrainz.user_token = row.text().to_string();
    });

    let weak = Rc::downgrade(state);
    let (key, secret) = (lastfm_api_key.downgrade(), lastfm_api_secret.downgrade());
    let account = lastfm.clone();
    lastfm.action.connect_clicked(move |_| {
        let (Some(state), Some(key), Some(secret)) =
            (weak.upgrade(), key.upgrade(), secret.upgrade())
        else {
            return;
        };
        state.connect_browser(
            &account,
            ScrobblingConnection::LastFm {
                api_key: key.text().trim().to_string(),
                api_secret: secret.text().trim().to_string(),
            },
            tr("Opening Last.fm authorization..."),
        );
    });
    let weak = Rc::downgrade(state);
    let account = librefm.clone();
    librefm.action.connect_clicked(move |_| {
        if let Some(state) = weak.upgrade() {
            state.connect_browser(
                &account,
                ScrobblingConnection::LibreFm,
                tr("Opening Libre.fm authorization..."),
            );
        }
    });
    let weak = Rc::downgrade(state);
    let token = listenbrainz_token.downgrade();
    let account = listenbrainz.clone();
    listenbrainz.action.connect_clicked(move |_| {
        let (Some(state), Some(token)) = (weak.upgrade(), token.upgrade()) else {
            return;
        };
        let token = token.text().trim().to_string();
        if token.is_empty() {
            account.set_status(&tr("Enter your user token first"));
            return;
        }
        state.connect_listenbrainz(&account, token);
    });

    for (row, account) in [
        (&lastfm_disconnect, ScrobblingAccount::LastFm),
        (&librefm_disconnect, ScrobblingAccount::LibreFm),
    ] {
        let weak = Rc::downgrade(state);
        row.connect_activated(move |row| {
            if let Some(state) = weak.upgrade() {
                state.disconnect(row, account, || {});
            }
        });
    }
    // The token is the account: it goes with it.
    let weak = Rc::downgrade(state);
    let (token, token_drafts) = (listenbrainz_token.downgrade(), drafts.clone());
    listenbrainz_disconnect.connect_activated(move |row| {
        let Some(state) = weak.upgrade() else {
            return;
        };
        let (token, token_drafts) = (token.clone(), token_drafts.clone());
        state.disconnect(row, ScrobblingAccount::ListenBrainz, move || {
            token_drafts.borrow_mut().listenbrainz.user_token.clear();
            if let Some(token) = token.upgrade() {
                token.set_text("");
            }
        });
    });

    // Saved keys arrive after the page shows; typed ones stay.
    let owner = shell.products.scrobbling.clone();
    let rows = [
        (lastfm_api_key.downgrade(), lastfm_api_key.text()),
        (lastfm_api_secret.downgrade(), lastfm_api_secret.text()),
        (listenbrainz_token.downgrade(), listenbrainz_token.text()),
    ];
    let weak = Rc::downgrade(state);
    gtk::glib::spawn_future_local(async move {
        let Ok(loaded) = owner.load_preferences().await else {
            return;
        };
        let values = [
            loaded.lastfm.api_key,
            loaded.lastfm.api_secret,
            loaded.listenbrainz.user_token,
        ];
        for ((row, initial), value) in rows.into_iter().zip(values) {
            if let Some(row) = row.upgrade()
                && row.text() == initial
            {
                row.set_text(&value);
            }
        }
        if let Some(state) = weak.upgrade() {
            let settings = state.shell.settings.current.borrow().clone();
            state.refresh(&settings);
        }
    });
}

fn bind_add_server(state: &Rc<Integrations>, builder: &gtk::Builder) {
    let resource = "preferences/integrations.ui";
    crate::objects!(builder, resource, {
        add_protocol_group: adw::PreferencesGroup,
        add_protocol: adw::ToggleGroup,
        add_name: adw::EntryRow,
        add_url: adw::EntryRow,
        add_token: adw::PasswordEntryRow,
        add_username: adw::EntryRow,
        add_password: adw::PasswordEntryRow,
        add_status: gtk::Label,
        add_connect: gtk::Button,
    });
    let show_protocol = {
        let group = add_protocol_group.downgrade();
        let rows = (
            add_token.downgrade(),
            add_username.downgrade(),
            add_password.downgrade(),
        );
        move |toggles: &adw::ToggleGroup| {
            let listenbrainz = toggles.active_name().as_deref() != Some("audioscrobbler");
            if let Some(group) = group.upgrade() {
                group.set_description(Some(&if listenbrainz {
                    tr("Koito, Maloja and other ListenBrainz servers.")
                } else {
                    tr("GNU FM, Maloja and other Last.fm-style servers. On Maloja, the password is an API key.")
                }));
            }
            if let (Some(token), Some(username), Some(password)) =
                (rows.0.upgrade(), rows.1.upgrade(), rows.2.upgrade())
            {
                token.set_visible(listenbrainz);
                username.set_visible(!listenbrainz);
                password.set_visible(!listenbrainz);
            }
        }
    };
    add_protocol.set_active_name(Some("listenbrainz"));
    show_protocol(&add_protocol);
    add_protocol.connect_active_name_notify(show_protocol);

    let weak = Rc::downgrade(state);
    let protocol_toggles = add_protocol.downgrade();
    let fields: [adw::EntryRow; 5] = [
        add_name,
        add_url,
        add_token.upcast(),
        add_username,
        add_password.upcast(),
    ];
    add_connect.connect_clicked(move |button| {
        let (Some(state), Some(protocol)) = (weak.upgrade(), protocol_toggles.upgrade()) else {
            return;
        };
        let protocol = if protocol.active_name().as_deref() == Some("audioscrobbler") {
            ScrobblingProtocol::Audioscrobbler
        } else {
            ScrobblingProtocol::ListenBrainz
        };
        let [name, url, token, username, password] = &fields;
        let listenbrainz = protocol == ScrobblingProtocol::ListenBrainz;
        let request = ScrobblingServerRequest {
            name: name.text().trim().to_string(),
            protocol,
            url: url.text().trim().to_string(),
            username: if listenbrainz {
                String::new()
            } else {
                username.text().trim().to_string()
            },
            secret: if listenbrainz {
                token.text().trim().to_string()
            } else {
                password.text().to_string()
            },
        };
        if request.name.is_empty() || request.url.is_empty() {
            add_status.set_label(&tr("Enter a name and URL."));
            return;
        }
        button.set_sensitive(false);
        add_status.set_label(&tr("Signing in..."));
        let button = button.downgrade();
        let status = add_status.clone();
        let fields = fields.clone();
        gtk::glib::spawn_future_local(async move {
            let result = state.shell.products.scrobbling.add_server(request).await;
            if let Some(button) = button.upgrade() {
                button.set_sensitive(true);
            }
            fields[4].set_text("");
            let preferences = match result {
                Ok(preferences) => preferences,
                Err(error) => {
                    status.set_label(&error.to_string());
                    return;
                }
            };
            status.set_label("");
            for field in &fields {
                field.set_text("");
            }
            state.sync_servers(&preferences);
            if let Some(server) = preferences.servers.last() {
                state.details.set_visible_child_name(&server.id);
            }
        });
    });
}

/// Opens an account's sign-in in the browser and waits for it to finish.
async fn connect_scrobbling(
    shell: &Rc<Shell>,
    request: ScrobblingConnection,
) -> Result<String, String> {
    let events = shell.products.scrobbling.connect(request);
    while let Ok(event) = events.next().await {
        match event {
            ScrobblingConnectionEvent::OpenUrl { url, opened } => {
                let launcher = gtk::UriLauncher::new(&url);
                match launcher.launch_future(Some(&shell.chrome.window)).await {
                    Ok(()) => opened.complete(None).await,
                    Err(error) => {
                        let error = tr_with(
                            "Couldn't open the sign-in page: {error}",
                            &[("error", &error.to_string())],
                        );
                        opened.complete(Some(error.clone())).await;
                        return Err(error);
                    }
                }
            }
            ScrobblingConnectionEvent::Connected { username } => return Ok(username),
            ScrobblingConnectionEvent::TimedOut => break,
            ScrobblingConnectionEvent::Failed(error) => return Err(error),
        }
    }
    Err(tr("Couldn't connect"))
}

/// A provider order: the rows core lists for it, Rufin's own then the ones plugins that are on
/// add, the shown ones first and then the hidden ones. A saved provider with no row behind it
/// has no row. The rows follow plugins while the list shows.
struct ProviderGroup {
    group: adw::PreferencesGroup,
    rows: RefCell<Vec<adw::ActionRow>>,
    plugins: Arc<PluginOwner>,
    listed: fn(&PluginOwner) -> Vec<ProviderRow>,
    /// The saved order and whether its lookups are on.
    saved: Box<dyn Fn() -> (Vec<String>, bool)>,
    write: Box<dyn Fn(Vec<String>)>,
}

impl ProviderGroup {
    fn new(
        shell: &Rc<Shell>,
        group: &adw::PreferencesGroup,
        listed: fn(&PluginOwner) -> Vec<ProviderRow>,
        saved: impl Fn(&Settings) -> (Vec<String>, bool) + 'static,
        write: impl Fn(&Rc<Shell>, Vec<String>) + 'static,
    ) -> Rc<Self> {
        let (read_shell, write_shell) = (Rc::downgrade(shell), Rc::downgrade(shell));
        let providers = Rc::new(Self {
            group: group.clone(),
            rows: RefCell::new(Vec::new()),
            plugins: shell.products.plugins.clone(),
            listed,
            saved: Box::new(move || {
                read_shell
                    .upgrade()
                    .map(|shell| saved(&shell.settings.current.borrow()))
                    .unwrap_or_default()
            }),
            write: Box::new(move |providers| {
                if let Some(shell) = write_shell.upgrade() {
                    write(&shell, providers);
                }
            }),
        });
        let (plugins, shown) = (providers.plugins.clone(), Rc::downgrade(&providers));
        follow_while_mapped(
            group,
            move || plugins.changes(),
            move |_| {
                if let Some(providers) = shown.upgrade() {
                    providers.populate();
                }
            },
        );
        providers
    }

    /// The group's Reset: the providers' defaults, then the rows again and `after`.
    fn bind_reset(
        self: &Rc<Self>,
        shell: &Rc<Shell>,
        reset: &gtk::Button,
        section: SettingsSection,
        after: impl Fn(&Rc<Shell>) + 'static,
    ) {
        let (weak_shell, providers) = (Rc::downgrade(shell), Rc::downgrade(self));
        shell
            .settings
            .bind_section_reset(&self.group, reset, section, move || {
                if let Some(providers) = providers.upgrade() {
                    providers.populate();
                }
                if let Some(shell) = weak_shell.upgrade() {
                    after(&shell);
                }
            });
    }

    /// The providers there are and the saved order of them, with whether lookups are on.
    fn read(&self) -> (Vec<ProviderRow>, ProviderList<String>, bool) {
        let listed = (self.listed)(&self.plugins);
        let all = listed.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
        let (mut shown, on) = (self.saved)();
        shown.retain(|provider| all.contains(provider));
        (listed, ProviderList { shown, all }, on)
    }

    fn populate(self: &Rc<Self>) {
        for row in self.rows.borrow_mut().drain(..) {
            self.group.remove(&row);
        }
        let (listed, list, sensitive) = self.read();
        let shown = list.shown.len();
        for (index, (item, visible)) in list.rows().into_iter().enumerate() {
            let (title, subtitle) = listed
                .iter()
                .find(|row| row.id == item)
                .map(|row| (row.title.clone(), row.subtitle.clone()))
                .unwrap_or_default();
            let edit = {
                let weak = Rc::downgrade(self);
                move |edit: &dyn Fn(ProviderList<String>) -> Vec<String>| {
                    let Some(group) = weak.upgrade() else {
                        return;
                    };
                    let (_, list, _) = group.read();
                    let next = edit(list);
                    (group.write)(next);
                    group.populate();
                }
            };
            let on_visible = {
                let (edit, item) = (edit.clone(), item.clone());
                move |visible| {
                    edit(&|list: ProviderList<String>| list.set_shown(item.clone(), visible))
                }
            };
            let on_move = {
                let (edit, item) = (edit.clone(), item.clone());
                move |delta| edit(&|list: ProviderList<String>| list.moved(item.clone(), delta))
            };
            let on_drop = {
                let (weak, item) = (Rc::downgrade(self), item.clone());
                move |source: String, after| {
                    let Some(group) = weak.upgrade() else {
                        return false;
                    };
                    if !group.read().1.all.contains(&source) {
                        return false;
                    }
                    edit(&|list: ProviderList<String>| {
                        list.dropped(source.clone(), item.clone(), after)
                    });
                    true
                }
            };
            let row = reorder_row(
                ReorderRowPresentation {
                    title,
                    subtitle,
                    icon: None,
                    visible: Some(visible),
                    visible_sensitive: true,
                    up_sensitive: visible && index > 0,
                    down_sensitive: visible && index + 1 < shown,
                    movable: visible,
                    drag_id: item,
                },
                on_visible,
                on_move,
                on_drop,
            );
            row.set_sensitive(sensitive);
            self.group.add(&row);
            self.rows.borrow_mut().push(row);
        }
    }
}

fn bind_metadata(shell: &Rc<Shell>, builder: &gtk::Builder) {
    let resource = "preferences/integrations.ui";
    crate::objects!(builder, resource, {
        external_metadata_row: adw::SwitchRow,
        cover_providers: adw::PreferencesGroup,
        cover_providers_reset: gtk::Button,
        artist_image_providers: adw::PreferencesGroup,
        artist_image_providers_reset: gtk::Button,
        fanart_key: adw::PasswordEntryRow,
        fanart_link: adw::ActionRow,
    });
    let covers = artwork_providers(
        shell,
        &cover_providers,
        PluginOwner::cover_provider_rows,
        |settings| &mut settings.cover_providers,
    );
    let artists = artwork_providers(
        shell,
        &artist_image_providers,
        PluginOwner::artist_image_provider_rows,
        |settings| &mut settings.artist_image_providers,
    );
    // Like a change, a reset asks again for the artwork still missing.
    let retry = |shell: &Rc<Shell>| shell.retry_external_artwork("artwork provider setting");
    covers.bind_reset(
        shell,
        &cover_providers_reset,
        SettingsSection::CoverProviders,
        retry,
    );
    artists.bind_reset(
        shell,
        &artist_image_providers_reset,
        SettingsSection::ArtistImageProviders,
        retry,
    );

    external_metadata_row.set_active(
        shell
            .settings
            .current
            .borrow()
            .application
            .external_metadata_enabled,
    );
    let metadata_shell = Rc::clone(shell);
    external_metadata_row.connect_active_notify(move |row| {
        metadata_shell.set_external_metadata_enabled(row.is_active());
        covers.populate();
        artists.populate();
    });

    fanart_key.set_text(&shell.settings.current.borrow().application.fanart_api_key);
    let fanart_shell = Rc::clone(shell);
    fanart_key.connect_apply(move |row| {
        if fanart_shell
            .settings
            .set_app_setting(
                "fanart.tv key setting",
                row.text().trim().to_string(),
                |settings| &mut settings.application.fanart_api_key,
            )
            .is_some()
        {
            fanart_shell.retry_external_artwork("fanart.tv key setting");
        }
    });
    super::open_link(&fanart_link, shell, FANART_KEY_URL);
}

/// An artwork provider order of the application settings. A change asks again for the artwork
/// still missing.
fn artwork_providers(
    shell: &Rc<Shell>,
    group: &adw::PreferencesGroup,
    listed: fn(&PluginOwner) -> Vec<ProviderRow>,
    field: fn(&mut ApplicationPreferences) -> &mut Vec<String>,
) -> Rc<ProviderGroup> {
    ProviderGroup::new(
        shell,
        group,
        listed,
        move |settings| {
            let mut application = settings.application.clone();
            let enabled = application.external_metadata_enabled;
            (std::mem::take(field(&mut application)), enabled)
        },
        move |shell, providers| {
            if shell
                .settings
                .set_app_setting("artwork provider setting", providers, |settings| {
                    field(&mut settings.application)
                })
                .is_some()
            {
                shell.retry_external_artwork("artwork provider setting");
            }
        },
    )
}

/// The lyrics provider order: LRCLIB and the ones plugins add.
fn lyrics_provider_group(shell: &Rc<Shell>, group: &adw::PreferencesGroup) -> Rc<ProviderGroup> {
    ProviderGroup::new(
        shell,
        group,
        PluginOwner::lyrics_provider_rows,
        |settings| {
            let lyrics = &settings.lyrics.preferences;
            (
                lyrics.external_lyrics_providers.clone(),
                lyrics.external_lyrics_enabled,
            )
        },
        |shell, providers| {
            shell
                .player_ui
                .update_lyrics_settings("lyrics provider setting", false, |settings| {
                    if settings.external_lyrics_providers == providers {
                        return false;
                    }
                    settings.external_lyrics_providers = providers;
                    true
                });
        },
    )
}

fn bind_lyrics(state: &Rc<Integrations>, builder: &gtk::Builder) {
    let resource = "preferences/integrations.ui";
    crate::objects!(builder, resource, {
        external_lyrics_row: adw::SwitchRow,
        prefer_server_row: adw::SwitchRow,
        lyrics_providers_reset: gtk::Button,
    });
    let shell = &state.shell;
    state.lyrics.bind_reset(
        shell,
        &lyrics_providers_reset,
        SettingsSection::LyricsProviders,
        |_| {},
    );
    let settings = shell.settings.current.borrow().lyrics.preferences.clone();
    external_lyrics_row.set_active(settings.external_lyrics_enabled);
    prefer_server_row.set_active(settings.prefer_server_lyrics);
    prefer_server_row.set_sensitive(settings.external_lyrics_enabled);
    let player = Rc::downgrade(&shell.player_ui);
    prefer_server_row.connect_active_notify(move |row| {
        if let Some(player) = player.upgrade() {
            player.set_lyrics_setting("lyrics search setting", false, |settings| {
                settings.prefer_server_lyrics = row.is_active()
            });
        }
    });
    let player = Rc::downgrade(&shell.player_ui);
    let prefer_server = prefer_server_row.downgrade();
    let providers = Rc::downgrade(&state.lyrics);
    external_lyrics_row.connect_active_notify(move |row| {
        if let Some(player) = player.upgrade() {
            player.set_external_lyrics_enabled(row.is_active());
        }
        if let Some(prefer_server) = prefer_server.upgrade() {
            prefer_server.set_sensitive(row.is_active());
        }
        if let Some(providers) = providers.upgrade() {
            providers.populate();
        }
    });
}

fn bind_presence(shell: &Rc<Shell>, builder: &gtk::Builder) {
    let resource = "preferences/integrations.ui";
    crate::objects!(builder, resource, {
        presence_row: adw::SwitchRow,
        display_row: adw::ComboRow,
        discord_links_row: adw::SwitchRow,
        paused_row: adw::SwitchRow,
        listening_row: adw::SwitchRow,
        external_links_row: adw::SwitchRow,
        lastfm_links_row: adw::SwitchRow,
        musicbrainz_links_row: adw::SwitchRow,
        server_links_row: adw::SwitchRow,
    });
    let settings = shell.settings.current.borrow().clone();
    presence_row.set_active(settings.rich_presence.enabled);
    let presence_shell = Rc::clone(shell);
    presence_row.connect_active_notify(move |row| {
        presence_shell.settings.set_app_setting(
            "Discord presence setting",
            row.is_active(),
            |settings| &mut settings.rich_presence.enabled,
        );
        show_discord_flatpak_help(row);
    });
    let displays = [
        (DisplayType::Application, tr("Application name")),
        (DisplayType::Track, tr("Song title")),
        (DisplayType::Artist, tr("Artist name")),
    ];
    display_row.set_model(Some(&gtk::StringList::new(
        &displays
            .iter()
            .map(|(_, title)| title.as_str())
            .collect::<Vec<_>>(),
    )));
    display_row.set_selected(
        displays
            .iter()
            .position(|(display, _)| *display == settings.rich_presence.display_type)
            .unwrap_or(0) as u32,
    );
    let display_shell = Rc::clone(shell);
    display_row.connect_selected_notify(move |row| {
        let Some((display, _)) = displays.get(row.selected() as usize) else {
            return;
        };
        display_shell
            .settings
            .set_app_setting("Discord display setting", *display, |settings| {
                &mut settings.rich_presence.display_type
            });
    });
    shell.settings.bind_switch(
        &discord_links_row,
        "Discord link setting",
        |settings| &mut settings.rich_presence.links,
        |_| {},
    );
    shell.settings.bind_switch(
        &paused_row,
        "Discord paused setting",
        |settings| &mut settings.rich_presence.show_paused,
        |_| {},
    );
    shell.settings.bind_switch(
        &listening_row,
        "Discord activity type setting",
        |settings| &mut settings.rich_presence.show_as_listening,
        |_| {},
    );

    let links = settings.application.external_site_links.clone();
    let services = [lastfm_links_row, musicbrainz_links_row, server_links_row];
    for row in &services {
        row.set_sensitive(links.enabled);
    }
    external_links_row.set_active(links.enabled);
    let links_shell = Rc::clone(shell);
    let service_rows = services.clone().map(|row| row.downgrade());
    external_links_row.connect_active_notify(move |row| {
        let enabled = row.is_active();
        for service in &service_rows {
            if let Some(service) = service.upgrade() {
                service.set_sensitive(enabled);
            }
        }
        if links_shell
            .settings
            .set_app_setting("external site links setting", enabled, |settings| {
                &mut settings.application.external_site_links.enabled
            })
            .is_some()
        {
            links_shell.replace_current_route_when_ready();
        }
    });
    let fields: [(&str, fn(&mut Settings) -> &mut bool); 3] = [
        ("Last.fm site links setting", |settings| {
            &mut settings.application.external_site_links.lastfm
        }),
        ("MusicBrainz site links setting", |settings| {
            &mut settings.application.external_site_links.musicbrainz
        }),
        ("server site links setting", |settings| {
            &mut settings.application.external_site_links.server
        }),
    ];
    for (row, (action, field)) in services.iter().zip(fields) {
        let links_shell = Rc::clone(shell);
        shell.settings.bind_switch(row, action, field, move |_| {
            links_shell.replace_current_route_when_ready()
        });
    }
}

fn bind_folders(state: &Rc<Integrations>) {
    for (index, kind) in ["webdav", "smb"].into_iter().enumerate() {
        let (_, add) = &state.folder_groups[index];
        let weak = Rc::downgrade(state);
        add.connect_activated(move |row| {
            if let Some(state) = weak.upgrade() {
                state.add_folder(row, &IntegrationKind::Files(kind));
            }
        });
    }
}
