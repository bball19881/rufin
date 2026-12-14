//! The editor of a server's smart playlist: Rufin's smart playlist dialog, showing the rules in
//! the server's own fields, groups, sorts and limit. Save writes them to the server with the
//! name, Public and the picture, as the playlist's other edits are; the server picks the tracks.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use adw::prelude::*;
use gtk::{gio, glib};
use localization::{msgid, tr};
use sources::smart_rules::{
    PeriodUnit, RuleField, RuleValue, RuleValueKind, ServerLimit, ServerRuleGroup, ServerRuleNode,
    ServerSmartCatalog, ServerSmartPlaylist, ServerSmartRules, ServerSort, SmartServer,
};

use super::smart_playlist::{
    MATCHES, RuleRow, date_entry, dropdown_from_labels, place_artwork, playlist_name,
    set_dropdown_labels,
};
use crate::shell::shell::Shell;
use crate::widgets::controls::sort_order_icon;
use crate::widgets::layout::{AllocationOwner, width_allocation_owner};
use rufin_core::settings::presentation::smart_match_title;

const DIALOG_WIDTH: i32 = 1000;

/// What the dialog saves to.
pub(crate) enum ServerTarget {
    Edit {
        key: library::PlaylistKey,
        artwork: rufin_core::playlists::PlaylistArtworkEditing,
    },
    Create {
        folder: Option<library::PlaylistFolderKey>,
    },
}

/// Where a rule or group is: its index in each group from the top.
type Path = Vec<usize>;

fn group_at<'a>(group: &'a mut ServerRuleGroup, path: &[usize]) -> Option<&'a mut ServerRuleGroup> {
    match path.split_first() {
        None => Some(group),
        Some((first, rest)) => match group.members.get_mut(*first)? {
            ServerRuleNode::Group(inner) => group_at(inner, rest),
            ServerRuleNode::Rule(_) => None,
        },
    }
}

fn node_at<'a>(group: &'a mut ServerRuleGroup, path: &[usize]) -> Option<&'a mut ServerRuleNode> {
    let (last, parent) = path.split_last()?;
    group_at(group, parent)?.members.get_mut(*last)
}

struct Editor {
    me: Weak<Editor>,
    source_id: library::SourceId,
    catalog: ServerSmartCatalog,
    name: gtk::Entry,
    matching: gtk::DropDown,
    list: gtk::ListBox,
    /// Gives the list its width and wraps the rows to it.
    list_owner: AllocationOwner,
    /// The sort rows, above Add sort, in a list of their own over the limit's.
    sorts: gtk::ListBox,
    sort_rows: RefCell<Vec<adw::ActionRow>>,
    limit: gtk::Entry,
    limit_unit: Option<gtk::DropDown>,
    public: Option<adw::SwitchRow>,
    rules: RefCell<ServerSmartRules>,
    rows: RefCell<Vec<RuleRow>>,
    narrow: Cell<bool>,
}

impl Editor {
    /// The rules as edited; none when the limit does not save.
    fn edited(&self) -> Option<ServerSmartRules> {
        let mut rules = self.rules.borrow().clone();
        rules.root.any = self.matching.selected() == 1;
        let limit = self.limit.text();
        let limit = limit.trim();
        rules.limit = if limit.is_empty() {
            None
        } else {
            let value = limit.parse::<u32>().ok().filter(|value| *value > 0)?;
            let percent = self
                .limit_unit
                .as_ref()
                .is_some_and(|unit| unit.selected() == 1);
            Some(if percent {
                ServerLimit::Percent(u8::try_from(value).ok().filter(|value| *value <= 100)?)
            } else {
                ServerLimit::Tracks(value)
            })
        };
        Some(rules)
    }

    fn field(&self, key: &str) -> Option<&RuleField> {
        self.catalog.field(key)
    }

    /// The first field's rule, as Add rule makes it.
    fn new_rule(&self) -> Option<ServerRuleNode> {
        let field = self.catalog.fields.first()?;
        self.catalog.rule(&field.key).map(ServerRuleNode::Rule)
    }

    /// Changes the rules' structure, then rebuilds the list.
    fn edit(&self, change: impl FnOnce(&mut ServerRuleGroup)) {
        change(&mut self.rules.borrow_mut().root);
        self.render();
    }

