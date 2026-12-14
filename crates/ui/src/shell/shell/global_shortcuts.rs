//! Keys that work while Rufin is in the background. On Wayland the desktop owns them through
//! the global shortcuts portal: Rufin names its actions and the desktop picks the keys. On
//! Windows, macOS and X11 Rufin grabs the keys the user set.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use gtk::glib;
use rufin_core::settings::shortcuts::{
    ALT, CONTROL, KeyCombo, PRIMARY, SHIFT, SUPER, ShortcutAction,
};

use super::Shell;
use super::shortcuts::{self, PLATFORM};

/// Who owns the background keys here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GlobalKind {
    /// Wayland without the portal: none.
    Unavailable,
    /// The desktop owns them; `bound` once it has Rufin's actions, `configurable` when it
    /// opens its own dialog to change them (portal version 2). Only Linux has the portal.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Portal { bound: bool, configurable: bool },
    /// Rufin grabs the keys the user set.
    Owned,
}

#[derive(Default)]
pub(crate) struct GlobalKeys {
    backend: RefCell<Backend>,
    /// The portal's keys, by action, as the desktop words them.
    triggers: RefCell<HashMap<ShortcutAction, String>>,
    /// The page showing them, told when they change.
    changed: RefCell<Option<Box<dyn Fn()>>>,
}

#[derive(Default)]
enum Backend {
    #[default]
    Unavailable,
    #[cfg(target_os = "linux")]
    Portal(Rc<portal::Portal>),
    Owned(Owned),
}

struct Owned {
    manager: global_hotkey::GlobalHotKeyManager,
    registered: RefCell<Vec<(HotKey, ShortcutAction)>>,
}

impl GlobalKeys {
    pub(crate) fn kind(&self) -> GlobalKind {
        match &*self.backend.borrow() {
            Backend::Unavailable => GlobalKind::Unavailable,
            #[cfg(target_os = "linux")]
            Backend::Portal(portal) => GlobalKind::Portal {
                bound: portal.bound(),
                configurable: portal.configurable(),
            },
            Backend::Owned(_) => GlobalKind::Owned,
        }
    }

    /// The key the desktop gave `action`, as it words it.
    pub(crate) fn trigger(&self, action: ShortcutAction) -> Option<String> {
        self.triggers
            .borrow()
            .get(&action)
            .filter(|trigger| !trigger.is_empty())
            .cloned()
    }

    /// Tells `changed` when the kind or the desktop's keys change; one listener at a time.
    pub(crate) fn connect_changed(&self, changed: impl Fn() + 'static) {
        self.changed.replace(Some(Box::new(changed)));
    }

    /// Tells the page showing the keys that the kind or the desktop's keys changed; only the
    /// Linux portal changes them while the page is open.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn notify(&self) {
        if let Some(changed) = &*self.changed.borrow() {
            changed();
        }
    }
}

/// Finds who owns the background keys and takes the ones already set.
pub(crate) fn start(shell: &Rc<Shell>) {
    #[cfg(target_os = "linux")]
    if gtk::gdk::Display::default().is_some_and(|display| {
        gtk::prelude::ObjectExt::type_(&display)
            .name()
            .contains("Wayland")
    }) {
        portal::start(shell);
        return;
    }
    match global_hotkey::GlobalHotKeyManager::new() {
        Ok(manager) => {
            let (sender, receiver) = async_channel::unbounded::<u32>();
            global_hotkey::GlobalHotKeyEvent::set_event_handler(Some(
                move |event: global_hotkey::GlobalHotKeyEvent| {
                    if event.state() == global_hotkey::HotKeyState::Pressed {
                        let _ = sender.send_blocking(event.id());
                    }
                },
            ));
            shell
                .desktop
                .global_keys
                .backend
                .replace(Backend::Owned(Owned {
                    manager,
                    registered: RefCell::new(Vec::new()),
                }));
            let weak = Rc::downgrade(shell);
            glib::spawn_future_local(async move {
                while let Ok(id) = receiver.recv().await {
                    let Some(shell) = weak.upgrade() else { break };
                    let action = match &*shell.desktop.global_keys.backend.borrow() {
                        Backend::Owned(owned) => owned
                            .registered
                            .borrow()
                            .iter()
                            .find(|(hotkey, _)| hotkey.id() == id)
                            .map(|(_, action)| *action),
                        _ => None,
                    };
                    if let Some(action) = action {
                        shortcuts::activate(&shell, action);
                    }
                }
            });
            apply(shell);
        }
        Err(error) => tracing::warn!(%error, "global shortcuts are unavailable"),
    }
}

