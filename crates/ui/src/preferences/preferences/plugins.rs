//! Preferences → Plugins: the sources, the plugins Rufin has, each plugin's own page, and Get
//! Plugins. What every row says is the core's; this draws it and sends back what was pressed.
//! A plugin's own text is always drawn as plain text.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use gtk::glib;
use localization::{tr, tr_with};
use rufin_core::plugins::{
    PluginField, PluginFieldError, PluginFieldGroup, PluginFieldKind, PluginFormValue, PluginJob,
    PluginListEntry, PluginOfferRow, PluginOwner, PluginPair, PluginRow, PluginSignIn,
    PluginSignInStep, PluginSourceRow, PluginTag, PluginValue, PluginsPage, allow_plugins_text,
};

use super::PreferencesNavigationControls;
use super::reorder_row::{ReorderRowPresentation, reorder_row};
use crate::shell::shell::Shell;
use crate::widgets::scale::{install_scale_scroll_forwarding, install_sliding_value_bubble};
use crate::widgets::settings::follow_while_mapped;

struct Page {
    shell: Rc<Shell>,
    waiting: adw::PreferencesGroup,
    sources: adw::PreferencesGroup,
    /// The rows under Sources as they are listed now, the update row last.
    source_rows: RefCell<Vec<adw::ActionRow>>,
    checking: adw::Spinner,
    auto_update: adw::SwitchRow,
    plugins: gtk::ListBox,
    /// The rows under Plugins as they are listed now, each with what it opens.
    plugin_rows: RefCell<Vec<(gtk::ListBoxRow, Listed)>>,
    search: gtk::SearchEntry,
    /// A chip for each tag the listed plugins have.
    tags: adw::WrapBox,
    /// The tag whose chip is chosen: the list shows the plugins it tags.
    chosen_tag: RefCell<Option<String>>,
    /// Set while the core's values go into the controls, so they are not sent back.
    syncing: Cell<bool>,
    /// The plugin whose own page is open.
    opened: RefCell<Option<Rc<PluginView>>>,
}

/// What a row under Plugins opens: an installed plugin's page, or a plugin a source offers.
enum Listed {
    Installed(String),
    Offered(Box<PluginOfferRow>),
    Nothing,
}

pub(super) fn page(shell: &Rc<Shell>, controls: &PreferencesNavigationControls) -> gtk::Widget {
    let resource = "preferences/plugins.ui";
    let builder = crate::ui_resource::builder(resource);
    crate::objects!(builder, resource, {
        navigation: adw::NavigationView,
        waiting: adw::PreferencesGroup,
        allow: gtk::Button,
        sources: adw::PreferencesGroup,
        checking: adw::Spinner,
        check: gtk::Button,
        add_source: gtk::Button,
        auto_update: adw::SwitchRow,
        plugins: gtk::ListBox,
        search: gtk::SearchEntry,
        tags: adw::WrapBox,
    });
    controls.set_navigation(&navigation);
    controls.set_nested_page_visible(false);
    let page = Rc::new(Page {
        shell: Rc::clone(shell),
        waiting,
        sources,
        source_rows: RefCell::new(Vec::new()),
        checking,
        auto_update,
        plugins,
        plugin_rows: RefCell::new(Vec::new()),
        search,
        tags,
        chosen_tag: RefCell::new(None),
        syncing: Cell::new(false),
        opened: RefCell::new(None),
    });

    let weak = Rc::downgrade(&page);
    allow.connect_clicked(move |_| {
        if let Some(page) = weak.upgrade() {
            page.ask_allow(|_| {});
        }
    });
    let weak = Rc::downgrade(&page);
    check.connect_clicked(move |_| {
        if let Some(page) = weak.upgrade() {
            page.check();
        }
    });
    let weak = Rc::downgrade(&page);
    add_source.connect_clicked(move |_| {
        if let Some(page) = weak.upgrade() {
            page.when_allowed(|page| page.ask_source());
        }
    });
    let weak = Rc::downgrade(&page);
    page.auto_update.connect_active_notify(move |row| {
        let Some(page) = weak.upgrade().filter(|page| !page.syncing.get()) else {
            return;
        };
        if let Err(error) = page.owner().set_update_automatically(row.is_active()) {
            page.failed(error);
        }
        page.refresh();
    });
    let weak = Rc::downgrade(&page);
    page.search.connect_search_changed(move |_| {
        if let Some(page) = weak.upgrade() {
            page.refresh();
        }
    });
    let weak = Rc::downgrade(&page);
    page.plugins.connect_row_activated(move |_, row| {
        let Some(page) = weak.upgrade() else {
            return;
        };
        let opens = (page.plugin_rows.borrow().iter())
            .find(|(listed, _)| listed == row)
            .map(|(_, opens)| match opens {
                Listed::Installed(id) => Listed::Installed(id.clone()),
                Listed::Offered(offer) => Listed::Offered(offer.clone()),
                Listed::Nothing => Listed::Nothing,
            });
        match opens {
            Some(Listed::Installed(id)) => page.open_plugin(&id),
            Some(Listed::Offered(offer)) => page.when_allowed(move |page| page.open_offer(&offer)),
            _ => {}
        }
    });

    // The page shows what changes without the person's doing too, and this keeps it alive
    // for as long as its widget is.
    let (owner, shown) = (page.owner(), Rc::clone(&page));
    follow_while_mapped(
        &navigation,
        move || owner.changes(),
        move |_| shown.refresh(),
    );
    // The plugin another surface asked for, such as a scrobbler from Integrations.
    page.open_requested();
    let weak = Rc::downgrade(&page);
    navigation.connect_map(move |_| {
        if let Some(page) = weak.upgrade() {
            page.open_requested();
            // What the sources offer is listed here, also before plugins are allowed: they are
            // read each time the page shows.
            page.check();
        }
    });
    navigation.upcast()
}

/// Whether a plugin's row shows for what was typed in the search field and the chip chosen:
/// its name, its summary or the name of one of its tags holds what was typed.
fn shows(query: &str, chosen: Option<&str>, words: [&str; 2], tags: &[PluginTag]) -> bool {
    let query = query.trim().to_lowercase();
    let holds = |word: &str| word.to_lowercase().contains(&query);
    chosen.is_none_or(|chosen| tags.iter().any(|tag| tag.id == chosen))
        && (query.is_empty()
            || words.iter().any(|word| holds(word))
            || tags.iter().any(|tag| holds(&tag.name)))
}

/// What a plugin is tagged with, as chips that lead nowhere.
fn show_tags(host: &adw::WrapBox, tags: &[PluginTag]) {
    host.remove_all();
    for tag in tags {
        let chip = gtk::Label::new(Some(&tag.name));
        chip.add_css_class("plugin-tag-chip");
        host.append(&chip);
    }
    host.set_visible(!tags.is_empty());
}

/// The tag beside a plugin that names its source. One from Rufin's plugin repository has none.
fn show_source_tag(label: &gtk::Label, tag: Option<&str>) {
    label.set_label(tag.unwrap_or_default());
    label.set_visible(tag.is_some());
}

/// A boxed list of plain lines, as a dialog shows what a plugin adds and may reach.
fn lines_list(lines: &[String]) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for line in lines {
        list.append(&line_row(line));
    }
    list
}

fn line_row(line: &str) -> adw::ActionRow {
    adw::ActionRow::builder()
        .title(line)
        .use_markup(false)
        .build()
}

impl Page {
    fn owner(&self) -> Arc<PluginOwner> {
        self.shell.products.plugins.clone()
    }

    fn failed(&self, error: String) {
        (self.shell.control_feedback).show_feedback_toast(error);
    }

    /// Opens an address a plugin gave in the person's browser.
    fn launch(&self, url: &str) {
        gtk::UriLauncher::new(url).launch(
            Some(&self.shell.chrome.window),
            None::<&gtk::gio::Cancellable>,
            |_| {},
        );
    }

