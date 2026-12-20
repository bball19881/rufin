//! The queue's history, in the queue's place in its panel: the queues this device kept, what
//! the profile's other devices last played, and the queues servers keep.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use rufin_core::queue_history::{self, HistoryId, HistoryRow, QueueHistory, ServerRow};

use crate::shell::shell::Shell;
use crate::widgets::artwork::ArtworkTile;

const COVER_SIZE: i32 = 40;

/// One group of the list under its caption, shown while it has rows.
struct Section {
    root: gtk::Box,
    rows: gtk::ListBox,
}

impl Section {
    fn show(&self, rows: impl Iterator<Item = adw::ActionRow>) {
        self.rows.remove_all();
        for row in rows {
            self.rows.append(&row);
        }
        self.root.set_visible(self.rows.first_child().is_some());
    }
}

pub(crate) struct QueueHistoryPage {
    /// The list, which the Queues tab of the panel showing it holds.
    pub(crate) root: gtk::Box,
    scroller: gtk::ScrolledWindow,
    empty: gtk::Box,
    devices: Section,
    servers: Section,
    queues: Section,
    /// Counts the openings: what answers an earlier one is not shown.
    opened: Cell<u64>,
    /// A queue is being brought back or saved.
    busy: Cell<bool>,
    /// The servers' rows as shown, which a server's answer fills in.
    server_rows: RefCell<Vec<ServerRow>>,
}

impl QueueHistoryPage {
    pub(super) fn new(builder: &gtk::Builder, resource: &str) -> Self {
        crate::objects!(builder, resource, {
            queue_history: gtk::Box,
            queue_history_scroller: gtk::ScrolledWindow,
            queue_history_empty: gtk::Box,
            queue_history_devices_section: gtk::Box,
            queue_history_devices: gtk::ListBox,
            queue_history_servers_section: gtk::Box,
            queue_history_servers: gtk::ListBox,
            queue_history_queues_section: gtk::Box,
            queue_history_queues: gtk::ListBox,
        });
        Self {
            root: queue_history,
            scroller: queue_history_scroller,
            empty: queue_history_empty,
            devices: Section {
                root: queue_history_devices_section,
                rows: queue_history_devices,
            },
            servers: Section {
                root: queue_history_servers_section,
                rows: queue_history_servers,
            },
            queues: Section {
                root: queue_history_queues_section,
                rows: queue_history_queues,
            },
            opened: Cell::new(0),
            busy: Cell::new(false),
            server_rows: RefCell::new(Vec::new()),
        }
    }

    /// Shows the list, or that there is nothing in it.
    fn show(&self, shell: &Rc<Shell>, history: QueueHistory) {
        let rows = |rows: &[HistoryRow]| {
            (rows.iter().map(|row| queue_row(shell, row))).collect::<Vec<_>>()
        };
        self.devices.show(rows(&history.devices).into_iter());
        self.queues.show(rows(&history.queues).into_iter());
        self.show_servers(shell, history.servers);
        let any = [&self.devices, &self.servers, &self.queues]
            .iter()
            .any(|section| section.root.get_visible());
        self.scroller.set_visible(any);
        self.empty.set_visible(!any);
    }

    fn show_servers(&self, shell: &Rc<Shell>, rows: Vec<ServerRow>) {
        (self.servers).show(rows.iter().map(|row| server_row(shell, row)));
        self.server_rows.replace(rows);
    }
}

fn page(shell: &Shell) -> &QueueHistoryPage {
    &shell.player_ui.right_panel.history
}

/// What `work` answers on the runtime; one that ended without an answer says why.
fn on_runtime<T, Work>(
    shell: &Shell,
    work: Work,
) -> impl Future<Output = Result<T, String>> + use<T, Work>
where
    T: Send + 'static,
    Work: Future<Output = Result<T, String>> + Send + 'static,
{
    let task = shell.products.runtime.spawn(work);
    async move { task.await.unwrap_or_else(|error| Err(error.to_string())) }
}

/// Reads the history anew as the Queues tab opens: the list at once, then what each server
/// keeps.
pub(crate) fn open(shell: &Rc<Shell>) {
    let history = page(shell);
    let opened = history.opened.get() + 1;
    history.opened.set(opened);
    history.scroller.set_visible(false);
    history.empty.set_visible(false);
    history.scroller.vadjustment().set_value(0.0);
    let products = shell.products.clone();
    let listed = on_runtime(shell, async move { queue_history::list(&products).await });
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let listed = listed.await;
        let Some(shell) = weak.upgrade() else {
            return;
        };
        let history = page(&shell);
        if history.opened.get() != opened {
            return;
        }
        match listed {
            Ok(listed) => {
                history.show(&shell, listed);
                ask_servers(&shell);
            }
            Err(error) => shell.control_feedback.show_feedback_toast(error),
        }
    });
}

