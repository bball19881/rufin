//! A room's chat beside its queue: what members say and what happens in the room, one feed.
use std::cell::Cell;

use adw::prelude::*;
use rufin_core::room::{RoomAction, RoomLine, RoomView};

pub(crate) struct RoomChat {
    /// The chat, which the Chat tab of the panel showing it holds.
    pub(crate) chat: gtk::Box,
    scroller: gtk::ScrolledWindow,
    lines: gtk::ListBox,
    entry: gtk::Entry,
    send: gtk::Button,
    /// The last line shown, and the last one the listener saw with the chat open.
    shown: Cell<u64>,
    seen: Cell<u64>,
    /// The lines from others the listener has not seen.
    unread: Cell<usize>,
}

impl RoomChat {
    pub(crate) fn new(
        chat: gtk::Box,
        scroller: gtk::ScrolledWindow,
        lines: gtk::ListBox,
        entry: gtk::Entry,
        send: gtk::Button,
    ) -> Self {
        Self {
            chat,
            scroller,
            lines,
            entry,
            send,
            shown: Cell::new(0),
            seen: Cell::new(0),
            unread: Cell::new(0),
        }
    }

    /// The chat is on screen: a panel's Chat tab is open where it shows.
    fn chatting(&self) -> bool {
        self.chat.is_mapped()
    }

    pub(crate) fn unread(&self) -> usize {
        self.unread.get()
    }

    /// Shows the room's chat, or none outside a room.
    pub(crate) fn show(&self, room: Option<&RoomView>) {
        let Some(room) = room else {
            while let Some(row) = self.lines.row_at_index(0) {
                self.lines.remove(&row);
            }
            self.shown.set(0);
            self.seen.set(0);
            self.unread.set(0);
            return;
        };
        let added = (room.feed.iter())
            .filter(|line| line.serial > self.shown.get())
            .collect::<Vec<_>>();
        for line in &added {
            self.lines.append(&row(line));
        }
        if let Some(last) = added.last() {
            self.shown.set(last.serial);
            // The newest line comes into view.
            let adjustment = self.scroller.vadjustment();
            gtk::glib::idle_add_local_once(move || {
                adjustment.set_value(adjustment.upper() - adjustment.page_size());
            });
        }
        // The room keeps so many lines: older rows go with them.
        let kept = room.feed.len() as i32;
        while self.lines.observe_children().n_items() as i32 > kept {
            match self.lines.row_at_index(0) {
                Some(row) => self.lines.remove(&row),
                None => break,
            }
        }
        if self.chatting() {
            self.seen.set(self.shown.get());
        }
        self.unread.set(
            (room.feed.iter())
                .filter(|line| !line.you && !line.activity && line.serial > self.seen.get())
                .count(),
        );
    }

    /// The chat came on screen: what it shows is seen, and the field takes the keys.
    pub(crate) fn opened(&self) {
        self.seen.set(self.shown.get());
        self.unread.set(0);
        self.entry.grab_focus();
    }
}

/// One line of the chat: what happened, centred and quiet; a message under its sender's name and
/// when it came, the listener's own under its time at the other side; a few emoji alone, large.
fn row(line: &RoomLine) -> gtk::ListBoxRow {
    let text = gtk::Label::builder()
        .label(&line.text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(!line.activity)
        .xalign(0.0)
        .build();
    // A message's web addresses open in the browser.
    if !line.activity && line.text.contains("http") {
        text.set_markup(&linked(&line.text));
    }
    let content = if line.activity {
        text.set_xalign(0.5);
        text.set_justify(gtk::Justification::Center);
        text.add_css_class("dim-label");
        text.add_css_class("caption");
        text.upcast::<gtk::Widget>()
    } else {
        text.add_css_class(match (line.large, line.you) {
            (true, _) => "room-emoji",
            (false, true) => "room-bubble-own",
            (false, false) => "room-bubble",
        });
        let message = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .halign(if line.you {
                gtk::Align::End
            } else {
                gtk::Align::Start
            })
            .build();
        let heading = match (line.you, line.time.is_empty()) {
            (true, _) => line.time.clone(),
            (false, true) => line.name.clone(),
            (false, false) => format!("{} · {}", line.name, line.time),
        };
        let name = gtk::Label::builder()
            .label(&heading)
            .xalign(if line.you { 1.0 } else { 0.0 })
            .build();
        name.add_css_class("caption-heading");
        name.add_css_class("dim-label");
        if !heading.is_empty() {
            message.append(&name);
        }
        message.append(&text);
        if line.you {
            message.upcast()
        } else {
            // Others' messages stand beside who said them.
            let avatar = adw::Avatar::new(28, None, true);
            avatar.set_valign(gtk::Align::End);
            crate::preferences::preferences::rooms::show_avatar(&avatar, &line.name, &line.avatar);
            let said = gtk::Box::builder()
                .spacing(8)
                .halign(gtk::Align::Start)
                .build();
            said.append(&avatar);
            said.append(&message);
            said.upcast()
        }
    };
    gtk::ListBoxRow::builder()
        .child(&content)
        .activatable(false)
        .css_classes(["room-line"])
        .build()
}

/// Binds the composer: what the listener types goes to the room.
pub(crate) fn connect(
    player: &std::rc::Rc<crate::player::PlayerUi>,
    window: &crate::shell::shell::Shell,
) {
    let chat = &player.right_panel.room_chat;
    let (room, runtime) = (
        window.products.room.clone(),
        window.products.runtime.clone(),
    );
    let say = move |entry: &gtk::Entry| {
        let text = entry.text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        entry.set_text("");
        let room = room.clone();
        runtime.spawn(async move {
            let _ = room.execute(RoomAction::Say { text }).await;
        });
    };
    let said = say.clone();
    chat.entry.connect_activate(move |entry| said(entry));
    let entry = chat.entry.downgrade();
    chat.send.connect_clicked(move |_| {
        if let Some(entry) = entry.upgrade() {
            say(&entry);
        }
    });
}

/// A message as markup whose `http` and `https` addresses are links; the rest is plain text.
fn linked(text: &str) -> String {
    let mut markup = String::new();
    let mut rest = text;
    while let Some(start) = (rest.find("https://").into_iter())
        .chain(rest.find("http://"))
        .min()
    {
        let (before, address) = rest.split_at(start);
        markup.push_str(&gtk::glib::markup_escape_text(before));
        let end = address.find(char::is_whitespace).unwrap_or(address.len());
        // Punctuation that closes a sentence is not part of the address.
        let link = (address.split_at(end).0)
            .trim_end_matches(['.', ',', '!', '?', ';', ':', ')', '\'', '"']);
        let escaped = gtk::glib::markup_escape_text(link);
        markup.push_str(&format!("<a href=\"{escaped}\">{escaped}</a>"));
        rest = address.split_at(link.len()).1;
    }
    markup.push_str(&gtk::glib::markup_escape_text(rest));
    markup
}