    /// Runs a core operation that waits on the network or the disk, then shows the page as it
    /// is afterwards and what failed, if anything did.
    fn run(
        self: &Rc<Self>,
        operation: impl Future<Output = Result<(), String>> + Send + 'static,
        then: impl FnOnce(&Rc<Self>, bool) + 'static,
    ) {
        let task = self.shell.products.runtime.spawn(operation);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task
                .await
                .map_err(|error| error.to_string())
                .and_then(|result| result);
            let Some(page) = weak.upgrade() else {
                return;
            };
            let done = result.is_ok();
            if let Err(error) = result {
                page.failed(error);
            }
            page.refresh();
            then(&page, done);
        });
    }

    /// Reads the page from the core and draws it, with the plugin page that is
    /// open over it.
    fn refresh(self: &Rc<Self>) {
        let page = self.owner().page();
        self.waiting.set_visible(page.waiting > 0 && !page.allowed);
        self.show_sources(&page);
        self.show_plugins(&page);
        let opened = self.opened.borrow().clone();
        if let Some(view) = opened {
            match page.plugins.iter().find(|plugin| plugin.id == view.id) {
                Some(plugin) => view.show(plugin),
                None => {
                    view.dialog.close();
                }
            }
        }
    }

    fn show_sources(self: &Rc<Self>, page: &PluginsPage) {
        for row in self.source_rows.borrow_mut().drain(..) {
            self.sources.remove(&row);
        }
        for source in &page.sources {
            let row = self.source_row(source);
            self.sources.add(&row);
            self.source_rows.borrow_mut().push(row);
        }
        self.sources.add(&self.auto_update);
        self.source_rows
            .borrow_mut()
            .push(self.auto_update.clone().upcast());
        self.syncing.set(true);
        self.auto_update.set_active(page.update_automatically);
        self.syncing.set(false);
    }

    fn source_row(self: &Rc<Self>, source: &PluginSourceRow) -> adw::ActionRow {
        let resource = "preferences/plugin_source_row.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            row: adw::ActionRow,
            remove: gtk::Button,
            on: gtk::Switch,
        });
        row.set_title(&source.name);
        match &source.failure {
            Some(failure) => {
                row.set_subtitle(failure);
                row.add_css_class("plugin-attention");
            }
            None => row.set_subtitle(source.subtitle.as_deref().unwrap_or_default()),
        }
        remove.set_visible(source.added);
        on.set_visible(source.added);
        on.update_property(&[gtk::accessible::Property::Label(&source.name)]);
        on.set_active(source.on);
        let (weak, id) = (Rc::downgrade(self), source.id.clone());
        on.connect_active_notify(move |switch| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            if let Err(error) = page.owner().set_source_on(&id, switch.is_active()) {
                page.failed(error);
            }
            page.refresh();
        });
        let (weak, id) = (Rc::downgrade(self), source.id.clone());
        remove.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                if let Err(error) = page.owner().remove_source(&id) {
                    page.failed(error);
                }
                page.refresh();
            }
        });
        row
    }

    /// The installed plugins, the ones that are on first, then what the sources offer. Until
    /// plugins are allowed here every row shows as off, and switching one on asks first.
    fn show_plugins(self: &Rc<Self>, page: &PluginsPage) {
        for (row, _) in self.plugin_rows.borrow_mut().drain(..) {
            self.plugins.remove(&row);
        }
        let query = self.search.text();
        self.show_tag_chips(&page.tags);
        let chosen = self.chosen_tag.borrow().clone();
        let chosen = chosen.as_deref();
        for plugin in (page.plugins.iter()).filter(|plugin| {
            shows(
                &query,
                chosen,
                [&plugin.name, &plugin.summary],
                &plugin.tags,
            )
        }) {
            let row = self.plugin_row(plugin);
            self.plugins.append(&row);
            (self.plugin_rows.borrow_mut())
                .push((row.upcast(), Listed::Installed(plugin.id.clone())));
        }
        for offer in (page.offered.iter())
            .filter(|offer| shows(&query, chosen, [&offer.name, &offer.summary], &offer.tags))
        {
            let row = self.offer_row(offer);
            if !page.allowed {
                row.add_css_class("plugin-off");
            }
            self.plugins.append(&row);
            (self.plugin_rows.borrow_mut())
                .push((row.upcast(), Listed::Offered(Box::new(offer.clone()))));
        }
        if self.plugin_rows.borrow().is_empty() {
            let none = adw::ActionRow::builder()
                .title(if query.is_empty() && chosen.is_none() {
                    tr("No plugins offered")
                } else {
                    tr("No results")
                })
                .build();
            none.add_css_class("dim-label");
            self.plugins.append(&none);
            (self.plugin_rows.borrow_mut()).push((none.upcast(), Listed::Nothing));
        }
    }

    /// The chips of the tags the listed plugins have. Choosing one keeps the list to its
    /// plugins, and choosing it again shows them all.
    fn show_tag_chips(self: &Rc<Self>, tags: &[PluginTag]) {
        let chosen = self.chosen_tag.borrow().clone();
        if chosen.is_some_and(|chosen| !tags.iter().any(|tag| tag.id == chosen)) {
            self.chosen_tag.replace(None);
        }
        self.tags.remove_all();
        for tag in tags {
            let chip = gtk::ToggleButton::with_label(&tag.name);
            chip.add_css_class("plugin-tag-chip");
            chip.set_active(self.chosen_tag.borrow().as_deref() == Some(tag.id.as_str()));
            let (weak, id) = (Rc::downgrade(self), tag.id.clone());
            chip.connect_clicked(move |_| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                let chosen = page.chosen_tag.borrow().clone();
                page.chosen_tag
                    .replace((chosen.as_deref() != Some(id.as_str())).then(|| id.clone()));
                page.refresh();
            });
            self.tags.append(&chip);
        }
        self.tags.set_visible(!tags.is_empty());
    }

    /// A plugin a source offers: switching it on opens it, to install it. One written for a
    /// newer Rufin says so, and its switch does not turn on.
    fn offer_row(self: &Rc<Self>, offer: &PluginOfferRow) -> adw::PreferencesRow {
        let resource = "preferences/plugin_offer_row.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            row: adw::PreferencesRow,
            name: gtk::Label,
            source: gtk::Label,
            version: gtk::Label,
            summary: gtk::Label,
            on: gtk::Switch,
        });
        row.set_title(&offer.name);
        name.set_label(&offer.name);
        let line = offer.needs.as_deref().unwrap_or(&offer.summary);
        summary.set_label(line);
        summary.set_visible(!line.is_empty());
        show_source_tag(&source, offer.tag.as_deref());
        version.set_label(&offer.version);
        on.update_property(&[gtk::accessible::Property::Label(&offer.name)]);
        on.set_sensitive(offer.needs.is_none());
        // It stays off until the plugin is installed, which the popup it opens does, once
        // plugins are allowed here.
        let (weak, opened) = (Rc::downgrade(self), offer.clone());
        on.connect_active_notify(move |switch| {
            if !switch.is_active() {
                return;
            }
            switch.set_active(false);
            if let Some(page) = weak.upgrade() {
                let opened = opened.clone();
                page.when_allowed(move |page| page.open_offer(&opened));
            }
        });
        row
    }

    fn plugin_row(self: &Rc<Self>, plugin: &PluginRow) -> adw::PreferencesRow {
        let resource = "preferences/plugin_row.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            row: adw::PreferencesRow,
            name: gtk::Label,
            source: gtk::Label,
            version: gtk::Label,
            summary: gtk::Label,
            on: gtk::Switch,
        });
        row.set_title(&plugin.name);
        name.set_label(&plugin.name);
        summary.set_label(
            (plugin.attention.as_deref())
                .or(plugin.notice.as_deref())
                .unwrap_or(&plugin.summary),
        );
        if plugin.attention.is_some() {
            row.add_css_class("plugin-attention");
        }
        if !plugin.on || !plugin.allowed {
            row.add_css_class("plugin-off");
        }
        show_source_tag(&source, plugin.tag.as_deref());
        version.set_label(&plugin.version);
        on.update_property(&[gtk::accessible::Property::Label(&plugin.name)]);
        on.set_active(plugin.on);
        // One that waits to be fetched has no switch to press yet.
        on.set_sensitive(plugin.here);
        let (weak, id, allowed) = (Rc::downgrade(self), plugin.id.clone(), plugin.allowed);
        let turning_back = Rc::new(Cell::new(false));
        on.connect_active_notify(move |switch| {
            let Some(page) = weak.upgrade().filter(|_| !turning_back.get()) else {
                return;
            };
            if !switch.is_active() || allowed {
                page.set_on(&id, switch.is_active());
                return;
            }
            // Switched on before plugins are allowed here: that is asked first, and it stays
            // off until they are.
            turning_back.set(true);
            switch.set_active(false);
            turning_back.set(false);
            let id = id.clone();
            page.when_allowed(move |page| page.set_on(&id, true));
        });
        row
    }

    fn set_on(self: &Rc<Self>, id: &str, on: bool) {
        if let Err(error) = self.owner().set_on(id, on) {
            self.failed(error);
        }
        self.refresh();
    }

    /// Does `then` now when plugins are allowed on this device, and after the person allows
    /// them when they are not.
    fn when_allowed(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>) + 'static) {
        if self.owner().page().allowed {
            then(self);
        } else {
            self.ask_allow(then);
        }
    }

    /// The dialog that allows plugins here: Allow cannot be pressed until the box is ticked.
    fn ask_allow(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>) + 'static) {
        let text = allow_plugins_text();
        let dialog = adw::AlertDialog::builder()
            .heading(&text.heading)
            .body(text.paragraphs.join("\n\n"))
            .build();
        let understood = gtk::CheckButton::with_label(&text.understood);
        dialog.set_extra_child(Some(&understood));
        let (cancel, allow) = (tr("Cancel"), tr("Allow"));
        dialog.add_responses(&[("cancel", cancel.as_str()), ("allow", allow.as_str())]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("allow", adw::ResponseAppearance::Suggested);
        dialog.set_response_enabled("allow", false);
        let asked = dialog.downgrade();
        understood.connect_toggled(move |understood| {
            if let Some(dialog) = asked.upgrade() {
                dialog.set_response_enabled("allow", understood.is_active());
            }
        });
        let weak = Rc::downgrade(self);
        crate::widgets::popup::install_light_dismiss(&dialog);
        dialog.choose(
            Some(&self.shell.chrome.window),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if response.as_str() != "allow" {
                    return;
                }
                match page.owner().set_allowed(true) {
                    Ok(()) => {
                        // What the sources offer is read once plugins are allowed.
                        page.check();
                        then(&page);
                    }
                    Err(error) => page.failed(error),
                }
            },
        );
    }

    /// Reads the sources again, which also takes the updates the person keeps automatic.
    fn check(self: &Rc<Self>) {
        self.checking.set_visible(true);
        let owner = self.owner();
        self.run(async move { owner.refresh().await }, |page, _| {
            page.checking.set_visible(false);
        });
    }

    fn ask_source(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::builder()
            .heading(tr("Add Source"))
            .body(tr("A source lists plugins."))
            .build();
        let address = gtk::Entry::builder()
            .placeholder_text(tr("Catalog address or folder"))
            .activates_default(true)
            .build();
        address.update_property(&[gtk::accessible::Property::Label(&tr(
            "Catalog address or folder",
        ))]);
        // A folder of this device is picked rather than typed.
        let folder = gtk::Button::builder()
            .icon_name("rufin-document-open-symbolic")
            .tooltip_text(tr("Choose Folder"))
            .build();
        let (window, entry) = (self.shell.chrome.window.clone(), address.downgrade());
        folder.connect_clicked(move |_| {
            let dialog = gtk::FileDialog::builder()
                .title(tr("Choose Folder"))
                .build();
            let (window, entry) = (window.clone(), entry.clone());
            glib::spawn_future_local(async move {
                let picked = dialog.select_folder_future(Some(&window)).await;
                if let (Some(path), Some(entry)) = (
                    picked.ok().and_then(|picked| picked.path()),
                    entry.upgrade(),
                ) {
                    entry.set_text(&path.to_string_lossy());
                }
            });
        });
        let row = gtk::Box::builder().spacing(6).build();
        address.set_hexpand(true);
        row.append(&address);
        row.append(&folder);
        dialog.set_extra_child(Some(&row));
        dialog.set_focus(Some(&address));
        let (cancel, add) = (tr("Cancel"), tr("Add"));
        dialog.add_responses(&[("cancel", cancel.as_str()), ("add", add.as_str())]);
        dialog.set_default_response(Some("add"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        let weak = Rc::downgrade(self);
        crate::widgets::popup::install_light_dismiss(&dialog);
        dialog.choose(
            Some(&self.shell.chrome.window),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if response.as_str() != "add" {
                    return;
                }
                let (owner, address) = (page.owner(), address.text().to_string());
                page.run(async move { owner.add_source(&address).await }, |_, _| {});
            },
        );
    }

    fn open_requested(self: &Rc<Self>) {
        if let Some(id) = self.shell.preferences.plugin.take() {
            self.open_plugin(&id);
        }
    }

    fn open_plugin(self: &Rc<Self>, id: &str) {
        let Some(plugin) = self
            .owner()
            .page()
            .plugins
            .into_iter()
            .find(|plugin| plugin.id == id)
        else {
            return;
        };
        let view = PluginView::new(self, &plugin);
        let weak = Rc::downgrade(self);
        view.dialog.connect_closed(move |_| {
            if let Some(page) = weak.upgrade() {
                page.opened.replace(None);
            }
        });
        crate::widgets::popup::present_settings_dialog(&view.dialog, &self.shell.chrome.window);
        self.opened.replace(Some(view));
    }

    /// Opens a plugin a source offers: what it is, how to use it, where it is from, what it
    /// adds and may reach, and its links. Install there is what installing asks.
    /// What Submit shows for a plugin from a folder source: Open opens Rufin's plugin
    /// repository at its entry, and an entry to put in a listed one shows to copy.
    fn open_submission(self: &Rc<Self>, id: &str) {
        let submission = match self.owner().submission(id) {
            Ok(submission) => submission,
            Err(error) => return self.failed(error),
        };
        let resource = "preferences/plugin_submit.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            dialog: adw::Dialog,
            header: adw::HeaderBar,
            heading: gtk::Label,
            paragraphs: gtk::Box,
            entry: gtk::Label,
            copy: gtk::Button,
            copy_icon: gtk::Image,
            close: gtk::Button,
            open: gtk::Button,
        });
        crate::widgets::controls::configure_dialog_header(&header);
        dialog.set_title(&submission.heading);
        heading.set_label(&submission.heading);
        for paragraph in &submission.paragraphs {
            let label = gtk::Label::new(Some(paragraph));
            label.set_xalign(0.0);
            label.set_wrap(true);
            paragraphs.append(&label);
        }
        let text = submission.entry.clone().unwrap_or_default();
        entry.set_label(&text);
        entry.set_visible(submission.entry.is_some());
        copy.set_visible(submission.entry.is_some());
        let copied = crate::widgets::clipboard::copy_action(copy.upcast_ref(), &copy_icon);
        copy.connect_clicked(move |_| copied(&text));
        open.set_visible(submission.link.is_some());
        let shown = dialog.downgrade();
        close.connect_clicked(move |_| {
            if let Some(dialog) = shown.upgrade() {
                dialog.close();
            }
        });
        let (weak, link) = (Rc::downgrade(self), submission.link.clone());
        open.connect_clicked(move |_| {
            if let (Some(page), Some(link)) = (weak.upgrade(), link.as_deref()) {
                page.launch(link);
            }
        });
        crate::widgets::popup::present_settings_dialog(&dialog, &self.shell.chrome.window);
    }

    fn open_offer(self: &Rc<Self>, offer: &PluginOfferRow) {
        let resource = "preferences/plugin_offer_dialog.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            dialog: adw::Dialog,
            header: adw::HeaderBar,
            name: gtk::Label,
            source: gtk::Label,
            version: gtk::Label,
            from: gtk::Label,
            summary: gtk::Label,
            tags: adw::WrapBox,
            needs: gtk::Label,
            description: gtk::Label,
            adds: adw::PreferencesGroup,
            access: adw::PreferencesGroup,
            links: adw::PreferencesGroup,
            homepage: adw::ActionRow,
            repository: adw::ActionRow,
            install: gtk::Button,
        });
        crate::widgets::controls::configure_dialog_header(&header);
        dialog.set_title(&offer.name);
        name.set_label(&offer.name);
        show_source_tag(&source, offer.tag.as_deref());
        version.set_label(&offer.version);
        from.set_label(&offer.from);
        summary.set_label(&offer.summary);
        summary.set_visible(!offer.summary.is_empty());
        show_tags(&tags, &offer.tags);
        needs.set_label(offer.needs.as_deref().unwrap_or_default());
        needs.set_visible(offer.needs.is_some());
        description.set_label(&offer.description);
        description.set_visible(!offer.description.is_empty());
        for (group, lines) in [(&adds, &offer.adds), (&access, &offer.access)] {
            for line in lines {
                group.add(&line_row(line));
            }
        }
        adds.set_visible(!offer.adds.is_empty());
        if offer.access.is_empty() {
            access.add(&line_row(&tr("Nothing outside Rufin")));
        }
        // One for a newer Rufin cannot be installed here, and what it reaches is not known.
        access.set_visible(offer.needs.is_none());
        install.set_visible(offer.needs.is_none());
        for (row, address) in [
            (&homepage, &offer.homepage),
            (&repository, &offer.repository),
        ] {
            row.set_visible(address.is_some());
            row.set_subtitle(address.as_deref().unwrap_or_default());
            let (weak, address) = (Rc::downgrade(self), address.clone());
            row.connect_activated(move |_| {
                if let (Some(page), Some(address)) = (weak.upgrade(), address.as_deref()) {
                    page.launch(address);
                }
            });
        }
        links.set_visible(offer.homepage.is_some() || offer.repository.is_some());
        let (weak, shown) = (Rc::downgrade(self), dialog.downgrade());
        let (source, id) = (offer.source.clone(), offer.id.clone());
        install.connect_clicked(move |_| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            if let Some(dialog) = shown.upgrade() {
                dialog.close();
            }
            let (source, id) = (source.clone(), id.clone());
            page.when_allowed(move |page| {
                let owner = page.owner();
                page.run(async move { owner.install(&source, &id).await }, |_, _| {});
            });
        });
        crate::widgets::popup::present_settings_dialog(&dialog, &self.shell.chrome.window);
    }
}