    fn with_node(&self, path: &[usize], change: impl FnOnce(&mut ServerRuleNode)) {
        if let Some(node) = node_at(&mut self.rules.borrow_mut().root, path) {
            change(node);
        }
    }

    fn set_value(&self, path: &[usize], value: RuleValue) {
        self.with_node(path, |node| {
            if let ServerRuleNode::Rule(rule) = node {
                rule.value = value;
            }
        });
    }

    /// Rebuilds the rule list from the rules.
    fn render(&self) {
        self.list.remove_all();
        self.rows.borrow_mut().clear();
        let root = self.rules.borrow().root.clone();
        for (index, member) in root.members.iter().enumerate() {
            self.list.append(&self.member_row(vec![index], member, &[]));
        }
        self.list.set_visible(!root.members.is_empty());
    }

    fn member_row(
        &self,
        path: Path,
        member: &ServerRuleNode,
        groups: &[(gtk::ListBoxRow, gtk::Box)],
    ) -> gtk::ListBoxRow {
        match member {
            ServerRuleNode::Rule(rule) => self.rule_row(path, rule, groups),
            ServerRuleNode::Group(group) => self.group_row(path, group, groups),
        }
    }

    /// The list width every row needs on one line.
    fn line_width(&self) -> i32 {
        self.rows
            .borrow()
            .iter()
            .map(RuleRow::line_width)
            .max()
            .unwrap_or(0)
    }

    fn wrapped_width(&self) -> i32 {
        self.rows
            .borrow()
            .iter()
            .map(RuleRow::wrapped_width)
            .max()
            .unwrap_or(0)
    }

    fn fit_rows(&self, width: i32) {
        let rows = self.rows.borrow();
        let narrow = rows.iter().any(|row| row.line_width() > width);
        if self.narrow.replace(narrow) != narrow {
            for row in rows.iter() {
                row.place(narrow);
            }
        }
    }

