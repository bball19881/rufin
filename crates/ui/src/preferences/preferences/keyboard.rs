//! Controls: what a click on a track does, and every action's key. A row listens for
//! keys when clicked and saves the first complete combination at once; its look and its clear
//! button's slide are GNOME Settings' shortcut rows'.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk;
use localization::{tr, tr_with};
use rufin_core::settings::shortcuts::{
    DigitKeys, DigitRow, KeyCombo, KeyPlatform, ShortcutAction, ShortcutGroup, TrackClick,
};

use crate::shell::shell::Shell;
use crate::shell::shell::global_shortcuts::{self, GlobalKind};
use crate::shell::shell::shortcuts::{self, PLATFORM};
use crate::widgets::feedback::Notice;

/// How a key reads in a sentence: caps joined as the platform writes them.
pub(crate) fn key_text(combo: &KeyCombo) -> String {
    let caps: Vec<String> = combo.caps(PLATFORM).iter().map(|cap| tr(cap)).collect();
    caps.join(if PLATFORM == KeyPlatform::Mac {
        ""
    } else {
        "+"
    })
}

fn digit_keys_title(keys: DigitKeys) -> String {
    let mut caps = keys.caps(PLATFORM);
    if caps.pop().is_none() {
        return tr("Off");
    }
    let caps: Vec<String> = caps.iter().map(|cap| tr(cap)).collect();
    caps.join(if PLATFORM == KeyPlatform::Mac {
        ""
    } else {
        "+"
    })
}

/// Every row's words, for the preferences search: a row is found by its name or its key.
pub(super) fn search_items(shell: &Shell, add: &mut dyn FnMut(String, &str, &str)) {
    for row in shell.settings.persistence.shortcut_rows(PLATFORM, false) {
        let key = row.key.as_ref().map(key_text).unwrap_or_default();
        add(tr(&row.title), &key, &tr(row.group.title()));
    }
    for row in DigitRow::ALL {
        add(tr(row.title()), "", &tr(ShortcutGroup::Navigation.title()));
    }
    let global = tr("Global shortcuts");
    match shell.desktop.global_keys.kind() {
        GlobalKind::Unavailable => {}
        GlobalKind::Portal { bound: false, .. } => add(tr("Use global shortcuts"), "", &global),
        GlobalKind::Portal { .. } | GlobalKind::Owned => {
            for row in shell.settings.persistence.shortcut_rows(PLATFORM, true) {
                let key = row.key.as_ref().map(key_text).unwrap_or_default();
                add(tr(&row.title), &key, &global);
            }
        }
    }
}

/// The actions that can have a key in the background, in the catalog's order.
fn global_actions() -> Vec<ShortcutAction> {
    ShortcutAction::ALL
        .iter()
        .copied()
        .filter(|action| action.can_be_global())
        .collect()
}