/// One plugin's own page.
struct PluginView {
    id: String,
    dialog: adw::PreferencesDialog,
    content: adw::PreferencesPage,
    /// The groups of its settings as they are drawn now.
    settings: RefCell<Vec<DrawnGroup>>,
    /// The entry of a list the person moved or switched, by its field's key and its value,
    /// until the list is drawn again.
    edited: RefCell<Option<(String, String)>>,
    /// The row that takes the keyboard once the settings are drawn.
    focus: RefCell<Option<gtk::Widget>>,
    more: adw::PreferencesGroup,
    /// The Plugins page it is opened from, which sends what a field is set to.
    owner: std::rc::Weak<Page>,
    name: gtk::Label,
    source: gtk::Label,
    version: gtk::Label,
    /// Where it is from, in full.
    from: gtk::Label,
    summary: gtk::Label,
    tags: adw::WrapBox,
    description: gtk::Label,
    on: gtk::Switch,
    notice: adw::PreferencesGroup,
    notice_text: gtk::Label,
    notice_lines: gtk::Label,
    notice_action: gtk::Button,
    /// Its account, above its settings, when it signs in to a service.
    account: adw::PreferencesGroup,
    account_row: adw::ActionRow,
    sign_in: gtk::Button,
    sign_out: gtk::Button,
    adds: adw::PreferencesGroup,
    access: adw::PreferencesGroup,
    homepage: adw::ActionRow,
    repository: adw::ActionRow,
    /// Submit, for a plugin from a folder source.
    submit: adw::ActionRow,
    remove: adw::ButtonRow,
    /// The lines under What it adds and What it may reach as they are listed now.
    lines: RefCell<Vec<(adw::PreferencesGroup, adw::ActionRow)>>,
    /// What the page shows of the plugin now.
    shown: RefCell<PluginRow>,
    syncing: Cell<bool>,
}

