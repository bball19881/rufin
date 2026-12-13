//! The catalog's keys on GTK: a key with a modifier is the GTK action's accelerator, so menus
//! name it; a key without one is read by the window's key handler, which leaves it to a
//! focused text field.

use adw::prelude::*;
use gtk::{gdk, gio};
use rufin_core::playback::QueuePlacement;
use rufin_core::settings::shortcuts::{
    ALT, CONTROL, DigitRow, KeyCombo, KeyPlatform, PRIMARY, SHIFT, SUPER, ShortcutAction,
    TrackClick,
};

use super::Shell;

pub(crate) const PLATFORM: KeyPlatform = KeyPlatform::current();

/// The GTK action `action` runs; none for the ones the key handler runs on the focused
/// selection, and the playlist editor's moves.
pub(crate) fn gtk_action(action: ShortcutAction) -> Option<String> {
    use ShortcutAction as A;
    Some(match action {
        A::Preferences => "app.preferences".into(),
        A::ShowShortcuts => "app.show-shortcuts".into(),
        A::Quit => "app.quit".into(),
        A::CloseWindow => "window.close".into(),
        A::SelectionPlayNext
        | A::SelectionPlayLater
        | A::SelectionEditMetadata
        | A::SelectionAddToPlaylist
        | A::SelectionDownload
        | A::SelectionRemove
        | A::PlaylistMoveUp
        | A::PlaylistMoveDown
        | A::PlaylistMoveStart
        | A::PlaylistMoveEnd => return None,
        other => format!("win.{}", other.id()),
    })
}

/// The modifiers of a GDK key event, as the catalog writes them.
pub(crate) fn modifiers(state: gdk::ModifierType) -> u8 {
    let mut modifiers = 0;
    if cfg!(target_os = "macos") {
        if state.contains(gdk::ModifierType::META_MASK) {
            modifiers |= PRIMARY;
        }
        if state.contains(gdk::ModifierType::CONTROL_MASK) {
            modifiers |= CONTROL;
        }
    } else {
        if state.contains(gdk::ModifierType::CONTROL_MASK) {
            modifiers |= PRIMARY;
        }
        if state.contains(gdk::ModifierType::SUPER_MASK) {
            modifiers |= SUPER;
        }
    }
    if state.contains(gdk::ModifierType::ALT_MASK) {
        modifiers |= ALT;
    }
    if state.contains(gdk::ModifierType::SHIFT_MASK) {
        modifiers |= SHIFT;
    }
    modifiers
}

/// The pressed key as the catalog writes it.
pub(crate) fn pressed(key: gdk::Key, state: gdk::ModifierType) -> Option<KeyCombo> {
    Some(KeyCombo::new(modifiers(state), &key.name()?))
}

/// The action the pressed key runs in the window.
pub(crate) fn pressed_action(
    shell: &Shell,
    key: gdk::Key,
    state: gdk::ModifierType,
) -> Option<(ShortcutAction, KeyCombo)> {
    let combo = pressed(key, state)?;
    let action = shell
        .settings
        .current
        .borrow()
        .input
        .action_for(&combo, PLATFORM, false)?;
    Some((action, combo))
}

/// Where a click on a track puts it; none plays nothing.
pub(crate) fn click_placement(click: TrackClick) -> Option<QueuePlacement> {
    match click {
        TrackClick::Play => Some(QueuePlacement::Now),
        TrackClick::PlayNext => Some(QueuePlacement::Next),
        TrackClick::PlayLater => Some(QueuePlacement::Last),
        TrackClick::Nothing => None,
    }
}

pub(crate) fn activate(shell: &Shell, action: ShortcutAction) -> bool {
    gtk_action(action).is_some_and(|name| {
        gtk::prelude::WidgetExt::activate_action(&shell.chrome.window, &name, None).is_ok()
    })
}

/// Takes every key from the GTK actions, while a row of Controls listens for one;
/// `apply` gives them back.
pub(crate) fn suspend(shell: &Shell) {
    let application = &shell.chrome.application;
    for name in application.list_action_descriptions() {
        application.set_accels_for_action(&name, &[]);
    }
}