/// Grabs the keys the user set, where Rufin owns them.
pub(crate) fn apply(shell: &Shell) {
    let keys = &shell.desktop.global_keys;
    let backend = keys.backend.borrow();
    let Backend::Owned(owned) = &*backend else {
        return;
    };
    let wanted: Vec<(HotKey, ShortcutAction)> = {
        let settings = shell.settings.current.borrow();
        ShortcutAction::ALL
            .iter()
            .filter(|action| action.can_be_global())
            .filter_map(|&action| {
                let key = settings.input.key(action, PLATFORM, true)?;
                Some((hotkey(&key)?, action))
            })
            .collect()
    };
    let mut registered = owned.registered.borrow_mut();
    if *registered == wanted {
        return;
    }
    let old: Vec<HotKey> = registered.iter().map(|(hotkey, _)| *hotkey).collect();
    if let Err(error) = owned.manager.unregister_all(&old) {
        tracing::warn!(%error, "could not release the global shortcuts");
    }
    registered.clear();
    for (hotkey, action) in wanted {
        // Another app may hold a key; the others still work.
        match owned.manager.register(hotkey) {
            Ok(()) => registered.push((hotkey, action)),
            Err(error) => {
                tracing::warn!(%error, action = action.id(), "could not take the global shortcut")
            }
        }
    }
}

/// Asks the desktop for Rufin's background keys, which it lets the user pick.
pub(crate) fn set_up(shell: &Rc<Shell>, parent: &gtk::Widget) {
    #[cfg(target_os = "linux")]
    portal::bind(shell, Some(parent.clone()));
    #[cfg(not(target_os = "linux"))]
    let _ = (shell, parent);
}

/// Opens the desktop's own dialog for Rufin's background keys.
pub(crate) fn configure(shell: &Rc<Shell>, parent: &gtk::Widget) {
    #[cfg(target_os = "linux")]
    portal::configure(shell, parent.clone());
    #[cfg(not(target_os = "linux"))]
    let _ = (shell, parent);
}

/// The key as the grabbing library names it: a physical key, not the symbol it types.
fn hotkey(key: &KeyCombo) -> Option<HotKey> {
    let modifiers = key.modifiers_on(PLATFORM);
    let mut mods = Modifiers::empty();
    for (bit, modifier) in [
        (
            PRIMARY,
            if cfg!(target_os = "macos") {
                Modifiers::META
            } else {
                Modifiers::CONTROL
            },
        ),
        (CONTROL, Modifiers::CONTROL),
        (ALT, Modifiers::ALT),
        (SHIFT, Modifiers::SHIFT),
        (SUPER, Modifiers::META),
    ] {
        if modifiers & bit != 0 {
            mods |= modifier;
        }
    }
    Some(HotKey::new(Some(mods), code(&key.key)?))
}

fn code(key: &str) -> Option<Code> {
    let single = key.chars().next().filter(|_| key.chars().count() == 1);
    if let Some(character) = single {
        let code = match character {
            'a'..='z' => format!("Key{}", character.to_ascii_uppercase()),
            '0'..='9' => format!("Digit{character}"),
            _ => return None,
        };
        return code.parse().ok();
    }
    if let Some(number) = key.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
        return format!("F{number}").parse().ok();
    }
    Some(match key {
        "space" => Code::Space,
        "Return" => Code::Enter,
        "KP_Enter" => Code::NumpadEnter,
        "Tab" => Code::Tab,
        "Escape" => Code::Escape,
        "BackSpace" => Code::Backspace,
        "Delete" => Code::Delete,
        "Insert" => Code::Insert,
        "Home" => Code::Home,
        "End" => Code::End,
        "Page_Up" => Code::PageUp,
        "Page_Down" => Code::PageDown,
        "Left" => Code::ArrowLeft,
        "Right" => Code::ArrowRight,
        "Up" => Code::ArrowUp,
        "Down" => Code::ArrowDown,
        "comma" => Code::Comma,
        "period" => Code::Period,
        "slash" => Code::Slash,
        "backslash" => Code::Backslash,
        "semicolon" => Code::Semicolon,
        "apostrophe" => Code::Quote,
        "grave" => Code::Backquote,
        "minus" => Code::Minus,
        "equal" => Code::Equal,
        "bracketleft" => Code::BracketLeft,
        "bracketright" => Code::BracketRight,
        "AudioPlay" | "AudioPause" => Code::MediaPlayPause,
        "AudioStop" => Code::MediaStop,
        "AudioNext" => Code::MediaTrackNext,
        "AudioPrev" => Code::MediaTrackPrevious,
        "AudioRaiseVolume" => Code::AudioVolumeUp,
        "AudioLowerVolume" => Code::AudioVolumeDown,
        "AudioMute" => Code::AudioVolumeMute,
        _ => return None,
    })
}