impl PluginView {
    fn new(owner: &Rc<Page>, plugin: &PluginRow) -> Rc<Self> {
        let resource = "preferences/plugin_page.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            dialog: adw::PreferencesDialog,
            content: adw::PreferencesPage,
            more: adw::PreferencesGroup,
            name: gtk::Label,
            source: gtk::Label,
            version: gtk::Label,
            from: gtk::Label,
            summary: gtk::Label,
            tags: adw::WrapBox,
            description: gtk::Label,
            on: gtk::Switch,
            notice: adw::PreferencesGroup,
            notice_text: gtk::Label,
            notice_lines: gtk::Label,
            notice_action: gtk::Button,
            account: adw::PreferencesGroup,
            account_row: adw::ActionRow,
            sign_in: gtk::Button,
            sign_out: gtk::Button,
            adds: adw::PreferencesGroup,
            access: adw::PreferencesGroup,
            homepage: adw::ActionRow,
            repository: adw::ActionRow,
            submit: adw::ActionRow,
            remove: adw::ButtonRow,
        });
        let view = Rc::new(Self {
            id: plugin.id.clone(),
            dialog,
            content,
            settings: RefCell::new(Vec::new()),
            edited: RefCell::new(None),
            focus: RefCell::new(None),
            more,
            owner: Rc::downgrade(owner),
            name,
            source,
            version,
            from,
            summary,
            tags,
            description,
            on,
            notice,
            notice_text,
            notice_lines,
            notice_action,
            account,
            account_row,
            sign_in,
            sign_out,
            adds,
            access,
            homepage,
            repository,
            submit,
            remove,
            lines: RefCell::new(Vec::new()),
            shown: RefCell::new(plugin.clone()),
            syncing: Cell::new(false),
        });
        view.show(plugin);

        let (weak, shown) = (Rc::downgrade(owner), Rc::downgrade(&view));
        view.on.connect_active_notify(move |switch| {
            let (Some(page), Some(view)) = (weak.upgrade(), shown.upgrade()) else {
                return;
            };
            if view.syncing.get() {
                return;
            }
            if !switch.is_active() || view.shown.borrow().allowed {
                page.set_on(&view.id, switch.is_active());
                return;
            }
            // Switched on before plugins are allowed here: that is asked first.
            view.syncing.set(true);
            switch.set_active(false);
            view.syncing.set(false);
            let id = view.id.clone();
            page.when_allowed(move |page| page.set_on(&id, true));
        });
        let (weak, shown) = (Rc::downgrade(owner), Rc::downgrade(&view));
        view.notice_action.connect_clicked(move |_| {
            if let (Some(page), Some(view)) = (weak.upgrade(), shown.upgrade()) {
                view.act(&page);
            }
        });
        let (weak, shown) = (Rc::downgrade(owner), Rc::downgrade(&view));
        view.sign_in.connect_clicked(move |_| {
            if let (Some(page), Some(view)) = (weak.upgrade(), shown.upgrade()) {
                SignIn::open(&page, &view);
            }
        });
        let (weak, shown) = (Rc::downgrade(owner), Rc::downgrade(&view));
        view.sign_out.connect_clicked(move |_| {
            let (Some(page), Some(view)) = (weak.upgrade(), shown.upgrade()) else {
                return;
            };
            let (owner, id) = (page.owner(), view.id.clone());
            page.run(async move { owner.sign_out(&id).await }, |_, _| {});
        });
        let addresses: [(&adw::ActionRow, fn(&PluginRow) -> Option<String>); 2] = [
            (&view.homepage, |plugin| plugin.homepage.clone()),
            (&view.repository, |plugin| plugin.repository.clone()),
        ];
        for (row, address) in addresses {
            let (weak, shown) = (Rc::downgrade(owner), Rc::downgrade(&view));
            row.connect_activated(move |_| {
                let (Some(page), Some(view)) = (weak.upgrade(), shown.upgrade()) else {
                    return;
                };
                let address = address(&view.shown.borrow());
                if let Some(address) = address {
                    page.launch(&address);
                }
            });
        }
        let (weak, shown) = (Rc::downgrade(owner), Rc::downgrade(&view));
        view.submit.connect_activated(move |_| {
            if let (Some(page), Some(view)) = (weak.upgrade(), shown.upgrade()) {
                page.open_submission(&view.id);
            }
        });
        let (weak, shown) = (Rc::downgrade(owner), Rc::downgrade(&view));
        view.remove.connect_activated(move |_| {
            if let (Some(page), Some(view)) = (weak.upgrade(), shown.upgrade()) {
                view.ask_remove(&page);
            }
        });
        view
    }

    fn show(self: &Rc<Self>, plugin: &PluginRow) {
        self.shown.replace(plugin.clone());
        self.dialog.set_title(&plugin.name);
        self.name.set_label(&plugin.name);
        show_source_tag(&self.source, plugin.tag.as_deref());
        self.version.set_label(&plugin.version);
        self.from.set_label(&plugin.from);
        self.summary.set_label(&plugin.summary);
        self.summary.set_visible(!plugin.summary.is_empty());
        show_tags(&self.tags, &plugin.tags);
        self.description.set_label(&plugin.description);
        self.description.set_visible(!plugin.description.is_empty());
        self.syncing.set(true);
        self.on
            .update_property(&[gtk::accessible::Property::Label(&plugin.name)]);
        self.on.set_active(plugin.on);
        self.syncing.set(false);
        self.on.set_sensitive(plugin.here);

        // What it needs from the person: plugins allowed here, to be started again, or its
        // update. One that is only waiting to be fetched says so and has nothing to press.
        let waits = plugin.attention.clone().unwrap_or_default();
        let notice = if !plugin.allowed {
            Some((waits, String::new(), tr("Allow Plugins...")))
        } else if !plugin.here {
            Some((waits, String::new(), String::new()))
        } else if plugin.stopped.is_some() {
            Some((waits, String::new(), tr("Restart")))
        } else {
            plugin
                .update
                .as_ref()
                .map(|update| {
                    let version = [("version", update.version.as_str())];
                    if update.asks.is_empty() {
                        (
                            tr_with("Version {version} is available", &version),
                            String::new(),
                            tr("Update"),
                        )
                    } else {
                        (
                            tr_with("Version {version} asks for more access", &version),
                            update.asks.join("\n"),
                            tr("Allow and Update"),
                        )
                    }
                })
                // What its source says of it, with nothing to press.
                .or_else(|| {
                    (plugin.notice.clone()).map(|notice| (notice, String::new(), String::new()))
                })
        };
        self.notice.set_visible(notice.is_some());
        if let Some((text, lines, action)) = notice {
            self.notice_text.set_label(&text);
            self.notice_lines.set_label(&lines);
            self.notice_lines.set_visible(!lines.is_empty());
            self.notice_action.set_label(&action);
            self.notice_action.set_visible(!action.is_empty());
        }

        // Who is signed in, in the plugin's words, with Sign in while nobody is and Disconnect
        // where the plugin has a way out.
        self.account.set_visible(plugin.account.is_some());
        if let Some(account) = &plugin.account {
            let signed_in = !account.signed_in.is_empty();
            self.account_row.set_subtitle(&account.signed_in);
            self.sign_in.set_visible(!signed_in);
            self.sign_out.set_visible(signed_in && account.sign_out);
        }

        self.show_settings(&plugin.settings);

        for (group, row) in self.lines.borrow_mut().drain(..) {
            group.remove(&row);
        }
        let nothing = [tr("Nothing outside Rufin")];
        let access = if plugin.access.is_empty() {
            &nothing[..]
        } else {
            &plugin.access[..]
        };
        for (group, lines) in [(&self.adds, &plugin.adds[..]), (&self.access, access)] {
            group.set_visible(!lines.is_empty());
            for line in lines {
                let row = line_row(line);
                group.add(&row);
                self.lines.borrow_mut().push((group.clone(), row));
            }
        }
        for (row, address) in [
            (&self.homepage, &plugin.homepage),
            (&self.repository, &plugin.repository),
        ] {
            row.set_visible(address.is_some());
            row.set_subtitle(address.as_deref().unwrap_or_default());
        }
        self.submit.set_visible(plugin.submits);
    }

    /// Draws its settings, which sit between what it needs and what it adds. A field the core
    /// says the same of keeps its rows, with what is typed in them and the keyboard.
    fn show_settings(self: &Rc<Self>, groups: &[PluginFieldGroup]) {
        // No borrow is held while rows are drawn and taken out: one that loses the keyboard
        // sends what was written in it.
        let mut drawn = self.settings.take();
        let titles = drawn.iter().map(|group| &group.title);
        if titles.ne(groups.iter().map(|group| &group.title)) {
            // The groups after the settings are taken out and put back behind the new ones.
            for group in drawn.drain(..) {
                self.content.remove(&group.group);
            }
            for group in [&self.adds, &self.access, &self.more] {
                self.content.remove(group);
            }
            for titled in groups {
                let resource = "preferences/plugin_settings_group.ui";
                let builder = crate::ui_resource::builder(resource);
                crate::objects!(builder, resource, {
                    group: adw::PreferencesGroup,
                    list: gtk::ListBox,
                });
                group.set_title(&glib::markup_escape_text(&titled.title));
                self.content.add(&group);
                drawn.push(DrawnGroup {
                    title: titled.title.clone(),
                    group,
                    list,
                    fields: Vec::new(),
                });
            }
            for group in [&self.adds, &self.access, &self.more] {
                self.content.add(group);
            }
        }
        for (shown, group) in drawn.iter_mut().zip(groups) {
            self.show_fields(shown, &group.fields);
        }
        self.settings.replace(drawn);
        if let Some(row) = self.focus.take() {
            row.grab_focus();
        }
    }

    /// Draws the fields of a group: the rows of one that changed go where they were, and the
    /// others stay.
    fn show_fields(self: &Rc<Self>, group: &mut DrawnGroup, fields: &[PluginField]) {
        let mut before = std::mem::take(&mut group.fields);
        let was: Vec<gtk::Widget> = before.iter().flat_map(|drawn| drawn.part.rows()).collect();
        for field in fields {
            let kept = before
                .iter()
                .position(|drawn| drawn.field.key == field.key)
                .map(|at| before.remove(at));
            let part = match (kept, &field.kind) {
                // A job says how far it is several times a second: its row stays under the
                // pointer and shows it.
                (
                    Some(DrawnField {
                        part: Part::Jobs(running),
                        ..
                    }),
                    PluginFieldKind::Job { jobs },
                ) => Part::Jobs(self.job_rows(running, jobs)),
                (Some(drawn), _) if drawn.field == *field && !drawn.stale => drawn.part,
                (
                    Some(DrawnField {
                        field: shown,
                        part: Part::Pairs(lines),
                        ..
                    }),
                    PluginFieldKind::Pairs { pairs, .. },
                ) if lines.fits(&shown, field) => {
                    lines.show(pairs);
                    Part::Pairs(lines)
                }
                _ => {
                    let (weak, key) = (Rc::downgrade(self), field.key.clone());
                    let set = move |value| {
                        if let Some(view) = weak.upgrade() {
                            view.set(&key, value);
                        }
                    };
                    self.field_rows(field, set, false)
                }
            };
            group.fields.push(DrawnField {
                field: field.clone(),
                part,
                stale: false,
            });
        }
        let now: Vec<gtk::Widget> = (group.fields.iter())
            .flat_map(|drawn| drawn.part.rows())
            .collect();
        for row in was.iter().filter(|row| !now.contains(row)) {
            group.list.remove(row);
        }
        for (at, row) in now.iter().enumerate() {
            let placed = group.list.row_at_index(at as i32);
            if placed.and_upcast_ref::<gtk::Widget>() != Some(row) {
                if row.parent().is_some() {
                    group.list.remove(row);
                }
                group.list.insert(row, at as i32);
            }
        }
        // A group whose only field is its jobs shows while one runs.
        group.group.set_visible(!now.is_empty());
    }

    /// Sends what a field was set to, and draws the page again once the row that sent it is
    /// done with its signal. The row is kept when the core then holds just what it shows.
    fn set(&self, key: &str, value: PluginValue) {
        let Some(page) = self.owner.upgrade() else {
            return;
        };
        let set = page.owner().set_value(&self.id, key, value.clone());
        for drawn in (self.settings.borrow_mut().iter_mut())
            .flat_map(|group| &mut group.fields)
            .filter(|drawn| drawn.field.key == key)
        {
            match holding(&drawn.field.kind, &value).filter(|_| set.is_ok()) {
                Some(kind) => drawn.field.kind = kind,
                None => drawn.stale = true,
            }
        }
        if let Err(error) = set {
            page.failed(error);
        }
        glib::idle_add_local_once(move || page.refresh());
    }

    /// The rows of a plugin's jobs: one that still runs keeps its row.
    fn job_rows(self: &Rc<Self>, mut running: Vec<JobRow>, jobs: &[PluginJob]) -> Vec<JobRow> {
        jobs.iter()
            .map(|job| {
                let row = match running.iter().position(|row| row.id == job.id) {
                    Some(at) => running.remove(at),
                    None => self.job_row(job.id),
                };
                row.show(job);
                row
            })
            .collect()
    }

    fn job_row(self: &Rc<Self>, id: u64) -> JobRow {
        let resource = "preferences/plugin_job_row.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            row: adw::ActionRow,
            progress: gtk::ProgressBar,
            stop: gtk::Button,
        });
        let weak = Rc::downgrade(self);
        stop.connect_clicked(move |_| {
            let Some((view, page)) = weak
                .upgrade()
                .and_then(|view| Some((Rc::clone(&view), view.owner.upgrade()?)))
            else {
                return;
            };
            // The row shows that it stops with the page's next reading, which this raises.
            if let Err(error) = page.owner().cancel_job(&view.id, id) {
                page.failed(error);
            }
        });
        JobRow {
            id,
            row,
            progress,
            stop,
        }
    }

    /// One field as the rows of its kind, which hand what the person sets to `send`. Its words
    /// are the plugin's own, drawn as plain text. The rows of a `form` wait for its Continue:
    /// an entry holds what is typed without being applied, and Enter in it continues.
    fn field_rows(
        self: &Rc<Self>,
        field: &PluginField,
        send: impl Fn(PluginValue) + Clone + 'static,
        form: bool,
    ) -> Part {
        let text = |text: glib::GString| PluginValue::Text {
            text: text.to_string(),
        };
        let row: gtk::Widget = match &field.kind {
            PluginFieldKind::Toggle { on } => {
                let row = adw::SwitchRow::builder()
                    .title(&field.label)
                    .subtitle(&field.description)
                    .use_markup(false)
                    .active(*on)
                    .build();
                row.connect_active_notify(move |row| {
                    send(PluginValue::Toggle {
                        on: row.is_active(),
                    })
                });
                row.upcast()
            }
            PluginFieldKind::Choice {
                choices,
                chosen,
                segments: true,
            } => {
                let group = adw::ToggleGroup::builder()
                    .valign(gtk::Align::Center)
                    .can_shrink(true)
                    .build();
                for choice in choices {
                    group.add(
                        adw::Toggle::builder()
                            .name(&choice.value)
                            .label(&choice.label)
                            .use_underline(false)
                            .build(),
                    );
                }
                // What is chosen may not be offered, as while the script has yet to say what
                // is: then none is.
                if choices.iter().any(|choice| choice.value == *chosen) {
                    group.set_active_name(Some(chosen));
                }
                group.connect_active_name_notify(move |group| {
                    if let Some(value) = group.active_name() {
                        send(text(value));
                    }
                });
                let row = adw::ActionRow::builder()
                    .title(&field.label)
                    .subtitle(&field.description)
                    .use_markup(false)
                    .build();
                row.add_suffix(&group);
                row.upcast()
            }
            PluginFieldKind::Choice {
                choices, chosen, ..
            } => {
                let labels: Vec<&str> =
                    choices.iter().map(|choice| choice.label.as_str()).collect();
                let row = adw::ComboRow::builder()
                    .title(&field.label)
                    .subtitle(&field.description)
                    .use_markup(false)
                    .model(&gtk::StringList::new(&labels))
                    .build();
                // What is chosen may not be offered, as while the script has yet to say what
                // is: then none is, and picking the first one sets it.
                row.set_selected(
                    (choices.iter().position(|choice| &choice.value == chosen))
                        .map_or(gtk::INVALID_LIST_POSITION, |index| index as u32),
                );
                let values: Vec<String> =
                    choices.iter().map(|choice| choice.value.clone()).collect();
                row.connect_selected_notify(move |row| {
                    if let Some(value) = values.get(row.selected() as usize) {
                        send(PluginValue::Text {
                            text: value.clone(),
                        });
                    }
                });
                row.upcast()
            }
            PluginFieldKind::Text {
                text: written,
                lines: true,
                ..
            } => {
                let view = gtk::TextView::builder()
                    .wrap_mode(gtk::WrapMode::WordChar)
                    .top_margin(8)
                    .bottom_margin(8)
                    .left_margin(12)
                    .right_margin(12)
                    .css_classes(["plugin-lines"])
                    .build();
                view.buffer().set_text(written);
                view.update_property(&[gtk::accessible::Property::Label(&field.label)]);
                // What was written is kept when the field is left.
                let focus = gtk::EventControllerFocus::new();
                let (written, shown) = (written.clone(), view.downgrade());
                focus.connect_leave(move |_| {
                    let Some(view) = shown.upgrade() else {
                        return;
                    };
                    let buffer = view.buffer();
                    let now = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
                    if now != written {
                        send(text(now));
                    }
                });
                view.add_controller(focus);
                let label = gtk::Label::builder()
                    .label(&field.label)
                    .xalign(0.0)
                    .margin_top(8)
                    .margin_start(12)
                    .css_classes(["caption", "dim-label"])
                    .build();
                let scroller = gtk::ScrolledWindow::builder()
                    .min_content_height(96)
                    .max_content_height(240)
                    .propagate_natural_height(true)
                    .child(&view)
                    .build();
                let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
                body.append(&label);
                body.append(&scroller);
                adw::PreferencesRow::builder()
                    .title(&field.label)
                    .use_markup(false)
                    .activatable(false)
                    .child(&body)
                    .build()
                    .upcast()
            }
            PluginFieldKind::Text {
                text: written,
                placeholder,
                ..
            } => {
                let row = adw::EntryRow::builder()
                    .title(&field.label)
                    .use_markup(false)
                    .text(written)
                    .tooltip_text(if field.description.is_empty() {
                        placeholder
                    } else {
                        &field.description
                    })
                    .build();
                send_written(&row, form, send);
                row.upcast()
            }
            PluginFieldKind::Secret { set } => {
                let row = adw::PasswordEntryRow::builder()
                    .title(&field.label)
                    .use_markup(false)
                    .tooltip_text(&field.description)
                    .build();
                if *set {
                    // It is never shown back: that one is kept, and the way to forget it.
                    let kept = gtk::Label::builder()
                        .label(tr("Set"))
                        .css_classes(["dim-label"])
                        .build();
                    let forget = gtk::Button::builder()
                        .icon_name("rufin-user-trash-symbolic")
                        .tooltip_text(tr("Forget"))
                        .valign(gtk::Align::Center)
                        .css_classes(["flat"])
                        .build();
                    let forgotten = send.clone();
                    forget.connect_clicked(move |_| {
                        forgotten(PluginValue::Text {
                            text: String::new(),
                        })
                    });
                    row.add_suffix(&kept);
                    row.add_suffix(&forget);
                }
                send_written(&row, form, send);
                row.upcast()
            }
            PluginFieldKind::Number {
                value,
                min,
                max,
                step,
                slider: true,
            } => {
                let resource = "preferences/plugin_slider_row.ui";
                let builder = crate::ui_resource::builder(resource);
                crate::objects!(builder, resource, {
                    row: adw::ActionRow,
                    scale: gtk::Scale,
                });
                row.set_title(&field.label);
                row.set_subtitle(&field.description);
                scale.update_property(&[gtk::accessible::Property::Label(&field.label)]);
                let (min, max, step) = (*min, *max, *step);
                let digits = decimals(step);
                scale.set_range(min, max);
                scale.set_increments(step, step * 10.0);
                scale.set_value(*value);
                // It stops on the plugin's steps.
                scale.connect_change_value(move |scale, _, value| {
                    scale.set_value(on_step(value, min, max, step, digits));
                    glib::Propagation::Stop
                });
                install_scale_scroll_forwarding(&scale);
                install_sliding_value_bubble(&scale, move |value| format!("{value:.digits$}"));
                send_when_let_go(&scale, move |value| send(PluginValue::Number { value }));
                row.upcast()
            }
            PluginFieldKind::Number {
                value,
                min,
                max,
                step,
                slider: false,
            } => {
                let row = adw::SpinRow::with_range(*min, *max, *step);
                row.set_title(&field.label);
                row.set_subtitle(&field.description);
                row.set_use_markup(false);
                row.set_value(*value);
                row.connect_value_notify(move |row| {
                    send(PluginValue::Number { value: row.value() })
                });
                row.upcast()
            }
            PluginFieldKind::ServerAddress { address } => {
                let row = adw::EntryRow::builder()
                    .title(&field.label)
                    .use_markup(false)
                    .text(address)
                    .input_purpose(gtk::InputPurpose::Url)
                    .tooltip_text(&field.description)
                    .build();
                send_written(&row, form, send);
                row.upcast()
            }
            PluginFieldKind::Folder { location, shown }
            | PluginFieldKind::File { location, shown } => {
                let file = matches!(field.kind, PluginFieldKind::File { .. });
                let row = adw::ActionRow::builder()
                    .title(&field.label)
                    .subtitle(if shown.is_empty() {
                        &field.description
                    } else {
                        shown
                    })
                    .use_markup(false)
                    .activatable(true)
                    .tooltip_text(&field.description)
                    .build();
                row.add_suffix(&gtk::Image::from_icon_name(if file {
                    "rufin-document-open-symbolic"
                } else {
                    "rufin-folder-symbolic"
                }));
                let (weak, title, location) =
                    (Rc::downgrade(self), field.label.clone(), location.clone());
                row.connect_activated(move |_| {
                    let Some(page) = weak.upgrade().and_then(|view| view.owner.upgrade()) else {
                        return;
                    };
                    let dialog = gtk::FileDialog::builder().title(&title).build();
                    // It opens where what was picked before is: a file's folder, or the folder.
                    let picked = (!location.is_empty())
                        .then(|| gtk::gio::File::for_path(&location))
                        .and_then(|picked| if file { picked.parent() } else { Some(picked) });
                    dialog.set_initial_folder(picked.as_ref());
                    let (window, send) = (page.shell.chrome.window.clone(), send.clone());
                    glib::spawn_future_local(async move {
                        let picked = if file {
                            dialog.open_future(Some(&window)).await
                        } else {
                            dialog.select_folder_future(Some(&window)).await
                        };
                        if let Some(path) = picked.ok().and_then(|picked| picked.path()) {
                            send(PluginValue::Text {
                                text: path.to_string_lossy().into_owned(),
                            });
                        }
                    });
                });
                row.upcast()
            }
            PluginFieldKind::Button => {
                let row = adw::ButtonRow::builder()
                    .title(&field.label)
                    .use_underline(false)
                    .build();
                let (weak, key) = (Rc::downgrade(self), field.key.clone());
                row.connect_activated(move |_| {
                    let Some((view, page)) = weak
                        .upgrade()
                        .and_then(|view| Some((Rc::clone(&view), view.owner.upgrade()?)))
                    else {
                        return;
                    };
                    let (owner, id, key) = (page.owner(), view.id.clone(), key.clone());
                    let task = page
                        .shell
                        .products
                        .runtime
                        .spawn(async move { owner.press(&id, &key).await });
                    let page = Rc::downgrade(&page);
                    glib::spawn_future_local(async move {
                        let answered = task
                            .await
                            .map_err(|error| error.to_string())
                            .and_then(|answered| answered);
                        let Some(page) = page.upgrade() else {
                            return;
                        };
                        // What the action answers is done here, its words for the person to read.
                        match answered {
                            Ok(answer) => {
                                crate::menus::media_menus::do_plugin_answer(
                                    &page.shell.chrome.window,
                                    &answer,
                                );
                                if let Some(notice) = answer.notice {
                                    page.failed(notice);
                                }
                            }
                            Err(error) => page.failed(error),
                        }
                        page.refresh();
                    });
                });
                row.upcast()
            }
            PluginFieldKind::Link { url } => {
                let row = adw::ActionRow::builder()
                    .title(&field.label)
                    .subtitle(&field.description)
                    .use_markup(false)
                    .activatable(true)
                    .build();
                row.add_suffix(&gtk::Image::from_icon_name("rufin-external-link-symbolic"));
                let (weak, url) = (Rc::downgrade(self), url.clone());
                row.connect_activated(move |_| {
                    if let Some(page) = weak.upgrade().and_then(|view| view.owner.upgrade()) {
                        page.launch(&url);
                    }
                });
                row.upcast()
            }
            PluginFieldKind::Several { choices, chosen } => {
                // The label, then a row to tick for each choice.
                let mut rows = vec![heading_row(field)];
                let offered: Rc<Vec<String>> =
                    Rc::new(choices.iter().map(|choice| choice.value.clone()).collect());
                let ticked = Rc::new(RefCell::new(chosen.clone()));
                for choice in choices {
                    let tick = gtk::CheckButton::builder()
                        .active(chosen.contains(&choice.value))
                        .valign(gtk::Align::Center)
                        .build();
                    tick.update_property(&[gtk::accessible::Property::Label(&choice.label)]);
                    let row = adw::ActionRow::builder()
                        .title(&choice.label)
                        .use_markup(false)
                        .activatable_widget(&tick)
                        .build();
                    row.add_prefix(&tick);
                    let (offered, ticked, value, send) = (
                        Rc::clone(&offered),
                        Rc::clone(&ticked),
                        choice.value.clone(),
                        send.clone(),
                    );
                    tick.connect_toggled(move |tick| {
                        let chosen: Vec<String> = {
                            let mut ticked = ticked.borrow_mut();
                            ticked.retain(|one| *one != value);
                            if tick.is_active() {
                                ticked.push(value.clone());
                            }
                            (offered.iter())
                                .filter(|one| ticked.contains(one))
                                .cloned()
                                .collect()
                        };
                        send(PluginValue::Several { chosen });
                    });
                    rows.push(row.upcast());
                }
                return Part::Rows(rows);
            }
            PluginFieldKind::Duration {
                seconds: length,
                max,
                ..
            } => {
                let resource = "preferences/plugin_duration_row.ui";
                let builder = crate::ui_resource::builder(resource);
                crate::objects!(builder, resource, {
                    row: adw::ActionRow,
                    hours: gtk::SpinButton,
                    hours_unit: gtk::Label,
                    minutes: gtk::SpinButton,
                    seconds: gtk::SpinButton,
                });
                row.set_title(&field.label);
                row.set_subtitle(&field.description);
                // Hours only where the length may reach one.
                let with_hours = *max >= 3600.0;
                hours.set_visible(with_hours);
                hours_unit.set_visible(with_hours);
                let (whole, longest) = (length.round().max(0.0), max.max(0.0));
                let in_hours = if with_hours {
                    (whole / 3600.0).floor()
                } else {
                    0.0
                };
                let in_minutes = ((whole - in_hours * 3600.0) / 60.0).floor();
                let parts = [
                    (hours, 3600.0, tr("h"), in_hours, (longest / 3600.0).floor()),
                    (
                        minutes,
                        60.0,
                        tr("min"),
                        in_minutes,
                        if with_hours {
                            59.0
                        } else {
                            (longest / 60.0).floor()
                        },
                    ),
                    (
                        seconds,
                        1.0,
                        tr("s"),
                        whole - in_hours * 3600.0 - in_minutes * 60.0,
                        59.0,
                    ),
                ];
                // Each part's seconds as its spin button shows them now.
                let held = Rc::new(parts.each_ref().map(|part| Cell::new(part.3 * part.1)));
                for (at, (part, size, unit, shown, most)) in parts.into_iter().enumerate() {
                    part.set_range(0.0, most);
                    part.set_increments(1.0, 10.0);
                    part.set_value(shown);
                    part.update_property(&[gtk::accessible::Property::Label(&format!(
                        "{} ({unit})",
                        field.label
                    ))]);
                    let (held, send) = (Rc::clone(&held), send.clone());
                    part.connect_value_changed(move |part| {
                        held[at].set(part.value().round() * size);
                        send(PluginValue::Number {
                            value: held.iter().map(Cell::get).sum(),
                        });
                    });
                }
                row.upcast()
            }
            PluginFieldKind::Time { time } => {
                let resource = "preferences/plugin_time_row.ui";
                let builder = crate::ui_resource::builder(resource);
                crate::objects!(builder, resource, {
                    row: adw::ActionRow,
                    clock: gtk::Box,
                    hour: gtk::SpinButton,
                    minute: gtk::SpinButton,
                });
                row.set_title(&field.label);
                row.set_subtitle(&field.description);
                // A clock reads hours first in every language.
                clock.set_direction(gtk::TextDirection::Ltr);
                let (at_hour, at_minute) = (time.split_once(':'))
                    .and_then(|(hour, minute)| {
                        Some((hour.parse::<u8>().ok()?, minute.parse::<u8>().ok()?))
                    })
                    .unwrap_or_default();
                let parts = [
                    (hour, tr("h"), at_hour, 23),
                    (minute, tr("min"), at_minute, 59),
                ];
                let held = Rc::new(parts.each_ref().map(|part| Cell::new(i32::from(part.2))));
                for (at, (part, unit, shown, most)) in parts.into_iter().enumerate() {
                    part.set_range(0.0, f64::from(most));
                    part.set_increments(1.0, 10.0);
                    part.connect_output(|part| {
                        part.set_text(&format!("{:02}", part.value_as_int()));
                        glib::Propagation::Stop
                    });
                    part.set_value(f64::from(shown));
                    part.update();
                    part.update_property(&[gtk::accessible::Property::Label(&format!(
                        "{} ({unit})",
                        field.label
                    ))]);
                    let (held, send) = (Rc::clone(&held), send.clone());
                    part.connect_value_changed(move |part| {
                        held[at].set(part.value_as_int());
                        send(PluginValue::Text {
                            text: format!("{:02}:{:02}", held[0].get(), held[1].get()),
                        });
                    });
                }
                row.upcast()
            }
            PluginFieldKind::Ordered { entries, switches } => {
                // The entries in the person's order: each moves up or down, and has a switch
                // where the plugin gave it one.
                let mut rows = vec![heading_row(field)];
                let edited = match self.edited.take() {
                    Some((key, value)) if key == field.key => Some(value),
                    other => {
                        self.edited.replace(other);
                        None
                    }
                };
                let listed = Rc::new(entries.clone());
                // An entry is dragged among those of its own list.
                let drag_id = |value: &str| format!("{}\n{value}", field.key);
                for (at, entry) in entries.iter().enumerate() {
                    let change = {
                        let (weak, key, send) =
                            (Rc::downgrade(self), field.key.clone(), send.clone());
                        move |edited: &str, entries: Vec<PluginListEntry>| {
                            // A form's list is not drawn again, so no row of it waits for
                            // the keyboard.
                            if let Some(view) = weak.upgrade().filter(|_| !form) {
                                view.edited.replace(Some((key.clone(), edited.to_owned())));
                            }
                            send(PluginValue::Ordered { entries });
                        }
                    };
                    let on_switch = {
                        let (listed, change) = (Rc::clone(&listed), change.clone());
                        move |on| {
                            let mut entries = (*listed).clone();
                            entries[at].on = on;
                            change(&listed[at].value, entries);
                        }
                    };
                    let on_move = {
                        let (listed, change) = (Rc::clone(&listed), change.clone());
                        move |delta: isize| {
                            let mut entries = (*listed).clone();
                            let to = at.saturating_add_signed(delta).min(entries.len() - 1);
                            let moved = entries.remove(at);
                            entries.insert(to, moved);
                            change(&listed[at].value, entries);
                        }
                    };
                    let on_drop = {
                        let (listed, own) = (Rc::clone(&listed), drag_id(""));
                        move |dragged: String, after: bool| {
                            let Some(from) = dragged.strip_prefix(&own).and_then(|dragged| {
                                listed.iter().position(|entry| entry.value == dragged)
                            }) else {
                                return false;
                            };
                            if from == at {
                                return false;
                            }
                            let mut entries = (*listed).clone();
                            let moved = entries.remove(from);
                            // The row it landed beside is one place up once the dragged one
                            // that sat before it is out.
                            let beside = at - usize::from(from < at);
                            entries.insert(beside + usize::from(after), moved);
                            change(&listed[from].value, entries);
                            true
                        }
                    };
                    let row = reorder_row(
                        ReorderRowPresentation {
                            title: entry.label.clone(),
                            subtitle: String::new(),
                            icon: None,
                            visible: switches.then_some(entry.on),
                            visible_sensitive: true,
                            up_sensitive: at > 0,
                            down_sensitive: at + 1 < entries.len(),
                            movable: true,
                            drag_id: drag_id(&entry.value),
                        },
                        on_switch,
                        on_move,
                        on_drop,
                    );
                    // The row of the entry the person moved or switched takes the keyboard,
                    // as its control had it.
                    if edited.as_ref() == Some(&entry.value) {
                        self.focus.replace(Some(row.clone().upcast()));
                    }
                    rows.push(row.upcast());
                }
                return Part::Rows(rows);
            }
            PluginFieldKind::Pairs {
                pairs,
                name_label,
                value_label,
            } => {
                let named = |label: &str, or: &str| {
                    if label.is_empty() {
                        tr(or)
                    } else {
                        label.to_owned()
                    }
                };
                let lines = Rc::new(PairRows {
                    heading: heading_row(field),
                    lines: RefCell::new(Vec::new()),
                    held: RefCell::new(Vec::new()),
                    name_label: named(name_label, "Name"),
                    value_label: named(value_label, "Value"),
                    send: Box::new(send),
                });
                lines.show(pairs);
                return Part::Pairs(lines);
            }
            PluginFieldKind::Label { value } => {
                let row = adw::ActionRow::builder()
                    .title(&field.label)
                    .subtitle(&field.description)
                    .use_markup(false)
                    .build();
                row.add_suffix(
                    &gtk::Label::builder()
                        .label(value)
                        .ellipsize(gtk::pango::EllipsizeMode::End)
                        .css_classes(["dim-label"])
                        .build(),
                );
                row.upcast()
            }
            PluginFieldKind::Job { jobs } => {
                return Part::Jobs(self.job_rows(Vec::new(), jobs));
            }
        };
        Part::Rows(vec![row])
    }

    /// The notice's button: Restart, Update, or Allow and Update after asking.
    fn act(self: &Rc<Self>, page: &Rc<Page>) {
        let plugin = self.shown.borrow().clone();
        let owner = page.owner();
        let id = plugin.id.clone();
        if !plugin.allowed {
            page.ask_allow(|_| {});
            return;
        }
        if plugin.stopped.is_some() {
            if let Err(error) = owner.restart(&id) {
                page.failed(error);
            }
            page.refresh();
            return;
        }
        let Some(update) = plugin.update else {
            return;
        };
        let update_now = move |page: &Rc<Page>| {
            page.run(async move { owner.update(&id).await }, |_, _| {});
        };
        if update.asks.is_empty() {
            update_now(page);
            return;
        }
        let dialog = adw::AlertDialog::builder()
            .heading(tr_with(
                "{name} {version} asks for more",
                &[("name", &plugin.name), ("version", &update.version)],
            ))
            .body(tr("It keeps working as it is until you decide."))
            .build();
        dialog.set_extra_child(Some(&lines_list(&update.asks)));
        let (later, allow) = (tr("Not Now"), tr("Allow and Update"));
        dialog.add_responses(&[("cancel", later.as_str()), ("update", allow.as_str())]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("update", adw::ResponseAppearance::Suggested);
        let weak = Rc::downgrade(page);
        crate::widgets::popup::install_light_dismiss(&dialog);
        dialog.choose(
            Some(&page.shell.chrome.window),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                if let Some(page) = weak.upgrade()
                    && response.as_str() == "update"
                {
                    update_now(&page);
                }
            },
        );
    }

    fn ask_remove(self: &Rc<Self>, page: &Rc<Page>) {
        let plugin = self.shown.borrow().clone();
        let dialog = adw::AlertDialog::builder()
            .heading(tr_with("Remove {name}?", &[("name", &plugin.name)]))
            .build();
        let (cancel, remove) = (tr("Cancel"), tr("Remove"));
        dialog.add_responses(&[("cancel", cancel.as_str()), ("remove", remove.as_str())]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        let (weak, id) = (Rc::downgrade(page), plugin.id);
        crate::widgets::popup::install_light_dismiss(&dialog);
        dialog.choose(
            Some(&page.shell.chrome.window),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                let Some(page) = weak.upgrade() else {
                    return;
                };
                if response.as_str() != "remove" {
                    return;
                }
                let owner = page.owner();
                // The page of a plugin that is gone closes with the list's next reading.
                page.run(async move { owner.remove(&id).await }, |_, _| {});
            },
        );
    }
}

