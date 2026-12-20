use crate::player::outputs::{select_next_audio_output, select_previous_audio_output};
use crate::player::playback_settings::{choose_transition_mode, transition_mode_label};
use std::rc::Rc;

use adw::prelude::*;
use app_identity::{APP_ID, DISPLAY_NAME};
use gtk::{gio, glib};
use playback::PlaybackTransitionMode;
use rufin_core::playback::QueuePlacement;

use crate::preferences::preferences::present_preferences_dialog;
use crate::preferences::preferences::source::selector::install_source_menu_actions;
use crate::shell::player::play_saved_mix;
use crate::widgets::popup::present_light_dismiss_dialog;
use localization::{TRANSLATOR_CREDITS, tr, tr_with};

use super::{Shell, layout, navigation};

const KEY_SEEK_MILLIS: i64 = 10_000;

pub(crate) fn connect_shell_actions(shell: &Rc<Shell>) {
    install_window_actions(shell);
    install_application_actions(shell);
    install_platform_menu(shell);
    super::shortcuts::apply(shell);
    super::global_shortcuts::start(shell);
    navigation::install_mouse_history_buttons(shell);
    layout::connect_shell_layout(shell);
}

pub(crate) fn install_window_actions(shell: &Rc<Shell>) {
    add_window_action(shell, "listening-overview", {
        let shell = Rc::clone(shell);
        move || shell.open_activity(None, None)
    });
    install_source_menu_actions(shell);
    add_window_action(shell, "import-playlist", {
        let shell = Rc::clone(shell);
        move || shell.import_playlist_dialog()
    });

    add_window_action(shell, "new-playlist-folder", {
        let shell = Rc::clone(shell);
        move || shell.new_playlist_folder_dialog()
    });

    add_window_action(shell, "new-playlist", {
        let shell = Rc::clone(shell);
        move || shell.new_playlist_dialog()
    });

    add_window_action(shell, "new-smart-playlist", {
        let shell = Rc::clone(shell);
        move || shell.new_smart_playlist_dialog()
    });

    let go_back = gio::SimpleAction::new("go-back", None);
    let go_back_shell = Rc::clone(shell);
    go_back.connect_activate(move |_, _| go_back_shell.go_back());
    shell.chrome.window.add_action(&go_back);

    let go_forward = gio::SimpleAction::new("go-forward", None);
    let go_forward_shell = Rc::clone(shell);
    go_forward.connect_activate(move |_, _| go_forward_shell.go_forward());
    shell.chrome.window.add_action(&go_forward);

    add_window_action(shell, "troubleshooting", {
        let shell = Rc::clone(shell);
        move || super::diagnostics::present_diagnostics(&shell)
    });

    add_window_action(shell, "toggle-left-sidebar", {
        let shell = Rc::clone(shell);
        move || shell.toggle_active_left_sidebar_size()
    });

    add_window_action(shell, "toggle-private-mode", {
        let shell = Rc::clone(shell);
        move || {
            let enabled = !shell.settings.current.borrow().application.private_mode;
            shell.set_private_mode(enabled);
            if shell.settings.current.borrow().application.private_mode == enabled {
                shell
                    .control_feedback
                    .show_control_feedback_toast(if enabled {
                        tr("Private mode is on")
                    } else {
                        tr("Private mode is off")
                    });
            }
        }
    });

    add_window_action(shell, "toggle-offline", {
        let shell = Rc::clone(shell);
        move || toggle_offline(&shell)
    });

    let fullscreen = gio::SimpleAction::new("toggle-fullscreen", None);
    let fullscreen_shell = Rc::clone(shell);
    fullscreen.connect_activate(move |_, _| {
        if fullscreen_shell.chrome.window.is_fullscreen() {
            fullscreen_shell.chrome.window.unfullscreen();
        } else {
            fullscreen_shell.chrome.window.fullscreen();
        }
    });
    shell.chrome.window.add_action(&fullscreen);

    add_window_action(shell, "play-pause", {
        let transport = shell.products.playback.clone();
        move || transport.play_pause()
    });
    let navigate_sidebar =
        gio::SimpleAction::new("navigate-sidebar", Some(glib::VariantTy::UINT32));
    let navigate_shell = Rc::clone(shell);
    navigate_sidebar.connect_activate(move |_, parameter| {
        let Some(position) = parameter.and_then(|position| position.get::<u32>()) else {
            return;
        };
        if let Some(route) =
            navigation::sidebar_route_at_position(&navigate_shell, position as usize)
        {
            navigate_shell.navigate(route);
        }
    });
    shell.chrome.window.add_action(&navigate_sidebar);
    add_window_action(shell, "previous-track", {
        let transport = shell.products.playback.clone();
        move || transport.previous()
    });
    add_window_action(shell, "next-track", {
        let transport = shell.products.playback.clone();
        move || transport.next()
    });
    add_window_action(shell, "seek-backward", {
        let shell = Rc::clone(shell);
        move || shell.products.playback.seek_by(-KEY_SEEK_MILLIS)
    });
    add_window_action(shell, "seek-forward", {
        let shell = Rc::clone(shell);
        move || shell.products.playback.seek_by(KEY_SEEK_MILLIS)
    });
    add_window_action(shell, "toggle-shuffle", {
        let shell = Rc::clone(shell);
        move || shell.products.playback.toggle_shuffle()
    });
    add_window_action(shell, "cycle-repeat", {
        let shell = Rc::clone(shell);
        move || cycle_repeat_shortcut(&shell)
    });
    add_window_action(shell, "focus-search", {
        let shell = Rc::clone(shell);
        move || shell.focus_current_route_search()
    });
    add_window_action(shell, "navigate-search", {
        let shell = Rc::clone(shell);
        move || shell.focus_topbar_search()
    });
    add_window_action(shell, "cycle-layout", {
        let shell = Rc::clone(shell);
        move || shell.cycle_current_route_layout()
    });
    add_window_action(shell, "cycle-tabs", {
        let shell = Rc::clone(shell);
        move || shell.cycle_current_route_tabs()
    });
    add_window_action(shell, "toggle-favorite", {
        let shell = Rc::clone(shell);
        move || shell.toggle_current_track_favorite()
    });
    add_window_action(shell, "toggle-auto-dj", {
        let shell = Rc::clone(shell);
        move || toggle_auto_dj_shortcut(&shell)
    });
    add_window_action(shell, "clear-queue", {
        let shell = Rc::clone(shell);
        move || shell.player_ui.clear_queue()
    });
    add_window_action(shell, "play-mix", {
        let shell = Rc::clone(shell);
        move || play_saved_mix(&shell, QueuePlacement::Now)
    });
    add_window_action(shell, "play-mix-next", {
        let shell = Rc::clone(shell);
        move || play_saved_mix(&shell, QueuePlacement::Next)
    });
    add_window_action(shell, "play-mix-later", {
        let shell = Rc::clone(shell);
        move || play_saved_mix(&shell, QueuePlacement::Last)
    });
    add_window_action(shell, "crossfade-off", {
        let shell = Rc::clone(shell);
        move || set_transition_mode_shortcut(&shell, PlaybackTransitionMode::Off)
    });
    add_window_action(shell, "crossfade-fixed", {
        let shell = Rc::clone(shell);
        move || set_transition_mode_shortcut(&shell, PlaybackTransitionMode::Fixed)
    });
    // Not A: Control+Shift+A unselects all in GTK's lists.
    add_window_action(shell, "crossfade-adaptive", {
        let shell = Rc::clone(shell);
        move || set_transition_mode_shortcut(&shell, PlaybackTransitionMode::Adaptive)
    });
    add_window_action(shell, "mute", {
        let shell = Rc::clone(shell);
        move || toggle_mute_shortcut(&shell)
    });
    add_window_action(shell, "volume-up", {
        let shell = Rc::clone(shell);
        move || adjust_volume(&shell, 1.0)
    });
    add_window_action(shell, "volume-down", {
        let shell = Rc::clone(shell);
        move || adjust_volume(&shell, -1.0)
    });
    add_window_action(shell, "previous-audio-output", {
        let shell = Rc::clone(shell);
        move || select_previous_audio_output(&shell)
    });
    add_window_action(shell, "next-audio-output", {
        let shell = Rc::clone(shell);
        move || select_next_audio_output(&shell)
    });
    add_window_action(shell, "toggle-queue", {
        let shell = Rc::clone(shell);
        move || shell.toggle_right_panel()
    });
    add_window_action(shell, "show-visualizer-panel", {
        let shell = Rc::clone(shell);
        move || shell.set_right_panel_media_visibility(false, true)
    });
    add_window_action(shell, "show-lyrics-panel", {
        let shell = Rc::clone(shell);
        move || shell.set_right_panel_media_visibility(true, false)
    });
    add_window_action(shell, "show-visualizer-lyrics-panel", {
        let shell = Rc::clone(shell);
        move || shell.set_right_panel_media_visibility(true, true)
    });
    add_window_action(shell, "toggle-lyrics", {
        let shell = Rc::clone(shell);
        move || shell.toggle_lyrics_panel()
    });
    add_window_action(shell, "refresh-library", {
        let shell = Rc::clone(shell);
        move || refresh_selected_library(&shell)
    });
    // F, a plain key like M for mute: the window's key handler runs it where no text is typed.
    add_window_action(shell, "toggle-fullscreen-player", {
        let shell = Rc::clone(shell);
        move || {
            shell.close_activity();
            shell.player_ui.toggle_fullscreen_player();
        }
    });
    add_window_action(shell, "show-primary-menu", {
        let shell = Rc::clone(shell);
        move || navigation::popup_primary_menu(&shell)
    });
    add_window_action(shell, "show-release-notes", {
        let shell = Rc::clone(shell);
        move || shell.present_release_notes()
    });
}

