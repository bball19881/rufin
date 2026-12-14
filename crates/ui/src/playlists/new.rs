//! Creating a playlist, with its name, owner and visibility, and creating a folder.
use adw::prelude::*;
use rufin_core::runtime::source::SourceSummary;
use std::rc::Rc;

use crate::shell::shell::Shell;
use crate::widgets::source_labels::configure_ownership_toggle;

impl Shell {
    pub(crate) fn create_playlist_and_pin(
        self: &Rc<Self>,
        name: String,
        selection: library::MemberSelection,
        source_id: Option<library::SourceId>,
        public: Option<bool>,
        folder: Option<library::PlaylistFolderKey>,
        rules: Option<sources::smart_rules::ServerSmartRules>,
    ) {
        let source = self.products.source.clone();
        let shell = Rc::downgrade(self);
        gtk::glib::spawn_future_local(async move {
            let result = rufin_core::playlists::create_playlist(
                &source,
                source_id,
                name,
                selection.into(),
                public,
                rules,
            )
            .await;
            let error = match result {
                Ok(Some(created)) => {
                    let mut error = created.settings_error;
                    if let Some(folder) = folder {
                        let result = async {
                            if let Some(key) = created.playlist_key {
                                rufin_core::playlists::add_to_playlist_folder(
                                    &source,
                                    vec![library::PlaylistFolderMember::Playlist { key }],
                                    folder,
                                )
                                .await
                                .map_err(|error| error.to_string())?;
                            }
                            Ok::<_, String>(())
                        }
                        .await;
                        if let Err(folder_error) = result {
                            error = Some(folder_error);
                        }
                    }
                    error
                }
                Ok(None) => None,
                Err(error) => Some(error.to_string()),
            };
            if let Some(shell) = shell.upgrade()
                && let Some(error) = error
            {
                shell.control_feedback.show_feedback_toast(error);
            }
        });
    }

    pub(crate) fn new_playlist_dialog(self: &Rc<Self>) {
        self.new_playlist_dialog_with(
            String::new(),
            library::MemberSelection::Keys {
                source: None,
                keys: (Vec::new())
                    .into_iter()
                    .map(library::TrackKey::from_raw)
                    .collect::<Vec<_>>()
                    .into(),
            },
        );
    }

    pub(crate) fn new_playlist_dialog_with(
        self: &Rc<Self>,
        name: String,
        selection: library::MemberSelection,
    ) {
        let folder = match self.navigation.routes.borrow().current() {
            rufin_core::route::Route::PlaylistFolder { key, smart: false } => Some(*key),
            _ => None,
        };
        self.new_playlist_dialog_in_folder(name, selection, folder);
    }

    pub(crate) fn new_playlist_dialog_in_folder(
        self: &Rc<Self>,
        name: String,
        selection: library::MemberSelection,
        folder: Option<library::PlaylistFolderKey>,
    ) {
        let configured = self.source.configured.borrow();
        let selected = configured
            .selected_source_id
            .as_ref()
            .and_then(|id| configured.sources.iter().find(|source| &source.id == id))
            .cloned();
        drop(configured);
        // A smart playlist's server picks its tracks, so one is made with none.
        let empty =
            matches!(&selection, library::MemberSelection::Keys { keys, .. } if keys.is_empty());
        let shell = Rc::downgrade(self);
        let dialog = new_playlist_dialog(
            &name,
            selected,
            empty,
            move |name, source_id, public, smart| {
                let Some(shell) = shell.upgrade() else {
                    return;
                };
                match source_id.clone().filter(|_| smart) {
                    Some(source_id) => {
                        shell.new_server_smart_playlist(name, source_id, public, folder)
                    }
                    None => shell.create_playlist_and_pin(
                        name,
                        selection.clone(),
                        source_id,
                        public,
                        folder,
                        None,
                    ),
                }
            },
        );
        self.present_selected_dialog(&dialog);
    }
}

