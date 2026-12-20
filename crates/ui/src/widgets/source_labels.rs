use adw::prelude::*;
use app_identity::{DISPLAY_NAME, STABLE_APP_ID};
use gtk::gio;
use localization::{tr, tr_with};
use rufin_core::runtime::source::SourceSummary;
use rufin_core::runtime::source::{source_kind_icon_name, source_kind_title};
use sources::SourceId;
use std::rc::Rc;

pub fn source_icon_pixel_size(icon: &gio::Icon, size: i32) -> i32 {
    if icon.equal(Some(&app_icon())) {
        size + 4
    } else {
        size
    }
}

fn app_icon() -> gio::Icon {
    gio::ThemedIcon::new(STABLE_APP_ID).upcast()
}

pub fn source_display_label(source: Option<&SourceSummary>) -> (gio::Icon, String) {
    match source {
        Some(source) => (
            configured_source_icon(source),
            configured_source_display_name(source),
        ),
        None => (app_icon(), DISPLAY_NAME.to_string()),
    }
}

pub fn configured_source_display_name(source: &SourceSummary) -> String {
    let name = source.name.trim();
    if name.is_empty() {
        source_kind_title(&source.kind).map_or_else(|| source.kind.clone(), tr)
    } else {
        name.to_string()
    }
}
/// Its kind's icon.
pub fn configured_source_icon(source: &SourceSummary) -> gio::Icon {
    gio::ThemedIcon::new(
        source_kind_icon_name(&source.kind).unwrap_or("rufin-network-server-symbolic"),
    )
    .upcast()
}
pub fn configure_ownership_toggle(
    button: &gtk::ToggleButton,
    source: &SourceSummary,
    belongs_to_source: bool,
) {
    let source_icon = configured_source_icon(source);
    let app_icon = app_icon();
    let source_name = configured_source_display_name(source);
    let image = gtk::Image::new();
    button.set_child(Some(&image));
    button.add_css_class("image-button");
    button.set_active(belongs_to_source);
    let update = move |button: &gtk::ToggleButton| {
        let current = button.is_active();
        crate::widgets::controls::show_icon(&image, if current { &source_icon } else { &app_icon });
        if current {
            button.remove_css_class("rufin-ownership-icon");
        } else {
            button.add_css_class("rufin-ownership-icon");
        }
        let tooltip = if current {
            tr_with(
                "This is owned by {source} and synced to it.",
                &[("source", source_name.as_str())],
            )
        } else {
            tr(
                "This is owned by Rufin. It can include entries from all configured sources but it is not synced to remotes.",
            )
        };
        button.set_tooltip_text(Some(&tooltip));
    };
    update(button);
    button.connect_toggled(update);
}

pub fn source_menu_item(label: &str, action: &str, icon: &impl IsA<gio::Icon>) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(label), Some(action));
    item.set_icon(icon);
    item
}

pub fn choice_action(name: &str, active: bool, select: impl Fn() + 'static) -> gio::SimpleAction {
    let action = gio::SimpleAction::new_stateful(name, None, &active.to_variant());
    action.connect_activate(move |action, _| {
        action.set_state(&true.to_variant());
        select();
    });
    action
}

pub fn source_order(sources: &[SourceSummary], selected: Option<&SourceId>) -> Vec<usize> {
    let mut order = Vec::with_capacity(sources.len());
    if let Some(selected) = selected
        && let Some(index) = sources.iter().position(|source| &source.id == selected)
    {
        order.push(index);
    }
    order.extend(
        sources
            .iter()
            .enumerate()
            .filter_map(|(index, source)| (Some(&source.id) != selected).then_some(index)),
    );
    order
}

pub fn bind_source_picker(
    button: &gtk::MenuButton,
    sources: Rc<[SourceSummary]>,
    selected: u32,
    include_all: bool,
) -> gtk::SingleSelection {
    let all = include_all.then(|| PickerItem {
        title: tr("All"),
        icon: gio::ThemedIcon::new("rufin-library-symbolic").upcast(),
        heading: None,
    });
    let items = all
        .into_iter()
        .chain(sources.iter().map(|source| PickerItem {
            title: configured_source_display_name(source),
            icon: configured_source_icon(source),
            heading: None,
        }))
        .collect::<Vec<_>>();
    let selection = bind_icon_picker(button, items.into(), selected);
    button.set_sensitive(!sources.is_empty());
    selection
}

/// One entry of a picker: its name, its icon, and the heading of the section it begins.
pub struct PickerItem {
    pub title: String,
    pub icon: gio::Icon,
    pub heading: Option<String>,
}

/// The source picker's model for any choice: the button shows the chosen entry's icon and name,
/// and its menu lists each entry with its icon, the chosen one first in its section and checked.
pub fn bind_icon_picker(
    button: &gtk::MenuButton,
    items: Rc<[PickerItem]>,
    selected: u32,
) -> gtk::SingleSelection {
    let resource = "preferences/source/picker.ui";
    let builder = crate::ui_resource::builder(resource);
    crate::objects!(builder, resource, { content: gtk::Box, icon: gtk::Image, label: gtk::Label });
    button.set_child(Some(&content));
    let selection = gtk::SingleSelection::new(Some(gtk::StringList::new(
        &items
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
    )));
    selection.set_selected(selected);
    let update = {
        let items = items.clone();
        let icon = icon.downgrade();
        let label = label.downgrade();
        move |selection: &gtk::SingleSelection| {
            let (Some(icon), Some(label)) = (icon.upgrade(), label.upgrade()) else {
                return;
            };
            if let Some(item) = items.get(selection.selected() as usize) {
                crate::widgets::controls::show_icon(&icon, &item.icon);
                icon.set_pixel_size(source_icon_pixel_size(&item.icon, 20));
                label.set_label(&item.title);
            }
        }
    };
    update(&selection);
    selection.connect_selected_notify(update);
    let selected = selection.clone();
    button.set_create_popup_func(move |button| {
        let menu = gio::Menu::new();
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        let actions = gio::SimpleActionGroup::new();
        let current = selected.selected() as usize;
        let mut start = 0;
        while start < items.len() {
            let end = (start + 1..items.len())
                .find(|index| items[*index].heading.is_some())
                .unwrap_or(items.len());
            let section = gio::Menu::new();
            let order = (start..end)
                .filter(|index| *index == current)
                .chain((start..end).filter(|index| *index != current));
            for index in order {
                let item = &items[index];
                let name = format!("choice-{index}");
                let selection = selected.clone();
                let close = popover.downgrade();
                let action = choice_action(&name, index == current, move || {
                    selection.set_selected(index as u32);
                    if let Some(popover) = close.upgrade() {
                        popover.popdown();
                    }
                });
                actions.add_action(&action);
                section.append_item(&source_menu_item(
                    &item.title,
                    &format!("picker.{name}"),
                    &item.icon,
                ));
            }
            menu.append_section(items[start].heading.as_deref(), &section);
            start = end;
        }
        popover.insert_action_group("picker", Some(&actions));
        button.set_popover(Some(&popover));
        crate::widgets::interactions::show_native_menu_icons(&popover);
        crate::widgets::interactions::replace_native_menu_checkmarks(&popover);
    });
    selection
}