    fn rule_row(
        &self,
        path: Path,
        rule: &sources::smart_rules::ServerRule,
        groups: &[(gtk::ListBoxRow, gtk::Box)],
    ) -> gtk::ListBoxRow {
        let resource = "preferences/dialogs/smart_playlist_rule.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            row: gtk::ListBoxRow,
            grid: gtk::Grid,
            field: gtk::DropDown,
            operator: gtk::DropDown,
            value: gtk::Box,
            remove: gtk::Button,
        });
        configure_field_dropdown(&field, &self.catalog, &rule.field);
        let operators = self
            .field(&rule.field)
            .map(|field| field.operators.clone())
            .unwrap_or_default();
        set_dropdown_labels(
            &operator,
            &operators
                .iter()
                .map(|operator| operator.title.clone())
                .collect::<Vec<_>>(),
            operators
                .iter()
                .position(|operator| operator.key == rule.operator)
                .unwrap_or(0),
        );
        let kind = operators
            .iter()
            .find(|operator| operator.key == rule.operator)
            .map_or(RuleValueKind::None, |operator| operator.value);
        self.value_editor(&value, &path, rule, kind);

        let editor = self.me.clone();
        let at = path.clone();
        field.connect_selected_notify(move |field| {
            let Some(editor) = editor.upgrade() else {
                return;
            };
            let Some(rule) = editor
                .catalog
                .fields
                .get(field.selected() as usize)
                .and_then(|field| editor.catalog.rule(&field.key))
            else {
                return;
            };
            editor.with_node(&at, |node| *node = ServerRuleNode::Rule(rule));
            editor.render();
        });
        let editor = self.me.clone();
        let at = path.clone();
        operator.connect_selected_notify(move |dropdown| {
            let Some(editor) = editor.upgrade() else {
                return;
            };
            let Some(selected) = operators.get(dropdown.selected() as usize).cloned() else {
                return;
            };
            // A value of the same kind stays: is and contains take the same text.
            let kind_changed = selected.value != kind;
            editor.with_node(&at, |node| {
                if let ServerRuleNode::Rule(rule) = node {
                    rule.operator = selected.key.clone();
                    if kind_changed {
                        rule.value = RuleValue::first(selected.value);
                    }
                }
            });
            if kind_changed {
                editor.render();
            }
        });
        let editor = self.me.clone();
        let at = path.clone();
        remove.connect_clicked(move |_| {
            if let Some(editor) = editor.upgrade() {
                let (last, parent) = at.split_last().expect("a rule's place");
                editor.edit(|root| {
                    if let Some(group) = group_at(root, parent) {
                        group.members.remove(*last);
                    }
                });
            }
        });

        let parts = RuleRow {
            row: row.clone(),
            grid,
            field,
            operator,
            value,
            remove,
            groups: groups.to_vec(),
        };
        parts.place(self.narrow.get());
        self.rows.borrow_mut().push(parts);
        row
    }

    fn group_row(
        &self,
        path: Path,
        group_rules: &ServerRuleGroup,
        groups: &[(gtk::ListBoxRow, gtk::Box)],
    ) -> gtk::ListBoxRow {
        let resource = "preferences/dialogs/smart_playlist_group.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            row: gtk::ListBoxRow,
            group: gtk::Box,
            matching: gtk::DropDown,
            remove: gtk::Button,
            rules: gtk::ListBox,
            add_rule: gtk::Button,
            add_group: gtk::Button,
        });
        matching.set_selected(u32::from(group_rules.any));
        add_group.set_visible(true);
        let mut inner = groups.to_vec();
        inner.push((row.clone(), group.clone()));
        for (index, member) in group_rules.members.iter().enumerate() {
            let mut at = path.clone();
            at.push(index);
            rules.append(&self.member_row(at, member, &inner));
        }
        rules.set_visible(!group_rules.members.is_empty());

        let editor = self.me.clone();
        let at = path.clone();
        matching.connect_selected_notify(move |dropdown| {
            if let Some(editor) = editor.upgrade()
                && let Some(group) = group_at(&mut editor.rules.borrow_mut().root, &at)
            {
                group.any = dropdown.selected() == 1;
            }
        });
        let editor = self.me.clone();
        let at = path.clone();
        remove.connect_clicked(move |_| {
            if let Some(editor) = editor.upgrade() {
                let (last, parent) = at.split_last().expect("a group's place");
                editor.edit(|root| {
                    if let Some(group) = group_at(root, parent) {
                        group.members.remove(*last);
                    }
                });
            }
        });
        let editor = self.me.clone();
        let at = path.clone();
        add_rule.connect_clicked(move |_| {
            if let Some(editor) = editor.upgrade()
                && let Some(rule) = editor.new_rule()
            {
                editor.edit(|root| {
                    if let Some(group) = group_at(root, &at) {
                        group.members.push(rule);
                    }
                });
            }
        });
        let editor = self.me.clone();
        add_group.connect_clicked(move |_| {
            if let Some(editor) = editor.upgrade()
                && let Some(rule) = editor.new_rule()
            {
                editor.edit(|root| {
                    if let Some(group) = group_at(root, &path) {
                        group.members.push(ServerRuleNode::Group(ServerRuleGroup {
                            any: false,
                            members: vec![rule],
                        }));
                    }
                });
            }
        });
        row
    }

    fn value_editor(
        &self,
        host: &gtk::Box,
        path: &[usize],
        rule: &sources::smart_rules::ServerRule,
        kind: RuleValueKind,
    ) {
        use RuleValue as V;
        use RuleValueKind as K;
        let editor = self.me.clone();
        let at = path.to_vec();
        let set: Rc<dyn Fn(V)> = Rc::new(move |value| {
            if let Some(editor) = editor.upgrade() {
                editor.set_value(&at, value);
            }
        });
        let field = self.field(&rule.field).cloned();
        let star_units = field.as_ref().and_then(|field| field.star_units);
        match kind {
            K::None => host.set_visible(false),
            K::Text => {
                let entry = gtk::Entry::builder().hexpand(true).build();
                if let V::Text(value) = &rule.value {
                    entry.set_text(value);
                }
                entry.connect_changed(move |entry| set(V::Text(entry.text().into())));
                host.append(&entry);
            }
            K::Number | K::Days => {
                let value = match rule.value {
                    V::Number(value) => value,
                    _ => 0.0,
                };
                match star_units {
                    Some(units) => {
                        host.append(&rating(value, units, move |value| set(V::Number(value))))
                    }
                    None => {
                        let spin = number_spin(value);
                        spin.connect_value_changed(move |spin| set(V::Number(spin.value())));
                        host.append(&spin);
                    }
                }
                if kind == K::Days {
                    host.append(&gtk::Label::new(Some(&tr("days"))));
                }
            }
            K::NumberRange => {
                let (low, high) = match rule.value {
                    V::NumberRange { min, max } => (min, max),
                    _ => (0.0, 0.0),
                };
                let range = Rc::new(Cell::new((low, high)));
                let change = |end: usize| {
                    let (range, set) = (Rc::clone(&range), Rc::clone(&set));
                    move |value: f64| {
                        let (min, max) = range.get();
                        let (min, max) = if end == 0 { (value, max) } else { (min, value) };
                        range.set((min, max));
                        set(V::NumberRange { min, max });
                    }
                };
                match star_units {
                    Some(units) => {
                        host.append(&rating(low, units, change(0)));
                        host.append(&gtk::Label::new(Some(&tr("to"))));
                        host.append(&rating(high, units, change(1)));
                    }
                    None => {
                        let (fewest, most) = (number_spin(low), number_spin(high));
                        let (first, second) = (change(0), change(1));
                        fewest.connect_value_changed(move |spin| first(spin.value()));
                        most.connect_value_changed(move |spin| second(spin.value()));
                        host.append(&fewest);
                        host.append(&gtk::Label::new(Some(&tr("to"))));
                        host.append(&most);
                    }
                }
            }
            K::Date => {
                let entry = date_entry();
                if let V::Date(value) = &rule.value {
                    entry.set_text(value);
                }
                entry.connect_changed(move |entry| set(V::Date(entry.text().into())));
                host.append(&entry);
            }
            K::DateRange => {
                let (start, end) = (date_entry(), date_entry());
                if let V::DateRange {
                    start: from,
                    end: to,
                } = &rule.value
                {
                    start.set_text(from);
                    end.set_text(to);
                }
                let update: Rc<dyn Fn()> = {
                    let (start, end) = (start.downgrade(), end.downgrade());
                    Rc::new(move || {
                        if let (Some(start), Some(end)) = (start.upgrade(), end.upgrade()) {
                            set(V::DateRange {
                                start: start.text().into(),
                                end: end.text().into(),
                            });
                        }
                    })
                };
                for entry in [&start, &end] {
                    let update = Rc::clone(&update);
                    entry.connect_changed(move |_| update());
                }
                host.append(&start);
                host.append(&gtk::Label::new(Some(&tr("to"))));
                host.append(&end);
            }
            K::Bool => {
                let active = !matches!(rule.value, V::Bool(false));
                let dropdown = dropdown_from_labels(
                    &[tr(msgid("Yes")), tr(msgid("No"))],
                    usize::from(!active),
                );
                dropdown.connect_selected_notify(move |dropdown| {
                    set(V::Bool(dropdown.selected() == 0));
                });
                host.append(&dropdown);
            }
            K::Period => {
                let (count, unit) = match rule.value {
                    V::Period { count, unit } => (count, unit),
                    _ => (30, PeriodUnit::Days),
                };
                let spin = number_spin(f64::from(count));
                spin.adjustment().set_lower(1.0);
                let units = dropdown_from_labels(
                    &PeriodUnit::ALL.map(PeriodUnit::title),
                    PeriodUnit::ALL
                        .iter()
                        .position(|known| *known == unit)
                        .unwrap_or(0),
                );
                let update: Rc<dyn Fn()> = {
                    let (spin, units) = (spin.downgrade(), units.downgrade());
                    Rc::new(move || {
                        if let (Some(spin), Some(units)) = (spin.upgrade(), units.upgrade()) {
                            set(V::Period {
                                count: spin.value() as u32,
                                unit: PeriodUnit::ALL
                                    .get(units.selected() as usize)
                                    .copied()
                                    .unwrap_or(PeriodUnit::Days),
                            });
                        }
                    })
                };
                let changed = Rc::clone(&update);
                spin.connect_value_changed(move |_| changed());
                units.connect_selected_notify(move |_| update());
                host.append(&spin);
                host.append(&units);
            }
            K::Choice => {
                let saved = match &rule.value {
                    V::Choice(key) => key.clone(),
                    _ => String::new(),
                };
                let choices = field
                    .map(|field| {
                        field
                            .choices
                            .into_iter()
                            .map(|choice| (choice.key, choice.title))
                            .collect()
                    })
                    .unwrap_or_default();
                host.append(&choice_dropdown(choices, saved, move |key| {
                    set(V::Choice(key))
                }));
            }
        }
    }

    /// Rebuilds the sort rows from the rules, before Add sort.
    fn render_sorts(&self) {
        for row in self.sort_rows.borrow_mut().drain(..) {
            self.sorts.remove(&row);
        }
        let sorts = self.rules.borrow().sort.clone();
        let titles = self
            .catalog
            .sorts
            .iter()
            .map(|sort| sort.title.clone())
            .collect::<Vec<_>>();
        let mut rows = Vec::new();
        for (index, sort) in sorts.iter().enumerate() {
            let row = adw::ActionRow::builder()
                .title(tr(if index == 0 {
                    msgid("Sort by")
                } else {
                    msgid("Then by")
                }))
                .activatable(false)
                .build();
            let field = dropdown_from_labels(
                &titles,
                self.catalog
                    .sorts
                    .iter()
                    .position(|known| known.key == sort.field)
                    .unwrap_or(0),
            );
            field.set_valign(gtk::Align::Center);
            let direction = gtk::Button::builder()
                .icon_name(sort_order_icon(sort.descending))
                .tooltip_text(tr(msgid("Change sort order")))
                .valign(gtk::Align::Center)
                .sensitive(sort.field != "random")
                .build();
            let remove = gtk::Button::builder()
                .icon_name("rufin-list-remove-symbolic")
                .tooltip_text(tr(msgid("Remove sort")))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            row.add_suffix(&field);
            row.add_suffix(&direction);
            row.add_suffix(&remove);
            let editor = self.me.clone();
            field.connect_selected_notify(move |field| {
                if let Some(editor) = editor.upgrade() {
                    let key = editor
                        .catalog
                        .sorts
                        .get(field.selected() as usize)
                        .map(|sort| sort.key.clone());
                    if let (Some(key), Some(sort)) =
                        (key, editor.rules.borrow_mut().sort.get_mut(index))
                    {
                        sort.field = key;
                    }
                    editor.render_sorts();
                }
            });
            let editor = self.me.clone();
            direction.connect_clicked(move |direction| {
                if let Some(editor) = editor.upgrade()
                    && let Some(sort) = editor.rules.borrow_mut().sort.get_mut(index)
                {
                    sort.descending = !sort.descending;
                    direction.set_icon_name(sort_order_icon(sort.descending));
                }
            });
            let editor = self.me.clone();
            remove.connect_clicked(move |_| {
                if let Some(editor) = editor.upgrade() {
                    editor.rules.borrow_mut().sort.remove(index);
                    editor.render_sorts();
                }
            });
            self.sorts.insert(&row, index as i32);
            rows.push(row);
        }
        self.sort_rows.replace(rows);
    }
}

