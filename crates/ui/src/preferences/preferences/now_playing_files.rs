//! The Now playing files page of Integrations: the switch, the folder, the text files with their
//! templates and the cover.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use localization::tr;
use rufin_core::presence::files::{self, TextFile};

use crate::shell::shell::Shell;

pub(super) fn bind(shell: &Rc<Shell>, builder: &gtk::Builder) {
    let resource = "preferences/integrations.ui";
    crate::objects!(builder, resource, {
        now_playing_files_row: adw::SwitchRow,
        now_playing_folder_row: adw::ActionRow,
        now_playing_folder_button: gtk::Button,
        now_playing_texts: adw::PreferencesGroup,
        now_playing_add_text: adw::ActionRow,
        now_playing_cover_row: adw::SwitchRow,
        now_playing_cover_name_row: adw::EntryRow,
    });
    shell.settings.bind_switch(
        &now_playing_files_row,
        "now playing files setting",
        |settings| &mut settings.now_playing_files.enabled,
        |_| {},
    );
    shell.settings.bind_switch(
        &now_playing_cover_row,
        "now playing cover setting",
        |settings| &mut settings.now_playing_files.cover,
        |_| {},
    );

    let rows: Rc<RefCell<Vec<adw::ActionRow>>> = Rc::default();
    let shown = {
        let (shell, folder, group, add, name, rows) = (
            Rc::downgrade(shell),
            now_playing_folder_row.downgrade(),
            now_playing_texts.downgrade(),
            now_playing_add_text.downgrade(),
            now_playing_cover_name_row.downgrade(),
            Rc::clone(&rows),
        );
        move |settings: &rufin_core::settings::Settings| {
            let files = &settings.now_playing_files;
            if let Some(folder) = folder.upgrade() {
                folder.set_subtitle(&if files.folder.is_empty() {
                    tr("None chosen")
                } else {
                    glib::markup_escape_text(&files.folder).to_string()
                });
            }
            if let Some(name) = name.upgrade()
                && name.text() != files.cover_name
            {
                name.set_text(&files.cover_name);
            }
            if let (Some(shell), Some(group), Some(add)) =
                (shell.upgrade(), group.upgrade(), add.upgrade())
            {
                show_texts(&shell, &group, &add, &rows, &files.texts);
            }
        }
    };
    shown(&shell.settings.current.borrow());
    shell
        .settings
        .refresh_while_mapped(&now_playing_texts, shown);

    let picker = Rc::downgrade(shell);
    now_playing_folder_button.connect_clicked(move |_| {
        let Some(shell) = picker.upgrade() else {
            return;
        };
        let dialog = gtk::FileDialog::builder()
            .title(tr("Choose Folder"))
            .build();
        glib::spawn_future_local(async move {
            let picked = dialog
                .select_folder_future(Some(&shell.chrome.window))
                .await;
            if let Some(path) = picked.ok().and_then(|picked| picked.path()) {
                shell.settings.set_app_setting(
                    "now playing folder setting",
                    path.to_string_lossy().into_owned(),
                    |settings| &mut settings.now_playing_files.folder,
                );
            }
        });
    });

    let naming = Rc::downgrade(shell);
    now_playing_cover_name_row.connect_apply(move |row| {
        let Some(shell) = naming.upgrade() else {
            return;
        };
        let name = row.text().trim().to_string();
        if name.is_empty() {
            row.set_text(&shell.settings.current.borrow().now_playing_files.cover_name);
            return;
        }
        shell
            .settings
            .set_app_setting("now playing cover name setting", name, |settings| {
                &mut settings.now_playing_files.cover_name
            });
    });

    let adding = Rc::downgrade(shell);
    now_playing_add_text.connect_activated(move |_| {
        if let Some(shell) = adding.upgrade() {
            edit_text(&shell, None);
        }
    });
}