impl Shell {
    /// Goes on to the rules of a new smart playlist on `source_id`'s server.
    fn new_server_smart_playlist(
        self: &Rc<Self>,
        name: String,
        source_id: library::SourceId,
        public: Option<bool>,
        folder: Option<library::PlaylistFolderKey>,
    ) {
        let shell = Rc::downgrade(self);
        gtk::glib::spawn_future_local(async move {
            let Some(owner) = shell.upgrade().map(|shell| shell.products.source.clone()) else {
                return;
            };
            let smart =
                rufin_core::playlists::new_server_smart_playlist(&owner, source_id.clone()).await;
            let Some(shell) = shell.upgrade() else {
                return;
            };
            match smart {
                Ok(smart) => shell.server_smart_playlist_dialog(
                    source_id,
                    name,
                    public,
                    smart,
                    crate::editors::server_smart_playlist::ServerTarget::Create { folder },
                ),
                Err(error) => shell
                    .control_feedback
                    .show_feedback_toast(error.to_string()),
            }
        });
    }

    pub(crate) fn new_playlist_folder_dialog(self: &Rc<Self>) {
        crate::menus::playlist_folders::present_new_folder_dialog(self, Vec::new(), Rc::new(|| {}));
    }
}

fn new_playlist_dialog(
    name: &str,
    selected: Option<SourceSummary>,
    empty: bool,
    create: impl Fn(String, Option<library::SourceId>, Option<bool>, bool) + 'static,
) -> adw::Dialog {
    let resource = "preferences/dialogs/playlist_name.ui";
    let builder = crate::ui_resource::builder(resource);
    crate::objects!(builder, resource, {
        new_dialog: adw::Dialog, new_entry: gtk::Entry, new_owner: gtk::ToggleButton,
        new_public_options: gtk::Box, new_public: gtk::Switch, new_create: gtk::Button,
        new_smart_options: gtk::Box, new_smart: gtk::Switch,
    });
    new_entry.set_text(name);
    // A playlist made for a source that cannot own one is a Rufin playlist, with no choice.
    let selected = selected.filter(|source| source.owns_playlists);
    if let Some(source) = selected.as_ref() {
        configure_ownership_toggle(&new_owner, source, true);
    } else {
        new_owner.set_visible(false);
        new_entry.remove_css_class("playlist-name-owner-entry");
    }
    let supports_public = selected
        .as_ref()
        .is_some_and(|source| source.supports_playlist_public);
    let supports_smart = empty
        && selected
            .as_ref()
            .is_some_and(|source| source.smart_playlists);
    new_public_options.set_visible(new_owner.is_active() && supports_public);
    new_smart_options.set_visible(new_owner.is_active() && supports_smart);
    let (options, smart_options) = (
        new_public_options.downgrade(),
        new_smart_options.downgrade(),
    );
    new_owner.connect_toggled(move |owner| {
        if let (Some(options), Some(smart_options)) = (options.upgrade(), smart_options.upgrade()) {
            options.set_visible(owner.is_active() && supports_public);
            smart_options.set_visible(owner.is_active() && supports_smart);
        }
    });
    // A smart playlist goes on to its rules before it is made.
    let button = new_create.downgrade();
    new_smart.connect_active_notify(move |smart| {
        if let Some(button) = button.upgrade() {
            button.set_label(&localization::tr(if smart.is_active() {
                localization::msgid("Next")
            } else {
                localization::msgid("Create")
            }));
        }
    });
    let dialog = new_dialog.downgrade();
    new_create.connect_clicked(move |_| {
        let name = new_entry.text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let current = new_owner.is_active();
        let source_id = selected
            .as_ref()
            .filter(|_| current)
            .map(|source| source.id.clone());
        let public = (current && supports_public).then_some(new_public.is_active());
        let smart = current && supports_smart && new_smart.is_active();
        if let Some(dialog) = dialog.upgrade() {
            dialog.close();
        }
        create(name, source_id, public, smart);
    });
    new_dialog
}