fn install_application_actions(shell: &Rc<Shell>) {
    let preferences = gio::SimpleAction::new("preferences", None);
    let preferences_shell = Rc::downgrade(shell);
    preferences.connect_activate(move |_, _| {
        if let Some(shell) = preferences_shell.upgrade() {
            present_preferences_dialog(&shell);
        }
    });
    shell.chrome.application.add_action(&preferences);

    let shortcuts = gio::SimpleAction::new("show-shortcuts", None);
    let shortcuts_shell = Rc::downgrade(shell);
    shortcuts.connect_activate(move |_, _| {
        if let Some(shell) = shortcuts_shell.upgrade() {
            show_shortcuts_dialog(&shell);
        }
    });
    shell.chrome.application.add_action(&shortcuts);

    let about = gio::SimpleAction::new("about", None);
    let about_shell = Rc::downgrade(shell);
    about.connect_activate(move |_, _| {
        if let Some(shell) = about_shell.upgrade() {
            show_about_dialog(&shell);
        }
    });
    shell.chrome.application.add_action(&about);
}

#[cfg(target_os = "macos")]
fn install_platform_menu(shell: &Shell) {
    shell
        .chrome
        .application
        .set_menubar(Some(&menu_bar_model()));
}

/// A command the menus name.
pub(super) struct Command {
    pub label: String,
    pub icon: Option<String>,
    pub action: String,
    pub target: Option<glib::Variant>,
}