/// One row a text file, before the Add row.
fn show_texts(
    shell: &Rc<Shell>,
    group: &adw::PreferencesGroup,
    add: &adw::ActionRow,
    rows: &RefCell<Vec<adw::ActionRow>>,
    texts: &[TextFile],
) {
    for row in rows.borrow_mut().drain(..) {
        group.remove(&row);
    }
    // The Add row stays last.
    group.remove(add);
    for (index, text) in texts.iter().enumerate() {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&text.name).as_str())
            .subtitle(glib::markup_escape_text(&text.template).as_str())
            .build();
        let edit = gtk::Button::builder()
            .icon_name("rufin-document-edit-symbolic")
            .tooltip_text(tr("Edit"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let remove = gtk::Button::builder()
            .icon_name("rufin-user-trash-symbolic")
            .tooltip_text(tr("Remove"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        row.add_suffix(&edit);
        row.add_suffix(&remove);
        row.set_activatable_widget(Some(&edit));
        let editing = Rc::downgrade(shell);
        edit.connect_clicked(move |_| {
            if let Some(shell) = editing.upgrade() {
                edit_text(&shell, Some(index));
            }
        });
        let removing = Rc::downgrade(shell);
        remove.connect_clicked(move |_| {
            if let Some(shell) = removing.upgrade() {
                shell
                    .settings
                    .update_app_settings("now playing text files setting", |settings| {
                        let texts = &mut settings.now_playing_files.texts;
                        (index < texts.len()).then(|| texts.remove(index)).is_some()
                    });
            }
        });
        group.add(&row);
        rows.borrow_mut().push(row);
    }
    group.add(add);
}

/// Asks for a text file's name and template: a new one with no index, else the one at it.
fn edit_text(shell: &Rc<Shell>, index: Option<usize>) {
    let editing = index.and_then(|index| {
        shell
            .settings
            .current
            .borrow()
            .now_playing_files
            .texts
            .get(index)
            .cloned()
    });
    let dialog = adw::AlertDialog::builder().heading(tr("Text file")).build();
    let fields = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let name = adw::EntryRow::builder().title(tr("File name")).build();
    let template = adw::EntryRow::builder().title(tr("Contents")).build();
    if let Some(text) = &editing {
        name.set_text(&text.name);
        template.set_text(&text.template);
    }
    fields.append(&name);
    fields.append(&template);

    let insert = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(6)
        .row_spacing(6)
        .min_children_per_line(3)
        .max_children_per_line(4)
        .build();
    for (field, label) in files::FIELDS {
        let button = gtk::Button::builder().label(tr(label)).build();
        let template = template.downgrade();
        button.connect_clicked(move |_| {
            let Some(template) = template.upgrade() else {
                return;
            };
            let mut at = template.position();
            template.insert_text(&format!("{{{field}}}"), &mut at);
            template.set_position(at);
            template.grab_focus_without_selecting();
        });
        insert.insert(&button, -1);
    }

    let preview = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .selectable(true)
        .css_classes(["monospace"])
        .build();
    let previewing = Rc::downgrade(shell);
    let show_preview = move |template: &adw::EntryRow, preview: &gtk::Label| {
        let Some(shell) = previewing.upgrade() else {
            return;
        };
        let view = shell.products.playback.updates.current();
        let transport = view
            .as_ref()
            .map(|view| &view.transport)
            .filter(|transport| transport.current.is_some());
        match transport {
            Some(transport) => {
                preview.remove_css_class("dim-label");
                preview.set_label(&files::render(&template.text(), Some(transport)));
            }
            None => {
                preview.add_css_class("dim-label");
                preview.set_label(&tr("Nothing plays now"));
            }
        }
    };
    show_preview(&template, &preview);
    let previewed = preview.downgrade();
    template.connect_changed(move |template| {
        if let Some(preview) = previewed.upgrade() {
            show_preview(template, &preview);
        }
    });

    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();
    content.append(&fields);
    content.append(&heading(&tr("Insert")));
    content.append(&insert);
    content.append(&heading(&tr("Now")));
    content.append(&preview);
    dialog.set_extra_child(Some(&content));
    dialog.set_focus(Some(&name));
    let (cancel, save) = (tr("Cancel"), tr("Save"));
    dialog.add_responses(&[("cancel", cancel.as_str()), ("save", save.as_str())]);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    let valid = {
        let (dialog, name) = (dialog.downgrade(), name.downgrade());
        move || {
            if let (Some(dialog), Some(name)) = (dialog.upgrade(), name.upgrade()) {
                dialog.set_response_enabled("save", !name.text().trim().is_empty());
            }
        }
    };
    valid();
    name.connect_changed(move |_| valid());
    crate::widgets::popup::install_light_dismiss(&dialog);
    let saving = Rc::downgrade(shell);
    dialog.choose(
        Some(&shell.chrome.window),
        None::<&gtk::gio::Cancellable>,
        move |response| {
            let Some(shell) = saving.upgrade() else {
                return;
            };
            if response.as_str() != "save" {
                return;
            }
            let text = TextFile {
                name: name.text().trim().to_string(),
                template: template.text().to_string(),
            };
            shell
                .settings
                .update_app_settings("now playing text files setting", |settings| {
                    let texts = &mut settings.now_playing_files.texts;
                    match index.and_then(|index| texts.get_mut(index)) {
                        Some(held) if *held == text => return false,
                        Some(held) => *held = text,
                        None => texts.push(text),
                    }
                    true
                });
        },
    );
}

fn heading(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(["heading"])
        .build()
}