/// Asks the servers what they keep, and shows their rows again with the answers.
fn ask_servers(shell: &Rc<Shell>) {
    let history = page(shell);
    let rows = history.server_rows.borrow().clone();
    if rows.is_empty() {
        return;
    }
    let opened = history.opened.get();
    let products = shell.products.clone();
    let asked = on_runtime(shell, async move {
        Ok(queue_history::server_rows(&products, rows).await)
    });
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let (Ok(rows), Some(shell)) = (asked.await, weak.upgrade()) else {
            return;
        };
        let history = page(&shell);
        if history.opened.get() == opened {
            history.show_servers(&shell, rows);
        }
    });
}

/// Brings a queue back and returns to Up next, which then shows it.
pub(crate) fn restore(shell: &Rc<Shell>, id: HistoryId) {
    if page(shell).busy.replace(true) {
        return;
    }
    let products = shell.products.clone();
    let restored = on_runtime(
        shell,
        async move { queue_history::restore(&products, id).await },
    );
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let restored = restored.await;
        let Some(shell) = weak.upgrade() else {
            return;
        };
        let history = page(&shell);
        history.busy.set(false);
        match restored {
            Ok(()) => shell.player_ui.show_up_next(),
            Err(error) => shell.control_feedback.show_feedback_toast(error),
        }
    });
}

/// Saves this player's queue to a server, whose row then says so.
fn save(shell: &Rc<Shell>, source: String) {
    if page(shell).busy.replace(true) {
        return;
    }
    let products = shell.products.clone();
    let saved = on_runtime(shell, async move {
        queue_history::save_to_server(&products, source).await
    });
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let saved = saved.await;
        let Some(shell) = weak.upgrade() else {
            return;
        };
        page(&shell).busy.set(false);
        match saved {
            Ok(note) => {
                if let Some(note) = note {
                    shell.control_feedback.show_feedback_toast(note);
                }
                ask_servers(&shell);
            }
            Err(error) => shell.control_feedback.show_feedback_toast(error),
        }
    });
}

/// A past queue, here or on another device: activating it brings it back.
fn queue_row(shell: &Rc<Shell>, queue: &HistoryRow) -> adw::ActionRow {
    let resource = "player/queue_history_row.ui";
    let builder = crate::ui_resource::builder(resource);
    crate::objects!(builder, resource, {
        row: adw::ActionRow,
        cover: gtk::Box,
        when: gtk::Label,
    });
    row.set_title(&queue.title);
    row.set_subtitle(&queue.subtitle);
    when.set_text(&queue.when);
    let tile = ArtworkTile::new(COVER_SIZE);
    tile.area.add_css_class("queue-history-pile");
    let binding = (queue.track.as_ref()).and_then(|track| track.artwork_binding.as_deref());
    shell.artwork.bind_artwork_tile(
        &tile,
        crate::widgets::library_fields::opaque_artwork(binding),
        COVER_SIZE,
    );
    cover.append(&tile.widget());
    let weak = Rc::downgrade(shell);
    let id = queue.id.clone();
    row.connect_activated(move |_| {
        if let Some(shell) = weak.upgrade() {
            restore(&shell, id.clone());
        }
    });
    row
}

/// A server that keeps a queue: what it keeps, and the buttons that restore and save it.
fn server_row(shell: &Rc<Shell>, server: &ServerRow) -> adw::ActionRow {
    let resource = "player/queue_history_server.ui";
    let builder = crate::ui_resource::builder(resource);
    crate::objects!(builder, resource, {
        row: adw::ActionRow,
        icon: gtk::Image,
        restore: gtk::Button,
        save: gtk::Button,
    });
    row.set_title(&server.name);
    row.set_subtitle(&server.subtitle);
    icon.set_icon_name(Some(&server.icon));
    restore.set_sensitive(server.restore);
    save.set_sensitive(server.save);
    if !server.save && !server.refusal.is_empty() {
        save.set_tooltip_text(Some(&server.refusal));
    }
    let weak = Rc::downgrade(shell);
    let source = server.source.clone();
    restore.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            self::restore(
                &shell,
                HistoryId::Server {
                    source: source.clone(),
                },
            );
        }
    });
    let weak = Rc::downgrade(shell);
    let source = server.source.clone();
    save.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            self::save(&shell, source.clone());
        }
    });
    row
}