/// The commands of the primary menu, then the menu bar's, each once. Search and the sidebar's
/// places are the command center's own rows.
pub(super) fn commands(shell: &Rc<Shell>) -> Vec<Command> {
    fn collect(model: &gio::MenuModel, commands: &mut Vec<Command>) {
        for index in 0..model.n_items() {
            for link in ["section", "submenu"] {
                if let Some(linked) = model.item_link(index, link) {
                    collect(&linked, commands);
                }
            }
            let text = |attribute: &str| {
                model
                    .item_attribute_value(index, attribute, Some(glib::VariantTy::STRING))
                    .and_then(|value| value.get::<String>())
            };
            let (Some(label), Some(action)) = (text("label"), text("action")) else {
                continue;
            };
            if !(action.starts_with("win.") || action.starts_with("app."))
                || matches!(
                    action.as_str(),
                    "win.navigate-search" | "win.navigate-sidebar" | "win.show-primary-menu"
                )
                || commands.iter().any(|command| command.action == action)
            {
                continue;
            }
            commands.push(Command {
                label,
                icon: model
                    .item_attribute_value(index, "icon", None)
                    .and_then(|icon| gio::Icon::deserialize(&icon))
                    .and_then(|icon| icon.downcast::<gio::ThemedIcon>().ok())
                    .and_then(|icon| icon.names().first().map(ToString::to_string)),
                target: model.item_attribute_value(index, "target", None),
                action,
            });
        }
    }
    let primary = gio::Menu::new();
    navigation::replace_primary_menu_model(&primary, shell);
    let mut commands = Vec::new();
    collect(primary.upcast_ref(), &mut commands);
    collect(menu_bar_model().upcast_ref(), &mut commands);
    commands
}