/// Gives every GTK action the key the settings hold.
pub(crate) fn apply(shell: &Shell) {
    let settings = shell.settings.current.borrow();
    let input = &settings.input;
    let application = &shell.chrome.application;
    for &action in ShortcutAction::ALL {
        let Some(name) = gtk_action(action) else {
            continue;
        };
        let accelerator = input
            .key(action, PLATFORM, false)
            .filter(|key| !key.is_plain())
            .map(|key| key.accelerator(PLATFORM));
        application.set_accels_for_action(
            &name,
            &accelerator.as_deref().into_iter().collect::<Vec<_>>(),
        );
    }
    for (row, action) in [
        (DigitRow::SidebarItems, "win.navigate-sidebar"),
        (DigitRow::Libraries, "win.select-source"),
    ] {
        let modifiers = input.digit_keys(row, PLATFORM).modifiers();
        for position in 1..=10_u32 {
            let name = gio::Action::print_detailed_name(action, Some(&position.to_variant()));
            let accelerator = modifiers.map(|modifiers| {
                KeyCombo {
                    modifiers,
                    key: (position % 10).to_string(),
                }
                .accelerator(PLATFORM)
            });
            application.set_accels_for_action(
                &name,
                &accelerator.as_deref().into_iter().collect::<Vec<_>>(),
            );
        }
    }
    let search = input
        .key(ShortcutAction::NavigateSearch, PLATFORM, false)
        .map(|key| key.accelerator(PLATFORM))
        .unwrap_or_default();
    shell.chrome.topbar.set_search_accelerator(&search);
    drop(settings);
    super::global_shortcuts::apply(shell);
}

thread_local! {
    /// Whether the row being activated was middle-clicked.
    static MIDDLE_CLICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the row being activated was middle-clicked, so it plays instead of opening.
pub(crate) fn middle_clicking() -> bool {
    MIDDLE_CLICK.get()
}

/// Activates a row that opens a page: a middle-click plays `target` with the middle-click's
/// choice instead.
pub(crate) fn open_or_play(
    shell: &Shell,
    target: Option<crate::widgets::selection::PlayTarget>,
    open: impl FnOnce(),
) {
    if !middle_clicking() {
        return open();
    }
    if let (Some(target), Some(placement)) = (target, track_placement(shell)) {
        crate::menus::media_menus::play_target(&shell.products, &target, placement, false);
    }
}

/// Where the track being activated goes: what a double-click (or Enter) does, or a
/// middle-click; none plays nothing.
pub(crate) fn track_placement(shell: &Shell) -> Option<QueuePlacement> {
    let input = &shell.settings.current.borrow().input;
    click_placement(if middle_clicking() {
        input.track_middle_click
    } else {
        input.track_activation
    })
}

/// Lets a middle-click on a row of `view` activate it, with the middle-click's choice.
pub(crate) fn install_middle_click(view: &impl IsA<gtk::Widget>, shell: &std::rc::Rc<Shell>) {
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_MIDDLE);
    let shell = std::rc::Rc::downgrade(shell);
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(shell) = shell.upgrade() else {
            return;
        };
        if shell.settings.current.borrow().input.track_middle_click == TrackClick::Nothing {
            return;
        }
        let Some(picked) = gesture
            .widget()
            .and_then(|view| view.pick(x, y, gtk::PickFlags::DEFAULT))
        else {
            return;
        };
        let Some(list) = [gtk::ListView::static_type(), gtk::GridView::static_type()]
            .into_iter()
            .find_map(|kind| picked.ancestor(kind))
        else {
            return;
        };
        // The row is the list's own child: a column view's cells select nothing themselves.
        let mut row = picked;
        while let Some(parent) = row.parent().filter(|parent| *parent != list) {
            row = parent;
        }
        // The row selects itself, and the list activates what is then selected. A row that
        // can't be selected (a header, a row of cards) plays nothing.
        if row
            .activate_action("listitem.select", Some(&(false, false).to_variant()))
            .is_err()
            || !row.state_flags().contains(gtk::StateFlags::SELECTED)
        {
            return;
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let Some(position) = list
            .property::<Option<gtk::SelectionModel>>("model")
            .map(|model| model.selection())
            .filter(|selected| !selected.is_empty())
            .map(|selected| selected.minimum())
        else {
            return;
        };
        MIDDLE_CLICK.set(true);
        let _ = row.activate_action("list.activate-item", Some(&position.to_variant()));
        MIDDLE_CLICK.set(false);
    });
    view.add_controller(click);
}

/// Lets a middle-click on `row` run `play` with the middle-click's choice.
pub(crate) fn install_row_middle_click(
    row: &impl IsA<gtk::Widget>,
    shell: std::rc::Weak<Shell>,
    play: impl Fn(&Shell, QueuePlacement) + 'static,
) {
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_MIDDLE);
    click.connect_pressed(move |gesture, _, _, _| {
        let Some(shell) = shell.upgrade() else {
            return;
        };
        MIDDLE_CLICK.set(true);
        let placement = track_placement(&shell);
        MIDDLE_CLICK.set(false);
        if let Some(placement) = placement {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            play(&shell, placement);
        }
    });
    row.add_controller(click);
}