/// The fields in their sections, each section under its title, found by typing.
fn configure_field_dropdown(
    dropdown: &gtk::DropDown,
    catalog: &ServerSmartCatalog,
    selected: &str,
) {
    let sections = gio::ListStore::new::<gtk::StringList>();
    let mut fields = catalog.fields.iter().peekable();
    while let Some(first) = fields.next() {
        let titles = gtk::StringList::new(&[&first.title]);
        while let Some(field) = fields.next_if(|field| field.section == first.section) {
            titles.append(&field.title);
        }
        sections.append(&titles);
    }
    dropdown.set_model(Some(&gtk::FlattenListModel::new(Some(sections))));
    dropdown.set_expression(Some(gtk::PropertyExpression::new(
        gtk::StringObject::static_type(),
        None::<gtk::Expression>,
        "string",
    )));
    dropdown.set_enable_search(true);
    dropdown.set_search_match_mode(gtk::StringFilterMatchMode::Substring);
    if catalog.fields.iter().any(|field| !field.section.is_empty()) {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, header| {
            let header = header
                .downcast_ref::<gtk::ListHeader>()
                .expect("list header");
            let title = gtk::Label::builder()
                .xalign(0.0)
                .margin_top(6)
                .margin_start(6)
                .css_classes(["caption-heading", "dim-label"])
                .build();
            header.set_child(Some(&title));
        });
        // A search lists some of the fields, so a section is found by its first one's title.
        let sections = catalog
            .fields
            .iter()
            .map(|field| (field.title.clone(), field.section.clone()))
            .collect::<Vec<_>>();
        factory.connect_bind(move |_, header| {
            let header = header
                .downcast_ref::<gtk::ListHeader>()
                .expect("list header");
            let title = header
                .child()
                .and_downcast::<gtk::Label>()
                .expect("section title");
            let first = header
                .item()
                .and_downcast::<gtk::StringObject>()
                .map(|item| item.string());
            if let Some((_, section)) = sections
                .iter()
                .find(|(field, _)| Some(field.as_str()) == first.as_deref())
            {
                title.set_label(section);
            }
        });
        dropdown.set_header_factory(Some(&factory));
    }
    dropdown.set_selected(
        catalog
            .fields
            .iter()
            .position(|field| field.key == selected)
            .unwrap_or(0) as u32,
    );
}