#[cfg(target_os = "linux")]
mod portal {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::{Rc, Weak};

    use ashpd::WindowIdentifier;
    use ashpd::desktop::global_shortcuts::{
        BindShortcuts, BindShortcutsOptions, ConfigureShortcutsOptions, GlobalShortcuts,
        NewShortcut,
    };
    use ashpd::desktop::{CreateSessionOptions, Session};
    use ashpd::zbus::{OwnedObjectPath, OwnedVariant};
    use futures_util::StreamExt;
    use gtk::glib;
    use gtk::prelude::*;
    use localization::tr;
    use rufin_core::settings::shortcuts::ShortcutAction;

    use super::{Backend, Shell};
    use crate::shell::shell::shortcuts;

    pub(super) struct Portal {
        proxy: GlobalShortcuts,
        session: RefCell<Option<Rc<Session<GlobalShortcuts>>>>,
        binding: Cell<bool>,
        /// The window the desktop's Configure dialog sits on. The call returns before the
        /// dialog opens, and the desktop finds the window by this export, so it lives until
        /// the next one.
        configure_parent: RefCell<Option<WindowIdentifier>>,
    }

    impl Portal {
        pub(super) fn bound(&self) -> bool {
            self.session.borrow().is_some()
        }

        pub(super) fn configurable(&self) -> bool {
            self.proxy.version() >= 2
        }
    }