/// A plugin's sign-in as its dialog follows it: each step its script asks for shows as it
/// comes.
struct SignIn {
    session: Arc<PluginSignIn>,
    /// The plugin's page, which draws a form's fields as it draws its settings.
    view: Rc<PluginView>,
    dialog: glib::WeakRef<adw::Dialog>,
    text: gtk::Label,
    code: gtk::Label,
    fields: gtk::ListBox,
    busy: adw::Spinner,
    copy: gtk::Button,
    open: gtk::Button,
    proceed: gtk::Button,
    /// The fields of the form that shows, as they are drawn.
    drawn: RefCell<Vec<Part>>,
    /// What the person set in the form that shows: a value for each field they changed.
    values: RefCell<Vec<PluginFormValue>>,
    /// The address Open opens.
    url: RefCell<String>,
    /// The address the browser was opened at for the step that asked for it.
    opened: RefCell<String>,
}

impl SignIn {
    /// Starts the sign-in of the plugin `view` shows and follows it in a dialog.
    fn open(page: &Rc<Page>, view: &Rc<PluginView>) {
        let session = match page.owner().sign_in(&view.id) {
            Ok(session) => session,
            Err(error) => return page.failed(error),
        };
        let resource = "preferences/plugin_sign_in.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            dialog: adw::Dialog,
            toolbar: adw::ToolbarView,
            header: adw::HeaderBar,
            text: gtk::Label,
            code: gtk::Label,
            fields: gtk::ListBox,
            busy: adw::Spinner,
            cancel: gtk::Button,
            copy: gtk::Button,
            copy_icon: gtk::Image,
            open: gtk::Button,
            proceed: gtk::Button,
        });
        crate::widgets::controls::configure_dialog_header(&header);
        // The dialog follows its content's height, at the width a form reads well at.
        dialog.set_child(None::<&gtk::Widget>);
        dialog.set_child(Some(&crate::widgets::layout::preferred_width_owner(
            &toolbar, 440,
        )));
        let sign_in = Rc::new(Self {
            session: Arc::clone(&session),
            view: Rc::clone(view),
            dialog: dialog.downgrade(),
            text,
            code,
            fields,
            busy,
            copy,
            open,
            proceed,
            drawn: RefCell::new(Vec::new()),
            values: RefCell::new(Vec::new()),
            url: RefCell::new(String::new()),
            opened: RefCell::new(String::new()),
        });
        sign_in.show(&PluginSignInStep::Working);

        let closing = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = closing.upgrade() {
                dialog.close();
            }
        });
        let copy_code =
            crate::widgets::clipboard::copy_action(sign_in.copy.upcast_ref(), &copy_icon);
        let code = sign_in.code.clone();
        sign_in
            .copy
            .connect_clicked(move |_| copy_code(&code.label()));
        let weak = Rc::downgrade(&sign_in);
        sign_in.open.connect_clicked(move |_| {
            if let Some(sign_in) = weak.upgrade() {
                sign_in.launch();
            }
        });
        let weak = Rc::downgrade(&sign_in);
        sign_in.proceed.connect_clicked(move |_| {
            if let Some(sign_in) = weak.upgrade() {
                sign_in.answer();
            }
        });
        // The dialog keeps its state until it closes, however it is closed, and closing it
        // stops the sign-in.
        let anchor = RefCell::new(Some(Rc::clone(&sign_in)));
        dialog.connect_closed(move |_| {
            if let Some(sign_in) = anchor.borrow_mut().take() {
                sign_in.session.cancel();
            }
        });
        // A click beside it does not end a sign-in: the person comes back to it from the
        // browser.
        dialog.present(Some(&page.shell.chrome.window));

        // The script ends the sign-in itself, also once the dialog is closed: the steps are
        // read until it does, and shown while the dialog is there.
        let runtime = page.shell.products.runtime.clone();
        let (weak, shown) = (Rc::downgrade(page), Rc::downgrade(&sign_in));
        glib::spawn_future_local(async move {
            loop {
                let asked = Arc::clone(&session);
                let step = runtime
                    .spawn(async move { asked.next().await })
                    .await
                    .unwrap_or_else(|error| PluginSignInStep::Done {
                        error: Some(error.to_string()),
                    });
                let PluginSignInStep::Done { error } = step else {
                    if let Some(sign_in) = shown.upgrade() {
                        sign_in.show(&step);
                    }
                    continue;
                };
                if let Some(dialog) = shown.upgrade().and_then(|sign_in| sign_in.dialog.upgrade()) {
                    dialog.close();
                }
                if let (Some(page), Some(error)) = (weak.upgrade(), error) {
                    page.failed(error);
                }
                break;
            }
        });
    }

    /// Shows a step: its words, and what it offers beside Cancel.
    fn show(self: &Rc<Self>, step: &PluginSignInStep) {
        let (title, text, code, url) = match step {
            PluginSignInStep::Form { title, text, .. } => (title.as_str(), text.as_str(), None, ""),
            PluginSignInStep::Browser { url, text } => ("", text.as_str(), None, url.as_str()),
            PluginSignInStep::Code { code, url, text } => {
                ("", text.as_str(), Some(code.as_str()), url.as_str())
            }
            PluginSignInStep::Working | PluginSignInStep::Done { .. } => ("", "", None, ""),
        };
        let form = matches!(step, PluginSignInStep::Form { .. });
        self.text.set_label(text);
        self.text.set_visible(!text.is_empty());
        self.code.set_label(code.unwrap_or_default());
        self.code.set_visible(code.is_some());
        self.copy.set_visible(code.is_some());
        // All but a form wait for the script.
        self.busy.set_visible(!form);
        self.fields.set_visible(form);
        self.proceed.set_visible(form);
        if let Some(dialog) = self.dialog.upgrade() {
            if title.is_empty() {
                dialog.set_title(&self.view.shown.borrow().name);
            } else {
                dialog.set_title(title);
            }
            // A dialog forgets a default button once it is hidden: Continue is a form's again
            // each time one shows.
            if form {
                dialog.set_default_widget(Some(&self.proceed));
            }
        }
        self.open.set_visible(!url.is_empty());
        self.url.replace(url.to_owned());
        // A row that loses the keyboard as it is taken out hands over what was written in it:
        // what the person set is emptied after the rows are gone.
        self.fields.remove_all();
        self.drawn.take();
        self.values.take();
        if let PluginSignInStep::Form { fields, errors, .. } = step {
            self.show_form(fields, errors);
        }
        // The browser opens once for a step that asks for it.
        if let PluginSignInStep::Browser { url, .. } = step
            && self.opened.replace(url.clone()) != *url
        {
            self.launch();
        }
    }

    /// Draws a form's fields as the plugin's page draws its settings, each with what was wrong
    /// with it under it. What the person sets is held here until Continue.
    fn show_form(self: &Rc<Self>, fields: &[PluginField], errors: &[PluginFieldError]) {
        let mut drawn = Vec::new();
        for field in fields {
            let (weak, key) = (Rc::downgrade(self), field.key.clone());
            let hold = move |value| {
                if let Some(sign_in) = weak.upgrade() {
                    let mut values = sign_in.values.borrow_mut();
                    values.retain(|held| held.key != key);
                    values.push(PluginFormValue {
                        key: key.clone(),
                        value,
                    });
                }
            };
            let part = self.view.field_rows(field, hold, true);
            let rows = part.rows();
            for row in &rows {
                self.fields.append(row);
            }
            if let Some(error) = errors.iter().find(|error| error.key == field.key) {
                let resource = "preferences/plugin_field_error_row.ui";
                let builder = crate::ui_resource::builder(resource);
                crate::objects!(builder, resource, {
                    row: gtk::ListBoxRow,
                    text: gtk::Label,
                });
                text.set_label(&error.text);
                self.fields.append(&row);
                // It is read with the field it is about.
                if let Some(first) = rows.first() {
                    first.update_property(&[gtk::accessible::Property::Description(&error.text)]);
                }
            }
            drawn.push(part);
        }
        self.drawn.replace(drawn);
        // The keyboard goes to the form's first field.
        self.fields.child_focus(gtk::DirectionType::TabForward);
    }

    /// Continue: sends what the person set, and waits for what the script asks next.
    fn answer(self: &Rc<Self>) {
        let values = self.values.take();
        self.session.answer(values);
        self.show(&PluginSignInStep::Working);
    }

    /// Opens the address of the step that shows.
    fn launch(&self) {
        if let Some(page) = self.view.owner.upgrade() {
            page.launch(&self.url.borrow());
        }
    }
}