/// A dropdown of `choices` by title, keeping a saved key that is no longer listed; it sets the
/// first one for a rule that has none yet.
fn choice_dropdown(
    mut choices: Vec<(String, String)>,
    saved: String,
    set: impl Fn(String) + 'static,
) -> gtk::DropDown {
    if !saved.is_empty() && !choices.iter().any(|(key, _)| *key == saved) {
        choices.push((saved.clone(), saved.clone()));
    }
    let selected = choices.iter().position(|(key, _)| *key == saved);
    if selected.is_none()
        && let Some((first, _)) = choices.first()
    {
        set(first.clone());
    }
    let dropdown = dropdown_from_labels(
        &choices
            .iter()
            .map(|(_, title)| title.clone())
            .collect::<Vec<_>>(),
        selected.unwrap_or(0),
    );
    dropdown.set_hexpand(true);
    dropdown.connect_selected_notify(move |dropdown| {
        if let Some((key, _)) = choices.get(dropdown.selected() as usize) {
            set(key.clone());
        }
    });
    dropdown
}

/// Stars for a rating rule, whose value counts `units` to a star.
fn rating(value: f64, units: u8, set: impl Fn(f64) + 'static) -> gtk::Box {
    let half_stars = (value * 2.0 / f64::from(units)).round().clamp(0.0, 10.0) as u8;
    let stars = crate::ratings::RatingControl::new(Some(half_stars), units >= 2);
    stars.widget().set_valign(gtk::Align::Center);
    // Its stars would spread over the rule's row.
    stars.widget().set_hexpand(false);
    stars.widget().set_halign(gtk::Align::Start);
    stars.connect_commit(move |rating| {
        set(f64::from(rating.unwrap_or(0)) * f64::from(units) / 2.0);
    });
    stars.widget().clone()
}