/// The menu bar macOS shows; its entries are also the command center's commands.
fn menu_bar_model() -> gio::Menu {
    let menu = gio::Menu::new();

    let edit = gio::Menu::new();
    append_macos_menu_section(
        &edit,
        &[(tr("Undo"), "text.undo"), (tr("Redo"), "text.redo")],
    );
    append_macos_menu_section(
        &edit,
        &[
            (tr("Cut"), "clipboard.cut"),
            (tr("Copy"), "clipboard.copy"),
            (tr("Paste"), "clipboard.paste"),
            (tr("Delete"), "selection.delete"),
            (tr("Select All"), "selection.select-all"),
        ],
    );
    menu.append_submenu(Some(&tr("Edit")), &edit);

    let view = gio::Menu::new();
    append_macos_menu_section(
        &view,
        &[
            (tr("Back"), "win.go-back"),
            (tr("Forward"), "win.go-forward"),
            (tr("Search"), "win.focus-search"),
            (tr("Navigate to Search"), "win.navigate-search"),
            (tr("Switch between layouts"), "win.cycle-layout"),
            (tr("Switch Search/Favorites tabs"), "win.cycle-tabs"),
            (tr("Menu"), "win.show-primary-menu"),
        ],
    );

    let sidebar_routes = gio::Menu::new();
    for position in 1..=10 {
        let position_label = position.to_string();
        let label = tr_with(
            "Sidebar item {position}",
            &[("position", position_label.as_str())],
        );
        let target = (position as u32).to_variant();
        let action = gio::Action::print_detailed_name("win.navigate-sidebar", Some(&target));
        sidebar_routes.append(Some(&label), Some(action.as_str()));
    }
    view.append_submenu(Some(&tr("Sidebar Items")), &sidebar_routes);

    append_macos_menu_section(
        &view,
        &[
            (tr("Collapse/expand sidebar"), "win.toggle-left-sidebar"),
            (tr("Show/hide right sidebar"), "win.toggle-queue"),
            (tr("Show/hide lyrics"), "win.toggle-lyrics"),
            (tr("Private mode"), "win.toggle-private-mode"),
            (tr("Offline"), "win.toggle-offline"),
            (tr("Toggle Fullscreen"), "win.toggle-fullscreen"),
        ],
    );
    menu.append_submenu(Some(&tr("View")), &view);

    let playback = gio::Menu::new();
    append_macos_menu_section(
        &playback,
        &[
            (tr("Play/Pause"), "win.play-pause"),
            (tr("Previous Track"), "win.previous-track"),
            (tr("Next Track"), "win.next-track"),
        ],
    );
    append_macos_menu_section(
        &playback,
        &[
            (tr("Seek Backward"), "win.seek-backward"),
            (tr("Seek Forward"), "win.seek-forward"),
        ],
    );
    append_macos_menu_section(
        &playback,
        &[
            (tr("Shuffle"), "win.toggle-shuffle"),
            (tr("Repeat"), "win.cycle-repeat"),
            (tr("Favorite"), "win.toggle-favorite"),
            (tr("Auto DJ"), "win.toggle-auto-dj"),
            (tr("Clear queue"), "win.clear-queue"),
        ],
    );
    append_macos_menu_section(
        &playback,
        &[
            (tr("Mute"), "win.mute"),
            (tr("Volume Up"), "win.volume-up"),
            (tr("Volume Down"), "win.volume-down"),
        ],
    );
    menu.append_submenu(Some(&tr("Playback")), &playback);

    let window = gio::Menu::new();
    window.append(Some(&tr("Close Window")), Some("window.close"));
    let window_item = gio::MenuItem::new_submenu(Some(&tr("Window")), &window);
    window_item.set_attribute_value("gtk-macos-special", Some(&"window-submenu".to_variant()));
    menu.append_item(&window_item);

    let help = gio::Menu::new();
    help.append(Some(&tr("Keyboard Shortcuts")), Some("app.show-shortcuts"));
    help.append(Some(&tr("Version History")), Some("win.show-release-notes"));
    help.append(Some(&tr("Logs")), Some("win.troubleshooting"));
    menu.append_submenu(Some(&tr("Help")), &help);

    menu
}