/// A group of a plugin's settings as it is drawn.
struct DrawnGroup {
    title: String,
    group: adw::PreferencesGroup,
    list: gtk::ListBox,
    fields: Vec<DrawnField>,
}

/// A field of a plugin's settings as it is drawn.
struct DrawnField {
    /// What the core said of it, or what it holds since its row sent what that row shows.
    field: PluginField,
    part: Part,
    /// Its row sent something the core may hold otherwise: it is drawn again.
    stale: bool,
}

/// The rows of a field.
enum Part {
    Rows(Vec<gtk::Widget>),
    Jobs(Vec<JobRow>),
    Pairs(Rc<PairRows>),
}

impl Part {
    fn rows(&self) -> Vec<gtk::Widget> {
        match self {
            Self::Rows(rows) => rows.clone(),
            Self::Jobs(rows) => rows.iter().map(|job| job.row.clone().upcast()).collect(),
            Self::Pairs(lines) => lines.rows(),
        }
    }
}

/// A job's row, kept while the job runs.
struct JobRow {
    id: u64,
    row: adw::ActionRow,
    progress: gtk::ProgressBar,
    stop: gtk::Button,
}

impl JobRow {
    fn show(&self, job: &PluginJob) {
        if self.row.title() != job.title {
            self.row.set_title(&job.title);
            self.progress
                .update_property(&[gtk::accessible::Property::Label(&job.title)]);
        }
        self.row.set_subtitle(&job.detail);
        match job.fraction {
            Some(fraction) => self.progress.set_fraction(fraction),
            // How far it is is not known: the bar moves each time the page is read.
            None => self.progress.pulse(),
        }
        self.stop.set_sensitive(!job.stopping);
    }
}

