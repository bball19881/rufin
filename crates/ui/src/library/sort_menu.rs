//! The toolbar's sort button: its popover lists what the page sorts by, with the order in a
//! row of its own under the list beside Filter, and in a button of its own elsewhere.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::route_shell::LibraryToolbarView;
use crate::widgets::controls::sort_order_icon;

#[derive(Clone)]
pub(super) struct SortMenu {
    button: gtk::MenuButton,
    options: gtk::ListBox,
    separator: gtk::Separator,
    /// The order, which the direction button turns round where the popover leaves it out.
    order: adw::ToggleGroup,
    direction: gtk::Button,
    shown: Rc<Shown>,
}

/// The options the popover lists and the one the button names.
struct Shown {
    button: glib::WeakRef<gtk::MenuButton>,
    label: gtk::Label,
    /// Each option's title, its row, and the mark the picked one shows.
    rows: RefCell<Vec<(String, gtk::ListBoxRow, gtk::Image)>>,
    selected: Cell<u32>,
    picked: RefCell<Vec<Box<dyn Fn(u32)>>>,
}

impl Shown {
    fn select(&self, index: u32) {
        self.selected.set(index);
        for (position, (title, row, mark)) in self.rows.borrow().iter().enumerate() {
            let selected = position as u32 == index;
            mark.set_opacity(if selected { 1.0 } else { 0.0 });
            row.update_state(&[gtk::accessible::State::Selected(Some(selected))]);
            if selected {
                self.label.set_label(title);
                // The button is named by the option it shows, not by all its popover lists.
                if let Some(button) = self.button.upgrade() {
                    button.update_property(&[gtk::accessible::Property::Label(title)]);
                }
            }
        }
    }
}

impl SortMenu {
    pub fn new(toolbar: &LibraryToolbarView) -> Self {
        let imp = toolbar.imp();
        let menu = Self {
            button: imp.sort.get(),
            options: imp.sort_options.get(),
            separator: imp.sort_separator.get(),
            order: imp.sort_order.get(),
            direction: imp.direction.get(),
            shown: Rc::new(Shown {
                button: imp.sort.get().downgrade(),
                label: imp.sort_label.get(),
                rows: RefCell::default(),
                selected: Cell::new(0),
                picked: RefCell::default(),
            }),
        };
        // As a dropdown's, the list is never narrower than its button.
        let button = menu.button.downgrade();
        imp.sort_popover.connect_show(move |popover| {
            if let Some(button) = button.upgrade() {
                popover.set_width_request(button.width());
            }
        });
        let shown = Rc::clone(&menu.shown);
        menu.options.connect_row_activated(move |_, row| {
            if let Some(button) = shown.button.upgrade() {
                button.popdown();
            }
            let index = row.index() as u32;
            if index == shown.selected.get() {
                return;
            }
            shown.select(index);
            for picked in shown.picked.borrow().iter() {
                picked(index);
            }
        });
        let order = menu.order.downgrade();
        menu.direction.connect_clicked(move |_| {
            if let Some(order) = order.upgrade() {
                let descending = order.active_name().as_deref() == Some("descending");
                order.set_active_name(Some(if descending {
                    "ascending"
                } else {
                    "descending"
                }));
            }
        });
        let direction = menu.direction.downgrade();
        menu.order.connect_active_name_notify(move |order| {
            if let Some(direction) = direction.upgrade() {
                direction.set_icon_name(sort_order_icon(
                    order.active_name().as_deref() == Some("descending"),
                ));
            }
        });
        menu
    }

    /// The order's own button, which the toolbar styles.
    pub fn direction(&self) -> &gtk::Button {
        &self.direction
    }

    /// Shows the order in the popover, under the fields, or in its own button beside the
    /// sort button where `in_menu` is false.
    pub fn show_order(&self, in_menu: bool) {
        self.separator.set_visible(in_menu);
        self.order.set_visible(in_menu);
        self.direction
            .set_visible(!in_menu && self.button.is_visible());
    }

    /// The button, which the toolbar sizes and places.
    pub fn button(&self) -> &gtk::MenuButton {
        &self.button
    }

    /// Lists `titles`, keeping the picked position.
    pub fn set_options(&self, titles: &[String]) {
        self.options.remove_all();
        let rows = titles
            .iter()
            .map(|title| {
                let label = gtk::Label::new(Some(title));
                label.set_xalign(0.0);
                label.set_hexpand(true);
                label.set_wrap(true);
                label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                label.set_lines(2);
                label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                let mark = gtk::Image::from_icon_name("rufin-object-select-symbolic");
                mark.set_accessible_role(gtk::AccessibleRole::Presentation);
                let content = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                content.append(&label);
                content.append(&mark);
                let row = gtk::ListBoxRow::new();
                row.set_child(Some(&content));
                self.options.append(&row);
                (title.clone(), row, mark)
            })
            .collect();
        self.shown.rows.replace(rows);
        self.shown.select(self.shown.selected.get());
    }

    /// Shows the option at `index` as the picked one.
    pub fn set_selected(&self, index: u32) {
        self.shown.select(index);
    }

    /// Calls `picked` with the option the listener picks in place of the one shown.
    pub fn connect_selected(&self, picked: impl Fn(u32) + 'static) {
        self.shown.picked.borrow_mut().push(Box::new(picked));
    }

    pub fn set_descending(&self, descending: bool) {
        self.direction.set_icon_name(sort_order_icon(descending));
        self.order.set_active_name(Some(if descending {
            "descending"
        } else {
            "ascending"
        }));
    }

    /// Calls `changed` with the order each time it turns round.
    pub fn connect_descending(&self, changed: impl Fn(bool) + 'static) {
        self.order.connect_active_name_notify(move |order| {
            changed(order.active_name().as_deref() == Some("descending"));
        });
    }
}