fn append_macos_menu_section(menu: &gio::Menu, actions: &[(String, &str)]) {
    let section = gio::Menu::new();
    for (label, action) in actions {
        section.append(Some(label), Some(action));
    }
    menu.append_section(None, &section);
}

#[cfg(not(target_os = "macos"))]
fn install_platform_menu(_shell: &Shell) {}

fn add_window_action(shell: &Rc<Shell>, name: &str, activate: impl Fn() + 'static) {
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| activate());
    shell.chrome.window.add_action(&action);
}

/// Moves the volume one volume step up (1.0) or down (-1.0).
pub(crate) fn adjust_volume(shell: &Rc<Shell>, direction: f64) {
    let delta = direction * shell.settings.current.borrow().volume_step_fraction();
    let Some(volume) = shell
        .player_ui
        .selected_playback()
        .as_deref()
        .map(|player| (player.controls.volume + delta).clamp(0.0, 1.0))
    else {
        return;
    };
    shell.player_ui.apply_user_volume(volume);
}

fn set_transition_mode_shortcut(shell: &Rc<Shell>, mode: PlaybackTransitionMode) {
    if !shell.products.playback.playback_output().is_local() {
        return;
    }
    choose_transition_mode(shell, mode, &shell.chrome.window);
    shell
        .control_feedback
        .show_control_feedback_toast(transition_mode_label(mode));
}

fn refresh_selected_library(shell: &Shell) {
    if let Some(selected) = shell.selected_library() {
        let source = shell.products.source.clone();
        let source_id = selected.source_id.clone();
        gtk::glib::spawn_future_local(async move {
            let _ = source.refresh_source(source_id, false).await;
        });
    }
}

fn cycle_repeat_shortcut(shell: &Shell) {
    if shell.player_ui.selected_playback().is_none() {
        return;
    }
    shell.products.playback.cycle_repeat();
}

fn toggle_auto_dj_shortcut(shell: &Shell) {
    if shell.player_ui.selected_playback().is_none() {
        return;
    }
    shell.products.playback.toggle_auto_dj();
}

pub(crate) fn toggle_mute_shortcut(shell: &Rc<Shell>) {
    let Some(muted) = shell.products.playback.toggle_mute() else {
        return;
    };
    let title = if muted { tr("Muted") } else { tr("Unmuted") };
    shell.control_feedback.show_control_feedback_toast(title);
}