/// The rows of a pairs field: its label, a line for each pair and an empty one that adds the
/// next. They are kept while the pairs change, so what is being typed stays.
struct PairRows {
    heading: gtk::Widget,
    lines: RefCell<Vec<PairLine>>,
    /// The pairs the core holds.
    held: RefCell<Vec<PluginPair>>,
    name_label: String,
    value_label: String,
    send: Box<dyn Fn(PluginValue)>,
}

struct PairLine {
    row: adw::PreferencesRow,
    name: gtk::Entry,
    value: gtk::Entry,
    remove: gtk::Button,
}

impl PairRows {
    fn rows(&self) -> Vec<gtk::Widget> {
        std::iter::once(self.heading.clone())
            .chain((self.lines.borrow().iter()).map(|line| line.row.clone().upcast()))
            .collect()
    }

    /// Whether these rows draw `field`, which was `shown`, once they show its pairs.
    fn fits(&self, shown: &PluginField, field: &PluginField) -> bool {
        let but_pairs = |field: &PluginField| PluginField {
            kind: match &field.kind {
                PluginFieldKind::Pairs {
                    name_label,
                    value_label,
                    ..
                } => PluginFieldKind::Pairs {
                    pairs: Vec::new(),
                    name_label: name_label.clone(),
                    value_label: value_label.clone(),
                },
                other => other.clone(),
            },
            ..field.clone()
        };
        but_pairs(shown) == but_pairs(field)
    }