    pub(super) fn start(shell: &Rc<Shell>) {
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            // Outside a sandbox the portal knows an app only by the ID it registers, before
            // any other portal call; it binds no shortcuts for an app without one.
            if let Err(error) =
                async { ashpd::register_host_app(app_identity::APP_ID.parse()?).await }.await
            {
                tracing::warn!(%error, "could not register with the desktop portal");
            }
            let proxy = match GlobalShortcuts::new().await {
                Ok(proxy) => proxy,
                Err(error) => {
                    tracing::info!(%error, "the desktop offers no global shortcuts");
                    return;
                }
            };
            let activated = proxy.receive_activated().await;
            // ashpd drops a change whose shortcut has no key, which GNOME's portal sends once
            // the user removed every key, so the signal is read here.
            let changed = proxy.receive_signal("ShortcutsChanged").await;
            let Some(shell) = weak.upgrade() else { return };
            let portal = Rc::new(Portal {
                proxy,
                session: RefCell::new(None),
                binding: Cell::new(false),
                configure_parent: RefCell::new(None),
            });
            shell
                .desktop
                .global_keys
                .backend
                .replace(Backend::Portal(Rc::clone(&portal)));
            shell.desktop.global_keys.notify();
            match activated {
                Ok(mut activated) => {
                    let weak = Rc::downgrade(&shell);
                    glib::spawn_future_local(async move {
                        while let Some(signal) = activated.next().await {
                            let Some(shell) = weak.upgrade() else { break };
                            if let Some(action) = ShortcutAction::from_id(signal.shortcut_id()) {
                                shortcuts::activate(&shell, action);
                            }
                        }
                    });
                }
                Err(error) => tracing::warn!(%error, "could not follow the global shortcuts"),
            }
            if let Ok(mut changed) = changed {
                let weak = Rc::downgrade(&shell);
                glib::spawn_future_local(async move {
                    while let Some(message) = changed.next().await {
                        let Some(shell) = weak.upgrade() else { break };
                        type Changed = (
                            OwnedObjectPath,
                            Vec<(String, HashMap<String, OwnedVariant>)>,
                        );
                        match message.body().deserialize::<Changed>() {
                            Ok((_, shortcuts)) => show_triggers(
                                &shell,
                                shortcuts.iter().map(|(id, info)| {
                                    let trigger = info
                                        .get("trigger_description")
                                        .and_then(|trigger| <&str>::try_from(&**trigger).ok());
                                    (id.as_str(), trigger.unwrap_or_default())
                                }),
                            ),
                            Err(error) => {
                                tracing::warn!(%error, "could not read the desktop's new keys")
                            }
                        }
                    }
                });
            }
            if shell.settings.current.borrow().input.portal_shortcuts_bound {
                bind(&shell, None);
            }
        });
    }

    fn portal(shell: &Shell) -> Option<Rc<Portal>> {
        match &*shell.desktop.global_keys.backend.borrow() {
            Backend::Portal(portal) => Some(Rc::clone(portal)),
            _ => None,
        }
    }

    /// Shows the desktop's keys: each shortcut's id and its key as the desktop words it.
    fn show_triggers<'a>(shell: &Shell, bound: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let keys = &shell.desktop.global_keys;
        keys.triggers.replace(
            bound
                .into_iter()
                .filter_map(|(id, trigger)| {
                    Some((ShortcutAction::from_id(id)?, trigger.to_owned()))
                })
                .collect(),
        );
        keys.notify();
    }

    async fn parent_identifier(parent: Option<&gtk::Widget>) -> Option<WindowIdentifier> {
        let native = parent?.native()?;
        WindowIdentifier::from_native(&native).await
    }

    /// Gives the desktop Rufin's actions; the first time it asks the user for keys.
    pub(super) fn bind(shell: &Rc<Shell>, parent: Option<gtk::Widget>) {
        let Some(portal) = portal(shell) else { return };
        if portal.binding.replace(true) {
            return;
        }
        let weak: Weak<Shell> = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            let identifier = parent_identifier(parent.as_ref()).await;
            let result = new_session(&portal, identifier.as_ref()).await;
            portal.binding.set(false);
            let Some(shell) = weak.upgrade() else { return };
            match result {
                Ok((session, bound)) => {
                    adopt(&portal, &shell, session, &bound).await;
                    if !shell.settings.current.borrow().input.portal_shortcuts_bound {
                        if let Err(error) =
                            shell.settings.persistence.set_portal_shortcuts_bound(true)
                        {
                            tracing::warn!(%error, "could not save the global shortcuts setup");
                        }
                        shell.settings.sync();
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "the desktop did not bind the global shortcuts");
                    shell.desktop.global_keys.notify();
                }
            }
        });
    }

    /// A new session that the desktop took every global action in, asking the user for keys
    /// only for an action it has not seen.
    async fn new_session(
        portal: &Portal,
        identifier: Option<&WindowIdentifier>,
    ) -> Result<(Session<GlobalShortcuts>, BindShortcuts), ashpd::Error> {
        let actions: Vec<NewShortcut> = ShortcutAction::ALL
            .iter()
            .filter(|action| action.can_be_global())
            .map(|action| NewShortcut::new(action.id(), tr(action.title())))
            .collect();
        let session = portal
            .proxy
            .create_session(CreateSessionOptions::default())
            .await?;
        let bound = portal
            .proxy
            .bind_shortcuts(
                &session,
                &actions,
                identifier,
                BindShortcutsOptions::default(),
            )
            .await?
            .response()?;
        Ok((session, bound))
    }

    /// Makes `session` Rufin's, closing the one before, and shows its keys.
    async fn adopt(
        portal: &Portal,
        shell: &Shell,
        session: Session<GlobalShortcuts>,
        bound: &BindShortcuts,
    ) -> Rc<Session<GlobalShortcuts>> {
        let session = Rc::new(session);
        if let Some(previous) = portal.session.replace(Some(Rc::clone(&session))) {
            let _ = previous.close().await;
        }
        show_triggers(
            shell,
            bound
                .shortcuts()
                .iter()
                .map(|shortcut| (shortcut.id(), shortcut.trigger_description())),
        );
        session
    }

    /// Opens the desktop's dialog for Rufin's keys. GNOME's portal opens nothing on a session
    /// whose every key the user removed, so the actions go to a new session first, which a
    /// desktop takes without asking for keys it already has.
    pub(super) fn configure(shell: &Rc<Shell>, parent: gtk::Widget) {
        let Some(portal) = portal(shell) else { return };
        if portal.binding.replace(true) {
            return;
        }
        let weak: Weak<Shell> = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            let identifier = parent_identifier(Some(&parent)).await;
            let result = new_session(&portal, identifier.as_ref()).await;
            portal.binding.set(false);
            let Some(shell) = weak.upgrade() else { return };
            let session = match result {
                Ok((session, bound)) => adopt(&portal, &shell, session, &bound).await,
                Err(error) => {
                    tracing::warn!(%error, "the desktop did not bind the global shortcuts");
                    return;
                }
            };
            if let Err(error) = portal
                .proxy
                .configure_shortcuts(
                    &session,
                    identifier.as_ref(),
                    ConfigureShortcutsOptions::default(),
                )
                .await
            {
                tracing::warn!(%error, "could not open the desktop's shortcuts dialog");
            }
            portal.configure_parent.replace(identifier);
        });
    }
}