fn show_shortcuts_dialog(shell: &Shell) {
    use rufin_core::settings::shortcuts::{DigitRow, ShortcutAction, ShortcutGroup};
    let platform = super::shortcuts::PLATFORM;
    let dialog = adw::ShortcutsDialog::new();
    dialog.set_title(&tr("Keyboard Shortcuts"));
    let settings = shell.settings.current.borrow();
    let input = &settings.input;
    let item = |title: &str, accelerator: &str| adw::ShortcutsItem::new(title, accelerator);
    let primary = if cfg!(target_os = "macos") {
        "<Meta>"
    } else {
        "<Control>"
    };
    for group in ShortcutGroup::ALL {
        let section = adw::ShortcutsSection::new(Some(&tr(group.title())));
        if group == ShortcutGroup::QueueAndSelection {
            let activation = tr(input.track_activation.title());
            section.add(item(&activation, "Return Pointer_Button1&Pointer_Button1"));
            section.add(item(
                &tr("Multi-selection"),
                &format!("{primary}Pointer_Button1"),
            ));
            section.add(item(&tr("Range selection"), "<Shift>Pointer_Button1"));
            section.add(item(&tr("Select all"), &format!("{primary}a")));
        }
        for &action in ShortcutAction::ALL {
            if action.group() != group {
                continue;
            }
            let Some(key) = input.key(action, platform, false) else {
                continue;
            };
            let accelerator = match action {
                ShortcutAction::GoBack => format!("Back {}", key.accelerator(platform)),
                ShortcutAction::GoForward => format!("Forward {}", key.accelerator(platform)),
                _ => key.accelerator(platform),
            };
            section.add(item(&tr(action.title()), &accelerator));
        }
        if group == ShortcutGroup::Navigation {
            for row in DigitRow::ALL {
                if let Some(modifiers) = input.digit_keys(row, platform).modifiers() {
                    let digit = |key: &str| {
                        rufin_core::settings::shortcuts::KeyCombo {
                            modifiers,
                            key: key.into(),
                        }
                        .accelerator(platform)
                    };
                    section.add(item(
                        &tr(row.title()),
                        &format!("{}...{} {}", digit("1"), digit("9"), digit("0")),
                    ));
                }
            }
            section.add(item(&tr("Navigate page items"), "Up Down Left Right"));
        }
        dialog.add(section);
    }
    drop(settings);

    dialog.connect_map(|dialog| {
        let dialog = dialog.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(dialog) = dialog.upgrade() {
                replace_pointer_shortcut_labels(dialog.upcast_ref());
            }
        });
    });
    present_light_dismiss_dialog(&dialog, &shell.chrome.window);
}

fn replace_pointer_shortcut_labels(container: &gtk::Widget) {
    let mut child = container.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if let Ok(label) = widget.clone().downcast::<adw::ShortcutLabel>() {
            if label.accelerator().contains("Pointer_Button1") {
                replace_pointer_keycaps(label.upcast_ref());
            }
        }
        replace_pointer_shortcut_labels(&widget);
    }
}

fn replace_pointer_keycaps(container: &gtk::Widget) {
    let mut child = container.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        if let Ok(label) = widget.clone().downcast::<gtk::Label>()
            && label.has_css_class("keycap")
            && label.text().contains("Pointer")
            && label.text().contains("Button1")
        {
            label.set_text("🖱");
        }
        replace_pointer_keycaps(&widget);
    }
}