    /// Shows the pairs the core holds. An entry the keyboard is in keeps what is typed there.
    fn show(self: &Rc<Self>, pairs: &[PluginPair]) {
        self.held.replace(pairs.to_vec());
        let lines = pairs.len() + 1;
        let missing = lines.saturating_sub(self.lines.borrow().len());
        let added: Vec<PairLine> = (0..missing).map(|_| self.line()).collect();
        {
            let mut drawn = self.lines.borrow_mut();
            drawn.truncate(lines);
            drawn.extend(added);
        }
        for (at, line) in self.lines.borrow().iter().enumerate() {
            let (name, value) = pairs
                .get(at)
                .map_or(("", ""), |pair| (&pair.name, &pair.value));
            for (entry, text) in [(&line.name, name), (&line.value, value)] {
                if !holds_focus(entry) && entry.text() != text {
                    entry.set_text(text);
                }
            }
            // The empty line has nothing to take out.
            line.remove.set_visible(at < pairs.len());
            line.remove
                .update_property(&[gtk::accessible::Property::Label(&format!(
                    "{}: {name}",
                    tr("Remove")
                ))]);
        }
    }

    fn line(self: &Rc<Self>) -> PairLine {
        let resource = "preferences/plugin_pair_row.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            row: adw::PreferencesRow,
            name: gtk::Entry,
            value: gtk::Entry,
            remove: gtk::Button,
        });
        for (entry, label) in [(&name, &self.name_label), (&value, &self.value_label)] {
            entry.set_placeholder_text(Some(label));
            entry.update_property(&[gtk::accessible::Property::Label(label)]);
            // What was written is kept on Enter and when the entry is left.
            let weak = Rc::downgrade(self);
            entry.connect_activate(move |_| {
                if let Some(lines) = weak.upgrade() {
                    lines.commit(None);
                }
            });
            let focus = gtk::EventControllerFocus::new();
            let weak = Rc::downgrade(self);
            focus.connect_leave(move |_| {
                if let Some(lines) = weak.upgrade() {
                    lines.commit(None);
                }
            });
            entry.add_controller(focus);
        }
        let (weak, line) = (Rc::downgrade(self), row.downgrade());
        remove.connect_clicked(move |_| {
            if let (Some(lines), Some(line)) = (weak.upgrade(), line.upgrade()) {
                lines.commit(Some(&line));
            }
        });
        PairLine {
            row,
            name,
            value,
            remove,
        }
    }

    /// Sends the pairs as the lines hold them, all but the one of `without`, when they are not
    /// what the core holds. A line with no name is no pair.
    fn commit(&self, without: Option<&adw::PreferencesRow>) {
        let pairs: Vec<PluginPair> = (self.lines.borrow().iter())
            .filter(|line| Some(&line.row) != without)
            .map(|line| PluginPair {
                name: line.name.text().trim().to_owned(),
                value: line.value.text().to_string(),
            })
            .filter(|pair| !pair.name.is_empty())
            .collect();
        let changed = pairs != *self.held.borrow();
        if changed {
            (self.send)(PluginValue::Pairs { pairs });
        }
    }
}

/// The label and description of a field whose rows follow it.
fn heading_row(field: &PluginField) -> gtk::Widget {
    adw::ActionRow::builder()
        .title(&field.label)
        .subtitle(&field.description)
        .use_markup(false)
        .build()
        .upcast()
}

/// Hands what is written in `row` to `send`: once it is applied on a plugin's page, and as it
/// is typed in a form, where Enter presses the form's Continue.
fn send_written(row: &impl IsA<adw::EntryRow>, form: bool, send: impl Fn(PluginValue) + 'static) {
    let row = row.as_ref();
    let written = move |row: &adw::EntryRow| {
        send(PluginValue::Text {
            text: row.text().to_string(),
        })
    };
    if form {
        row.set_activates_default(true);
        row.connect_changed(written);
    } else {
        row.set_show_apply_button(true);
        row.connect_apply(written);
    }
}

/// Whether the keyboard is in `widget`.
fn holds_focus(widget: &impl IsA<gtk::Widget>) -> bool {
    let widget = widget.upcast_ref::<gtk::Widget>();
    (widget.root())
        .and_then(|root| root.focus())
        .is_some_and(|focus| focus == *widget || focus.is_ancestor(widget))
}

/// What a field holds once its row sent `value`, for the kinds whose row then shows just that.
/// Such a row is kept, with the keyboard where it is; any other is drawn from what the core
/// says.
fn holding(kind: &PluginFieldKind, value: &PluginValue) -> Option<PluginFieldKind> {
    let mut kind = kind.clone();
    match (&mut kind, value) {
        (PluginFieldKind::Toggle { on }, PluginValue::Toggle { on: set }) => *on = *set,
        (PluginFieldKind::Choice { chosen: held, .. }, PluginValue::Text { text })
        | (
            PluginFieldKind::Text {
                text: held,
                lines: false,
                ..
            },
            PluginValue::Text { text },
        )
        | (PluginFieldKind::ServerAddress { address: held }, PluginValue::Text { text })
        | (PluginFieldKind::Time { time: held }, PluginValue::Text { text }) => {
            held.clone_from(text);
        }
        (PluginFieldKind::Number { value: held, .. }, PluginValue::Number { value })
        | (PluginFieldKind::Duration { seconds: held, .. }, PluginValue::Number { value }) => {
            *held = *value;
        }
        (PluginFieldKind::Several { chosen, .. }, PluginValue::Several { chosen: set }) => {
            chosen.clone_from(set);
        }
        _ => return None,
    }
    Some(kind)
}

/// The decimals a number of steps of `step` is written with.
fn decimals(step: f64) -> usize {
    (0..6)
        .find(|&digits| {
            let scaled = step * 10f64.powi(digits);
            (scaled - scaled.round()).abs() < 1e-9
        })
        .unwrap_or(6) as usize
}

/// `value` on the nearest of the steps of `step` from `min` up to `max`.
fn on_step(value: f64, min: f64, max: f64, step: f64, digits: usize) -> f64 {
    let stepped = if step > 0.0 {
        min + ((value - min) / step).round() * step
    } else {
        value
    };
    let scale = 10f64.powi(digits as i32);
    ((stepped * scale).round() / scale).clamp(min, max)
}

/// Sends what `scale` is moved to: once it is let go when it is dragged, and at once when keys
/// move it. A plugin starts again with each value it is sent.
fn send_when_let_go(scale: &gtk::Scale, send: impl Fn(f64) + 'static) {
    let sent = Cell::new(scale.value());
    let settle = Rc::new(move |scale: &gtk::Scale| {
        let value = scale.value();
        if sent.replace(value) != value {
            send(value);
        }
    });
    let held = Rc::new(Cell::new(false));
    let (dragged, moved) = (Rc::clone(&held), Rc::clone(&settle));
    scale.connect_value_changed(move |scale| {
        if !dragged.get() {
            moved(scale);
        }
    });
    let events = gtk::EventControllerLegacy::new();
    events.set_propagation_phase(gtk::PropagationPhase::Capture);
    events.connect_event(move |events, event| {
        match event.event_type() {
            gtk::gdk::EventType::ButtonPress | gtk::gdk::EventType::TouchBegin => held.set(true),
            gtk::gdk::EventType::ButtonRelease
            | gtk::gdk::EventType::TouchEnd
            | gtk::gdk::EventType::TouchCancel
            | gtk::gdk::EventType::GrabBroken => {
                held.set(false);
                if let Some(scale) = events.widget().and_downcast::<gtk::Scale>() {
                    settle(&scale);
                }
            }
            _ => {}
        }
        glib::Propagation::Proceed
    });
    scale.add_controller(events);
}