fn number_spin(value: f64) -> gtk::SpinButton {
    let digits = if value.fract() == 0.0 { 0 } else { 2 };
    let adjustment = gtk::Adjustment::new(value, -1_000_000_000.0, 1_000_000_000.0, 1.0, 10.0, 0.0);
    let spin = gtk::SpinButton::new(Some(&adjustment), 1.0, digits);
    spin.set_numeric(true);
    spin.set_width_chars(7);
    spin.set_valign(gtk::Align::Center);
    spin
}

fn server_title(server: SmartServer) -> &'static str {
    match server {
        SmartServer::Navidrome => "Navidrome",
        SmartServer::Plex => "Plex",
    }
}

impl Shell {
    /// Edits or makes the server's smart playlist `smart`, named `name`.
    pub(crate) fn server_smart_playlist_dialog(
        self: &Rc<Self>,
        source_id: library::SourceId,
        name: String,
        public: Option<bool>,
        smart: ServerSmartPlaylist,
        target: ServerTarget,
    ) {
        let resource = "preferences/dialogs/smart_playlist.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            dialog: adw::Dialog,
            toolbar: adw::ToolbarView,
            title: adw::WindowTitle,
            cancel: gtk::Button,
            submit: gtk::Button,
            editor_content: gtk::Box,
            editor_layout: gtk::Box,
            artwork_host: gtk::Box,
            rules_column: gtk::Box,
            name_entry: gtk::Entry,
            matching: gtk::DropDown,
            conditions_host: gtk::Box,
            conditions: gtk::ListBox,
            add_buttons: gtk::Box,
            add_rule: gtk::Button,
            add_group: gtk::Button,
            options: gtk::ListBox,
            sort_row: adw::ActionRow,
            limit_row: adw::ActionRow,
            limit: gtk::Entry,
        });
        let editing = matches!(target, ServerTarget::Edit { .. });
        let (dialog_title, submit_label) = if editing {
            (msgid("Edit Smart Playlist"), msgid("Save"))
        } else {
            (msgid("New Smart Playlist"), msgid("Create"))
        };
        dialog.set_title(&tr(dialog_title));
        title.set_title(&tr(dialog_title));
        submit.set_label(&tr(submit_label));
        name_entry.set_text(&name);
        set_dropdown_labels(
            &matching,
            &MATCHES.map(|matching| tr(smart_match_title(matching))),
            usize::from(smart.rules.root.any),
        );
        // The server's sorts take the place of Rufin's one.
        sort_row.set_visible(false);
        match smart.rules.limit {
            Some(ServerLimit::Tracks(value)) => limit.set_text(&value.to_string()),
            Some(ServerLimit::Percent(value)) => limit.set_text(&value.to_string()),
            None => {}
        }
        let limit_unit = smart.catalog.limits_by_percent.then(|| {
            let unit = dropdown_from_labels(
                &[tr(msgid("tracks")), tr(msgid("percent"))],
                usize::from(matches!(smart.rules.limit, Some(ServerLimit::Percent(_)))),
            );
            unit.set_valign(gtk::Align::Center);
            limit_row.add_suffix(&unit);
            unit
        });
        // The sorts and Add sort are a list of their own, over the limit's, so Add sort ends what it adds to.
        let sorts = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .margin_bottom(4)
            .build();
        if let Some(section) = options.parent().and_downcast::<gtk::Box>() {
            section.insert_child_after(&sorts, options.prev_sibling().as_ref());
        }
        let add_sort = adw::ButtonRow::builder()
            .title(tr(msgid("Add sort")))
            .start_icon_name("rufin-list-add-symbolic")
            .build();
        sorts.append(&add_sort);
        let public_row = public.map(|active| {
            let row = adw::SwitchRow::builder()
                .title(tr(msgid("Public")))
                .active(active)
                .build();
            options.append(&row);
            row
        });
        if !smart.editable {
            title.set_subtitle(&tr(msgid("The server reads these rules from a file")));
            for part in [
                matching.upcast_ref::<gtk::Widget>(),
                conditions_host.upcast_ref(),
                add_buttons.upcast_ref(),
                sorts.upcast_ref(),
                options.upcast_ref(),
            ] {
                part.set_sensitive(false);
            }
        } else {
            title.set_subtitle(server_title(smart.server));
        }

        conditions_host.remove(&conditions);
        let saved = smart.rules.clone();
        let editor = Rc::new_cyclic(|me: &Weak<Editor>| Editor {
            me: me.clone(),
            source_id: source_id.clone(),
            catalog: smart.catalog,
            name: name_entry,
            matching,
            list_owner: {
                let editor = me.clone();
                let owner = width_allocation_owner(&conditions, move |width| {
                    if let Some(editor) = editor.upgrade() {
                        editor.fit_rows(width);
                    }
                });
                let editor = me.clone();
                owner.set_minimum_width_callback(move || {
                    editor.upgrade().map_or(0, |editor| editor.wrapped_width())
                });
                owner
            },
            list: conditions,
            sorts,
            sort_rows: RefCell::new(Vec::new()),
            limit,
            limit_unit,
            public: public_row,
            rules: RefCell::new(smart.rules),
            rows: RefCell::new(Vec::new()),
            narrow: Cell::new(false),
        });
        let weak = Rc::downgrade(&editor);
        add_rule.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade()
                && let Some(rule) = editor.new_rule()
            {
                editor.edit(|root| root.members.push(rule));
            }
        });
        let weak = Rc::downgrade(&editor);
        add_group.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade()
                && let Some(rule) = editor.new_rule()
            {
                editor.edit(|root| {
                    root.members.push(ServerRuleNode::Group(ServerRuleGroup {
                        any: false,
                        members: vec![rule],
                    }))
                });
            }
        });
        let weak = Rc::downgrade(&editor);
        add_sort.connect_activated(move |_| {
            if let Some(editor) = weak.upgrade()
                && let Some(first) = editor.catalog.sorts.first()
            {
                let sort = ServerSort {
                    field: first.key.clone(),
                    descending: false,
                };
                editor.rules.borrow_mut().sort.push(sort);
                editor.render_sorts();
            }
        });
        conditions_host.append(&editor.list_owner);
        editor.render();
        editor.render_sorts();

        dialog.set_child(None::<&gtk::Widget>);
        dialog.set_child(Some(&crate::widgets::layout::preferred_width_owner(
            &toolbar,
            DIALOG_WIDTH,
        )));
        let (key, folder, artwork) = match target {
            ServerTarget::Edit { key, artwork } => {
                let artwork = crate::editors::playlist_artwork::ArtworkEditor::new(
                    &self.products.source,
                    &self.artwork,
                    artwork,
                    &editor_content,
                    &submit,
                    Some(Box::new(move |owner| {
                        rufin_core::playlists::regenerate_playlist_artwork(owner, key)
                    })),
                );
                let rules_editor = Rc::downgrade(&editor);
                place_artwork(
                    &artwork,
                    &editor_content,
                    &editor_layout,
                    &artwork_host,
                    &rules_column,
                    move || {
                        rules_editor
                            .upgrade()
                            .map_or(0, |editor| editor.line_width())
                    },
                );
                (Some(key), None, Some(artwork))
            }
            ServerTarget::Create { folder } => (None, folder, None),
        };
        let artwork_weak = artwork.as_ref().map(Rc::downgrade);
        // The dialog keeps the editor and the artwork while it is open.
        let lifetime = RefCell::new(Some((Rc::clone(&editor), artwork)));
        dialog.connect_closed(move |_| {
            lifetime.borrow_mut().take();
        });
        {
            let (button, editor_weak) = (submit.downgrade(), Rc::downgrade(&editor));
            let sync = Rc::new(move || {
                if let (Some(button), Some(editor)) = (button.upgrade(), editor_weak.upgrade()) {
                    button.set_sensitive(
                        playlist_name(&editor.name.text()).is_some() && editor.edited().is_some(),
                    );
                }
            });
            sync();
            for entry in [&editor.name, &editor.limit] {
                let sync = Rc::clone(&sync);
                entry.connect_changed(move |_| sync());
            }
            if let Some(unit) = &editor.limit_unit {
                unit.connect_selected_notify(move |_| sync());
            }
        }

        let close = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = close.upgrade() {
                dialog.close();
            }
        });
        let close = dialog.downgrade();
        let shell = Rc::downgrade(self);
        let editor = Rc::downgrade(&editor);
        let saved_name = name;
        submit.connect_clicked(move |submit| {
            let (Some(shell), Some(editor)) = (shell.upgrade(), editor.upgrade()) else {
                return;
            };
            let (Some(name), Some(rules)) = (playlist_name(&editor.name.text()), editor.edited())
            else {
                return;
            };
            let public_now = editor.public.as_ref().map(adw::SwitchRow::is_active);
            let Some(key) = key else {
                if let Some(dialog) = close.upgrade() {
                    dialog.close();
                }
                shell.create_playlist_and_pin(
                    name,
                    library::MemberSelection::Keys {
                        source: None,
                        keys: Vec::new().into(),
                    },
                    Some(editor.source_id.clone()),
                    public_now,
                    folder,
                    Some(rules),
                );
                return;
            };
            let artwork = artwork_weak.as_ref().and_then(Weak::upgrade);
            let change = artwork.as_ref().and_then(|artwork| artwork.change());
            let changed_name = (name != saved_name).then(|| name.clone());
            let changed_public = public_now.filter(|now| Some(*now) != public);
            let changed_rules = (rules != saved).then_some(rules);
            if let Some(artwork) = &artwork {
                artwork.set_busy(true);
            }
            submit.set_sensitive(false);
            let (dialog, submit) = (close.clone(), submit.downgrade());
            glib::spawn_future_local(async move {
                let result = rufin_core::playlists::update_playlist(
                    &shell.products.source,
                    key,
                    changed_name,
                    changed_public,
                    change,
                    changed_rules,
                )
                .await
                .map_err(|error| error.to_string());
                if let Some(artwork) = &artwork {
                    artwork.set_busy(false);
                }
                if let Some(submit) = submit.upgrade() {
                    submit.set_sensitive(true);
                }
                match result {
                    Ok(_) => {
                        if let Some(dialog) = dialog.upgrade() {
                            dialog.close();
                        }
                    }
                    Err(error) => shell.control_feedback.show_feedback_toast(error),
                }
            });
        });
        crate::widgets::popup::present_light_dismiss_dialog(&dialog, &self.chrome.window);
    }
}