fn show_about_dialog(shell: &Shell) {
    use rufin_core::about;

    let resource = "application/about.ui";
    let builder = crate::ui_resource::builder(resource);
    let dialog: adw::AboutDialog = crate::ui_resource::object(&builder, resource, "dialog");
    dialog.set_developers(about::DEVELOPERS);
    dialog.set_website(about::WEBSITE);
    dialog.set_issue_url(about::ISSUES);
    dialog.set_copyright(about::COPYRIGHT);
    dialog.set_license_type(gtk::License::Custom);
    dialog.set_license(about::LICENSE);
    dialog.add_legal_section(
        &tr("Trademarks"),
        None,
        gtk::License::Custom,
        Some(about::TRADEMARKS),
    );
    dialog.add_link(&tr("Translate"), about::TRANSLATE);
    dialog.add_link(&tr("Chat on Matrix"), about::CHAT);
    dialog.set_support_url(about::DONATE);
    // AboutDialog exposes the URL but not the label of its main-page support action.
    let mut pending = vec![dialog.child().expect("AboutDialog content")];
    let mut support = None;
    while let Some(widget) = pending.pop() {
        if let Some(row) = widget.downcast_ref::<adw::ActionRow>()
            && row.tooltip_text().as_deref() == Some(about::DONATE)
        {
            support = Some(row.clone());
            break;
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            child = widget.next_sibling();
            pending.push(widget);
        }
    }
    support
        .expect("AboutDialog support action")
        .set_title(&tr("Donate"));
    dialog.set_application_name(DISPLAY_NAME);
    dialog.set_application_icon(APP_ID);
    dialog.set_translator_credits(TRANSLATOR_CREDITS);
    dialog.add_credit_section(
        Some(&tr("Rufin icon")),
        &[&format!("{} <{}>", about::ICON_CREDIT, about::ICON_EMAIL)],
    );
    let avatars = (rufin_core::room::avatar_sets().iter())
        .map(|set| format!("{} {}", set.credit, set.source))
        .collect::<Vec<_>>();
    dialog.add_credit_section(
        Some(&tr("Avatars")),
        &avatars.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    // The version says which commit a build after a release is from; Troubleshooting has what
    // a shared log starts with.
    dialog.set_version(&shell.products.diagnostics.build().version_line());
    dialog.set_debug_info(&rufin_core::diagnostics::Diagnostics::system_text(
        &shell.products,
    ));
    dialog.set_debug_info_filename("rufin-system.txt");
    present_light_dismiss_dialog(&dialog, &shell.chrome.window);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use adw::prelude::*;
    use gtk::{gio, glib};

    use super::menu_bar_model;

    #[test]
    fn macos_menu_exposes_shortcut_commands() {
        let menu = menu_bar_model();
        let mut actions = BTreeSet::new();
        collect_actions(menu.upcast_ref(), &mut actions);

        for expected in [
            "text.undo",
            "text.redo",
            "clipboard.cut",
            "clipboard.copy",
            "clipboard.paste",
            "selection.delete",
            "selection.select-all",
            "win.go-back",
            "win.go-forward",
            "win.focus-search",
            "win.navigate-search",
            "win.cycle-layout",
            "win.cycle-tabs",
            "win.show-primary-menu",
            "win.navigate-sidebar",
            "win.toggle-left-sidebar",
            "win.toggle-queue",
            "win.toggle-lyrics",
            "win.toggle-private-mode",
            "win.toggle-offline",
            "win.toggle-fullscreen",
            "win.play-pause",
            "win.previous-track",
            "win.next-track",
            "win.seek-backward",
            "win.seek-forward",
            "win.toggle-shuffle",
            "win.cycle-repeat",
            "win.toggle-favorite",
            "win.toggle-auto-dj",
            "win.clear-queue",
            "win.mute",
            "win.volume-up",
            "win.volume-down",
            "win.troubleshooting",
            "win.show-release-notes",
            "window.close",
            "app.show-shortcuts",
        ] {
            assert!(
                actions.contains(expected),
                "missing macOS menu action {expected}"
            );
        }
    }

    #[test]
    fn macos_menu_leaves_application_and_window_ownership_to_gtk() {
        let menu = menu_bar_model();
        let mut actions = BTreeSet::new();
        collect_actions(menu.upcast_ref(), &mut actions);

        assert!(!actions.contains("app.about"));
        assert!(!actions.contains("app.preferences"));
        assert!(!actions.contains("app.quit"));
        assert_eq!(
            special_attribute(menu.upcast_ref(), "gtk-macos-special"),
            Some("window-submenu".to_string())
        );
    }

    fn collect_actions(model: &gio::MenuModel, actions: &mut BTreeSet<String>) {
        for index in 0..model.n_items() {
            if let Some(action) = model
                .item_attribute_value(index, "action", Some(glib::VariantTy::STRING))
                .and_then(|value| value.str().map(str::to_string))
            {
                actions.insert(action);
            }
            for link in ["section", "submenu"] {
                if let Some(child) = model.item_link(index, link) {
                    collect_actions(&child, actions);
                }
            }
        }
    }

    fn special_attribute(model: &gio::MenuModel, attribute: &str) -> Option<String> {
        (0..model.n_items()).find_map(|index| {
            model
                .item_attribute_value(index, attribute, Some(glib::VariantTy::STRING))
                .and_then(|value| value.str().map(str::to_string))
        })
    }
}

/// Switches the offline row: on turns offline on; off ends it, or shows the library whole
/// while the server doesn't answer. Says what it became, as private mode does.
pub(crate) fn toggle_offline(shell: &Rc<Shell>) {
    let on = !shell.source.configured.borrow().offline.on;
    match shell.products.source.set_offline_shown(on) {
        Ok(()) => shell.control_feedback.show_control_feedback_toast(if on {
            tr("Offline is on")
        } else {
            tr("Offline is off")
        }),
        Err(error) => shell
            .control_feedback
            .show_control_feedback_toast(error.to_string()),
    }
}