/// The desktop's words for a key, with the raw GTK accelerators GNOME's portal writes ("Press
/// <Control>l") shown as GTK labels them.
fn trigger_text(trigger: &str) -> String {
    trigger
        .split(' ')
        .map(|word| {
            word.starts_with('<')
                .then(|| gtk::accelerator_parse(word))
                .flatten()
                .map(|(key, modifiers)| gtk::accelerator_get_label(key, modifiers).to_string())
                .unwrap_or_else(|| word.to_string())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A row's suffix: its key as text, or Disabled.
fn key_label() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.set_xalign(1.0);
    label.add_css_class("dim-label");
    label
}

fn edit_icon() -> gtk::Image {
    let icon = gtk::Image::from_icon_name("rufin-document-edit-symbolic");
    icon.set_margin_start(6);
    icon
}

struct KeyRow {
    action: ShortcutAction,
    /// A key that works while Rufin is in the background, where Rufin owns it.
    global: bool,
    label: gtk::Label,
    clear: gtk::Revealer,
}

struct KeyboardPage {
    shell: Rc<Shell>,
    rows: RefCell<Vec<KeyRow>>,
    /// The row listening for keys, by its place in `rows`.
    listening: Cell<Option<usize>>,
    digits: RefCell<Vec<(DigitRow, adw::ComboRow)>>,
    /// Whether the page is showing the settings, so a row's own notify writes nothing.
    showing: Cell<bool>,
    global: adw::PreferencesGroup,
    /// The global group's rows while the desktop owns the keys.
    portal_rows: RefCell<Vec<gtk::Widget>>,
    /// The desktop's key for each action, or Disabled.
    portal_triggers: RefCell<Vec<(ShortcutAction, gtk::Label)>>,
    shown_kind: Cell<Option<GlobalKind>>,
}

pub(super) fn page(shell: &Rc<Shell>) -> gtk::Widget {
    let resource = "preferences/keyboard.ui";
    let builder = crate::ui_resource::builder(resource);
    crate::objects!(builder, resource, {
        page: adw::PreferencesPage,
        track_activation_row: adw::ComboRow,
        track_middle_click_row: adw::ComboRow,
        type_to_search_row: adw::SwitchRow,
    });
    let state = Rc::new(KeyboardPage {
        shell: Rc::clone(shell),
        rows: RefCell::new(Vec::new()),
        listening: Cell::new(None),
        digits: RefCell::new(Vec::new()),
        showing: Cell::new(false),
        global: adw::PreferencesGroup::new(),
        portal_rows: RefCell::new(Vec::new()),
        portal_triggers: RefCell::new(Vec::new()),
        shown_kind: Cell::new(None),
    });
    bind_click(shell, &track_activation_row, false);
    bind_click(shell, &track_middle_click_row, true);
    shell.settings.bind_switch(
        &type_to_search_row,
        "type to search setting",
        |settings| &mut settings.type_to_search_enabled,
        |_| {},
    );
    state.global.set_title(&tr("Global shortcuts"));
    page.add(&state.global);
    for group in ShortcutGroup::ALL {
        page.add(&state.group(group));
    }
    state.install_capture(&page);
    state.show();
    let shown = Rc::downgrade(&state);
    shell.desktop.global_keys.connect_changed(move || {
        if let Some(state) = shown.upgrade() {
            state.show();
        }
    });
    let shown = Rc::downgrade(&state);
    shell.settings.refresh_while_mapped(&page, move |_| {
        if let Some(state) = shown.upgrade() {
            state.show();
        }
    });
    page.upcast()
}

/// Shows what a double-click on a track (or with `middle`, a middle-click on an item) does
/// and saves each choice.
fn bind_click(shell: &Rc<Shell>, row: &adw::ComboRow, middle: bool) {
    let titles: Vec<String> = TrackClick::ALL
        .iter()
        .map(|click| tr(click.title()))
        .collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
    row.set_model(Some(&gtk::StringList::new(&titles)));
    let read = move |input: &rufin_core::settings::shortcuts::InputSettings| {
        let click = if middle {
            input.track_middle_click
        } else {
            input.track_activation
        };
        TrackClick::ALL
            .iter()
            .position(|shown| *shown == click)
            .unwrap_or(0) as u32
    };
    row.set_selected(read(&shell.settings.current.borrow().input));
    let shown = row.downgrade();
    shell.settings.refresh_while_mapped(row, move |settings| {
        if let Some(row) = shown.upgrade() {
            let selected = read(&settings.input);
            if row.selected() != selected {
                row.set_selected(selected);
            }
        }
    });
    let weak = Rc::downgrade(shell);
    row.connect_selected_notify(move |row| {
        let (Some(shell), Some(&click)) =
            (weak.upgrade(), TrackClick::ALL.get(row.selected() as usize))
        else {
            return;
        };
        if read(&shell.settings.current.borrow().input) == row.selected() {
            return;
        }
        let persistence = &shell.settings.persistence;
        let saved = if middle {
            persistence.set_track_middle_click(click)
        } else {
            persistence.set_track_activation(click)
        };
        if let Err(error) = saved {
            tracing::warn!(%error, "could not save the track click");
        }
        shell.settings.sync();
    });
}

impl KeyboardPage {
    /// The global group for who owns the background keys: Rufin's own rows, or the desktop's
    /// keys with its Set Up and Change.
    fn show_global(self: &Rc<Self>) {
        let keys = &self.shell.desktop.global_keys;
        let kind = keys.kind();
        if self.shown_kind.replace(Some(kind)) != Some(kind) {
            self.build_global(kind);
        }
        for (action, label) in self.portal_triggers.borrow().iter() {
            label.set_label(
                &keys
                    .trigger(*action)
                    .map(|trigger| trigger_text(&trigger))
                    .unwrap_or_else(|| tr("Disabled")),
            );
        }
    }

    fn build_global(self: &Rc<Self>, kind: GlobalKind) {
        for row in self.portal_rows.take() {
            self.global.remove(&row);
        }
        self.portal_triggers.borrow_mut().clear();
        self.global.set_header_suffix(None::<&gtk::Widget>);
        self.global.set_visible(kind != GlobalKind::Unavailable);
        self.global.set_description(Some(&tr(
            "Buttons that work even when Rufin is not focused",
        )));
        match kind {
            GlobalKind::Unavailable => {}
            GlobalKind::Owned => {
                let reset = gtk::Button::with_label(&tr("Reset"));
                reset.set_tooltip_text(Some(&tr("Reset to defaults")));
                reset.set_valign(gtk::Align::End);
                reset.add_css_class("destructive-action");
                self.global.set_header_suffix(Some(&reset));
                let weak = Rc::downgrade(self);
                self.shell.settings.bind_section_reset(
                    &self.global,
                    &reset,
                    rufin_core::settings::SettingsSection::GlobalShortcuts,
                    move || {
                        if let Some(state) = weak.upgrade() {
                            state.changed();
                        }
                    },
                );
                for action in global_actions() {
                    self.global.add(&self.key_row(action, true));
                }
            }
            GlobalKind::Portal {
                bound,
                configurable,
            } => {
                let mut rows = self.portal_rows.borrow_mut();
                if !bound {
                    let row = adw::ActionRow::builder()
                        .title(tr("Use global shortcuts"))
                        .subtitle(tr("Your desktop asks which keys to use"))
                        .build();
                    let set_up = gtk::Button::with_label(&tr("Set Up"));
                    set_up.set_valign(gtk::Align::Center);
                    set_up.add_css_class("suggested-action");
                    let shell = Rc::downgrade(&self.shell);
                    set_up.connect_clicked(move |button| {
                        if let Some(shell) = shell.upgrade() {
                            global_shortcuts::set_up(&shell, button.upcast_ref());
                        }
                    });
                    row.add_suffix(&set_up);
                    row.set_activatable_widget(Some(&set_up));
                    self.global.add(&row);
                    rows.push(row.upcast());
                    return;
                }
                if configurable {
                    let change = gtk::Button::with_label(&tr("Change"));
                    change.set_valign(gtk::Align::End);
                    let shell = Rc::downgrade(&self.shell);
                    change.connect_clicked(move |button| {
                        if let Some(shell) = shell.upgrade() {
                            global_shortcuts::configure(&shell, button.upcast_ref());
                        }
                    });
                    self.global.set_header_suffix(Some(&change));
                }
                for action in global_actions() {
                    let row = adw::ActionRow::builder()
                        .title(tr(action.title()))
                        .activatable(configurable)
                        .build();
                    let trigger = key_label();
                    row.add_suffix(&trigger);
                    if configurable {
                        row.add_suffix(&edit_icon());
                    }
                    self.portal_triggers.borrow_mut().push((action, trigger));
                    let shell = Rc::downgrade(&self.shell);
                    row.connect_activated(move |row| {
                        if let Some(shell) = shell.upgrade() {
                            global_shortcuts::configure(&shell, row.upcast_ref());
                        }
                    });
                    self.global.add(&row);
                    rows.push(row.upcast());
                }
            }
        }
    }

    fn group(self: &Rc<Self>, group: ShortcutGroup) -> adw::PreferencesGroup {
        let widget = adw::PreferencesGroup::new();
        widget.set_title(&tr(group.title()));
        let reset = gtk::Button::with_label(&tr("Reset"));
        reset.set_tooltip_text(Some(&tr("Reset to defaults")));
        reset.set_valign(gtk::Align::End);
        reset.add_css_class("destructive-action");
        widget.set_header_suffix(Some(&reset));
        let weak = Rc::downgrade(self);
        self.shell
            .settings
            .bind_section_reset(&widget, &reset, group.section(), move || {
                if let Some(state) = weak.upgrade() {
                    state.changed();
                }
            });
        for &action in ShortcutAction::ALL
            .iter()
            .filter(|action| action.group() == group)
        {
            widget.add(&self.key_row(action, false));
        }
        if group == ShortcutGroup::Navigation {
            for row in DigitRow::ALL {
                widget.add(&self.digit_row(row));
            }
        }
        widget
    }

    fn key_row(self: &Rc<Self>, action: ShortcutAction, global: bool) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .title(tr(action.title()))
            .activatable(true)
            .build();
        let label = key_label();
        let clear_button = gtk::Button::from_icon_name("rufin-edit-clear-symbolic");
        clear_button.set_tooltip_text(Some(&tr("Remove Shortcut")));
        clear_button.set_valign(gtk::Align::Center);
        clear_button.add_css_class("flat");
        clear_button.add_css_class("circular");
        let clear = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideRight)
            .child(&clear_button)
            .build();
        row.add_suffix(&label);
        row.add_suffix(&clear);
        row.add_suffix(&edit_icon());
        let index = self.rows.borrow().len();
        let weak = Rc::downgrade(self);
        row.connect_activated(move |_| {
            if let Some(state) = weak.upgrade() {
                state.listen(index);
            }
        });
        let weak = Rc::downgrade(self);
        clear_button.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                state.save(index, None);
            }
        });
        self.rows.borrow_mut().push(KeyRow {
            action,
            global,
            label,
            clear,
        });
        row
    }

    fn digit_row(self: &Rc<Self>, digits: DigitRow) -> adw::ComboRow {
        let row = adw::ComboRow::builder().title(tr(digits.title())).build();
        let titles: Vec<String> = DigitKeys::ALL.into_iter().map(digit_keys_title).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        row.set_model(Some(&gtk::StringList::new(&titles)));
        let weak = Rc::downgrade(self);
        row.connect_selected_notify(move |row| {
            let (Some(state), Some(&keys)) =
                (weak.upgrade(), DigitKeys::ALL.get(row.selected() as usize))
            else {
                return;
            };
            if state.showing.get() {
                return;
            }
            if let Err(error) = state
                .shell
                .settings
                .persistence
                .set_digit_keys(digits, keys, PLATFORM)
            {
                tracing::warn!(%error, "could not save the digit keys");
            }
            state.changed();
        });
        self.digits.borrow_mut().push((digits, row.clone()));
        row
    }

    /// Shows the saved keys.
    fn show(self: &Rc<Self>) {
        self.show_global();
        self.showing.set(true);
        let persistence = &self.shell.settings.persistence;
        let shown = persistence.shortcut_rows(PLATFORM, false);
        let shown_global = persistence.shortcut_rows(PLATFORM, true);
        let listening = self.listening.get();
        for (index, row) in self.rows.borrow().iter().enumerate() {
            let shown = if row.global { &shown_global } else { &shown };
            let key = shown
                .iter()
                .find(|shown| shown.action == row.action)
                .and_then(|shown| shown.key.as_ref());
            let is_listening = listening == Some(index);
            row.label.set_label(&if is_listening {
                tr("Press keys")
            } else {
                key.map(key_text).unwrap_or_else(|| tr("Disabled"))
            });
            if is_listening {
                row.label.remove_css_class("dim-label");
                row.label.add_css_class("accent");
            } else {
                row.label.remove_css_class("accent");
                row.label.add_css_class("dim-label");
            }
            row.clear.set_reveal_child(!is_listening && key.is_some());
        }
        for (digits, row) in self.digits.borrow().iter() {
            let keys = self
                .shell
                .settings
                .persistence
                .digit_keys(*digits, PLATFORM);
            let selected = DigitKeys::ALL
                .iter()
                .position(|shown| *shown == keys)
                .unwrap_or(0);
            row.set_selected(selected as u32);
        }
        self.showing.set(false);
    }

    /// After a write: the window takes the new keys and the page shows them.
    fn changed(self: &Rc<Self>) {
        self.shell.settings.sync();
        shortcuts::apply(&self.shell);
        self.show();
    }

    fn listen(self: &Rc<Self>, index: usize) {
        match self.listening.replace(Some(index)) {
            // A second click on the listening row stops it.
            Some(listening) if listening == index => return self.stop(),
            Some(_) => {}
            // The window's own keys would run their actions instead of reaching the row.
            None => shortcuts::suspend(&self.shell),
        }
        self.show();
    }

    fn stop(self: &Rc<Self>) {
        if self.listening.take().is_some() {
            shortcuts::apply(&self.shell);
            self.show();
        }
    }

    fn install_capture(self: &Rc<Self>, page: &adw::PreferencesPage) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        // The page keeps its state alive: its key controller holds it, and the rest hold it weakly.
        let page_state = Rc::clone(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let page = &page_state;
            let Some(index) = page.listening.get() else {
                return gtk::glib::Propagation::Proceed;
            };
            let modifiers = shortcuts::modifiers(state);
            match key {
                gdk::Key::Escape if modifiers == 0 => page.stop(),
                gdk::Key::BackSpace if modifiers == 0 => page.save(index, None),
                _ => {
                    // Only modifiers so far, or a key that moves through the page, keeps
                    // listening.
                    if let Some(name) = key.name()
                        && let Ok(combo) = KeyCombo::from_press(modifiers, &name)
                    {
                        page.save(index, Some(combo));
                    }
                }
            }
            gtk::glib::Propagation::Stop
        });
        page.add_controller(keys);
        let weak = Rc::downgrade(self);
        page.connect_unmap(move |_| {
            if let Some(state) = weak.upgrade() {
                state.stop();
            }
        });
    }

    /// Saves row `index`'s key (none removes it) and names what the key was taken from.
    fn save(self: &Rc<Self>, index: usize, combo: Option<KeyCombo>) {
        let Some((action, global)) = self
            .rows
            .borrow()
            .get(index)
            .map(|row| (row.action, row.global))
        else {
            return;
        };
        let persistence = &self.shell.settings.persistence;
        let holder = combo
            .clone()
            .and_then(|combo| persistence.shortcut_holder(action, combo, PLATFORM, global));
        if self.listening.take().is_some() {
            shortcuts::apply(&self.shell);
        }
        if let Err(error) = persistence.set_shortcut(action, combo.clone(), PLATFORM, global) {
            tracing::warn!(%error, "could not save the shortcut");
        }
        self.changed();
        if let (Some(combo), Some(holder)) = (combo, holder) {
            self.shell.control_feedback.show(Notice::message(tr_with(
                "{key} moved here from “{action}”",
                &[("key", &key_text(&combo)), ("action", &tr(&holder))],
            )));
        }
    }
}
