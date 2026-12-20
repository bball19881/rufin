pub(crate) mod lifecycle;

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use adw::prelude::*;
#[cfg(target_os = "linux")]
use ashpd::desktop::background::Background;
use gtk::glib;
use playback::{CurrentMedia, PlaybackView, PositionDiscontinuity, TransportStatus};
use tracing::{info, warn};

use crate::shell::shell::Shell;
use crate::widgets::artwork::THUMB_COVER_SIZE;
use rufin_core::settings::Settings as UiSettings;

/// Shells show media-control art large and read it from our cache with no size limit.
const MEDIA_CONTROLS_ARTWORK_SIZE: u32 = 512;
const TRAY_POLL_INTERVAL: Duration = Duration::from_millis(120);
const QUIT_POLL_INTERVAL: Duration = Duration::from_millis(50);
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BackgroundAccess {
    Unavailable,
    Pending,
    Granted,
    Denied,
}

pub(crate) struct DesktopState {
    pub(crate) media_controls: Rc<desktop_integration::MediaControls>,
    pub(crate) notifications: Rc<desktop_integration::Notifications>,
    tray: RefCell<Option<desktop_integration::Tray>>,
    tray_command_source: RefCell<Option<glib::SourceId>>,
    /// GTK's cookie while playback keeps the computer from suspending; 0 when GTK refused.
    suspend_inhibit: Cell<Option<u32>>,
    #[cfg(target_os = "linux")]
    background_access: Cell<BackgroundAccess>,
    pub(crate) global_keys: crate::shell::shell::global_shortcuts::GlobalKeys,
}

impl DesktopState {
    pub(crate) fn new(
        application: &adw::Application,
        transport: std::sync::Arc<rufin_core::playback::PlaybackOwner>,
    ) -> Self {
        let weak = application.downgrade();
        let favorite_application = application.downgrade();
        Self {
            media_controls: desktop_integration::MediaControls::start(
                transport,
                move |uri| {
                    if let Some(application) = weak.upgrade() {
                        application.open(&[gtk::gio::File::for_uri(uri)], "");
                    }
                },
                move || {
                    // The main window keeps its actions while it is closed to the tray.
                    let Some(application) = favorite_application.upgrade() else {
                        return;
                    };
                    if let Some(window) = application.windows().into_iter().find_map(|window| {
                        window
                            .downcast::<gtk::ApplicationWindow>()
                            .ok()
                            .filter(|window| window.has_action("toggle-favorite"))
                    }) {
                        gtk::gio::prelude::ActionGroupExt::activate_action(
                            &window,
                            "toggle-favorite",
                            None,
                        );
                    }
                },
            ),
            notifications: desktop_integration::Notifications::new(application.clone().upcast()),
            tray: RefCell::new(None),
            tray_command_source: RefCell::new(None),
            suspend_inhibit: Cell::new(None),
            #[cfg(target_os = "linux")]
            background_access: Cell::new(BackgroundAccess::Unavailable),
            global_keys: Default::default(),
        }
    }
}

pub(crate) fn now_playing_notification_can_send(
    settings: &UiSettings,
    player: Option<&PlaybackView>,
) -> bool {
    desktop_integration::now_playing_notification_can_send(settings.allows_notifications(), player)
}

pub(crate) fn now_playing_notification_should_withdraw(
    settings: &UiSettings,
    player: Option<&PlaybackView>,
) -> bool {
    desktop_integration::now_playing_notification_should_withdraw(
        settings.allows_notifications(),
        player,
    )
}

impl Shell {
    pub(crate) fn request_quit(self: &Rc<Self>, reason: &'static str) {
        if self.quitting.replace(true) {
            return;
        }
        info!(reason, "stopping Rufin");
        self.web_controller.stop();
        self.save_window_state();
        self.chrome.window.set_visible(false);
        self.shutdown_tray();
        #[cfg(target_os = "windows")]
        desktop_integration::jump_list::clear();

        let products = self.products.clone();
        let storage_reset = Rc::clone(&self.storage_reset);
        let resetting = storage_reset.borrow().is_some();
        let (completed, completion) = channel();
        if let Err(error) = std::thread::Builder::new()
            .name("rufin-shutdown".to_string())
            .spawn(move || {
                let _ = completed.send(products.shutdown(resetting));
            })
        {
            if resetting {
                storage_reset.replace(Some(Err(error.to_string())));
            }
            warn!(%error, "could not start playback shutdown");
            self.chrome.application.quit();
            return;
        }

        let application = self.chrome.application.clone();
        let started_at = Instant::now();
        glib::timeout_add_local(QUIT_POLL_INTERVAL, move || match completion.try_recv() {
            Ok(result) => {
                if let Err(error) = result {
                    warn!(%error, "could not finish saving settings and storage");
                    if resetting {
                        storage_reset.replace(Some(Err(error)));
                    }
                }
                info!(
                    elapsed_ms = started_at.elapsed().as_millis(),
                    "playback shutdown finished"
                );
                application.quit();
                glib::ControlFlow::Break
            }
            Err(TryRecvError::Disconnected) => {
                if resetting {
                    storage_reset.replace(Some(Err(
                        "Rufin could not finish closing its storage".into()
                    )));
                }
                warn!(
                    elapsed_ms = started_at.elapsed().as_millis(),
                    "playback shutdown worker stopped before reporting completion"
                );
                application.quit();
                glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) if !resetting && started_at.elapsed() >= QUIT_TIMEOUT => {
                warn!(
                    elapsed_ms = started_at.elapsed().as_millis(),
                    "playback shutdown did not finish before the quit deadline"
                );
                application.quit();
                glib::ControlFlow::Break
            }
            Err(TryRecvError::Empty) => glib::ControlFlow::Continue,
        });
    }

    pub(crate) fn notify_now_playing(self: &Rc<Self>, player: Option<&PlaybackView>) {
        self.observe_now_playing_notification(player, false);
    }

    pub(crate) fn refresh_now_playing_notification(self: &Rc<Self>, player: Option<&PlaybackView>) {
        self.observe_now_playing_notification(player, true);
    }

    fn observe_now_playing_notification(
        self: &Rc<Self>,
        player: Option<&PlaybackView>,
        refresh_current: bool,
    ) {
        let artwork = player.and_then(|player| {
            self.cached_cover(player.transport.current.as_ref()?, THUMB_COVER_SIZE)
        });
        self.desktop.notifications.observe(
            player,
            self.settings.current.borrow().allows_notifications(),
            artwork,
            refresh_current,
        );
    }

    pub(crate) fn withdraw_now_playing_notification(&self) {
        self.desktop.notifications.withdraw();
    }

    /// Keeps the computer awake while music plays, as the session counts playback as idle.
    pub(crate) fn update_suspend_inhibit(&self, player: &PlaybackView) {
        let playing = matches!(
            player.transport.effective_state(),
            TransportStatus::Resolving | TransportStatus::Buffering | TransportStatus::Playing
        );
        let inhibit = &self.desktop.suspend_inhibit;
        match (playing, inhibit.get()) {
            (true, None) => inhibit.set(Some(self.chrome.application.inhibit(
                Some(&self.chrome.window),
                gtk::ApplicationInhibitFlags::SUSPEND,
                Some(&localization::tr("Playing")),
            ))),
            (false, Some(cookie)) => {
                if cookie != 0 {
                    self.chrome.application.uninhibit(cookie);
                }
                inhibit.set(None);
            }
            _ => {}
        }
    }

    pub(crate) fn update_media_controls(&self) {
        self.update_media_controls_after(None);
    }

    pub(crate) fn update_media_controls_after(&self, discontinuity: Option<PositionDiscontinuity>) {
        let playback = self.player_ui.selected_playback();
        let art_url = playback.as_ref().and_then(|playback| {
            playback
                .transport
                .current
                .as_ref()
                .and_then(|media| self.current_art_url(media))
        });
        let lyrics = self
            .player_ui
            .selected_lyrics()
            .and_then(|lyrics| lyrics.projection.borrow().text(0));
        self.desktop
            .media_controls
            .observe(playback.as_deref(), art_url, lyrics, discontinuity);
    }

    pub(crate) fn update_media_controls_position_after(
        &self,
        position_millis: Option<u64>,
        discontinuity: Option<PositionDiscontinuity>,
    ) {
        self.desktop
            .media_controls
            .observe_position(position_millis, discontinuity);
    }

    fn current_art_url(&self, media: &CurrentMedia) -> Option<String> {
        let artwork = self.cached_cover(media, MEDIA_CONTROLS_ARTWORK_SIZE)?;
        glib::filename_to_uri(artwork, None)
            .ok()
            .map(|uri| uri.to_string())
    }

    fn cached_cover(&self, media: &CurrentMedia, size: u32) -> Option<std::path::PathBuf> {
        rufin_core::artwork::cached_cover(
            &self.products.artwork,
            self.settings.current.borrow().artwork_policy(),
            media.row.track.artwork_binding.as_deref()?,
            size,
        )
    }

    pub(crate) fn set_tray_enabled(self: &Rc<Self>, enabled: bool) {
        let Some(committed) = self
            .settings
            .set_app_setting("tray setting", enabled, |settings| {
                &mut settings.tray_enabled
            })
        else {
            return;
        };
        if committed.tray_enabled {
            self.ensure_tray();
        } else {
            self.shutdown_tray();
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn set_symbolic_tray_icon(&self, symbolic: bool) {
        if self
            .settings
            .set_app_setting("tray icon setting", symbolic, |settings| {
                &mut settings.symbolic_tray_icon
            })
            .is_some()
        {
            self.refresh_tray();
        }
    }

    pub(crate) fn set_keep_running_after_close(self: &Rc<Self>, enabled: bool) {
        let Some(committed) = self.settings.set_app_setting(
            "keep running after close setting",
            enabled,
            |settings| &mut settings.keep_running_after_close,
        ) else {
            return;
        };
        if committed.keep_running_after_close {
            self.ensure_tray();
            self.request_background_access();
        }
    }

    #[cfg(target_os = "linux")]
    fn request_background_access(self: &Rc<Self>) {
        let settings = self.settings.current.borrow();
        if !ashpd::is_sandboxed()
            || (!settings.keep_running_after_close && !settings.start_minimized)
            || matches!(
                self.desktop.background_access.get(),
                BackgroundAccess::Pending | BackgroundAccess::Granted
            )
        {
            return;
        }
        self.desktop
            .background_access
            .set(BackgroundAccess::Pending);
        let shell = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let reason = localization::tr("Keep Rufin running after closing the window");
            let access = match Background::request()
                .reason(reason.as_str())
                .auto_start(false)
                .send()
                .await
                .and_then(|request| request.response())
            {
                Ok(response) if response.run_in_background() => {
                    info!("background access granted");
                    BackgroundAccess::Granted
                }
                Ok(_) => {
                    warn!("background access was not granted");
                    BackgroundAccess::Denied
                }
                Err(error) => {
                    warn!(%error, "could not request background access");
                    BackgroundAccess::Denied
                }
            };
            let Some(shell) = shell.upgrade() else {
                return;
            };
            shell.desktop.background_access.set(access);
            let tray_unavailable = shell.desktop.tray.borrow().is_none();
            if access == BackgroundAccess::Denied
                && shell.settings.current.borrow().keep_running_after_close
                && !shell.chrome.window.is_visible()
                && tray_unavailable
            {
                shell.request_quit("background access denied");
            }
        });
    }

    #[cfg(not(target_os = "linux"))]
    fn request_background_access(self: &Rc<Self>) {}

    #[cfg(target_os = "linux")]
    fn background_access_available(&self) -> bool {
        matches!(
            self.desktop.background_access.get(),
            BackgroundAccess::Pending | BackgroundAccess::Granted
        )
    }

    #[cfg(not(target_os = "linux"))]
    fn background_access_available(&self) -> bool {
        false
    }

    pub(crate) fn set_start_minimized_enabled(self: &Rc<Self>, enabled: bool) {
        let Some(committed) =
            self.settings
                .set_app_setting("start minimized setting", enabled, |settings| {
                    &mut settings.start_minimized
                })
        else {
            return;
        };
        if committed.start_minimized {
            self.ensure_tray();
            self.request_background_access();
        }
    }

    fn ensure_tray(self: &Rc<Self>) -> bool {
        if self.desktop.tray.borrow().is_some() {
            return true;
        }
        let (private_mode, offline, symbolic) = {
            let settings = self.settings.current.borrow();
            (
                settings.application.private_mode,
                settings.application.offline,
                settings.symbolic_tray_icon,
            )
        };
        let (tray, receiver) =
            match desktop_integration::Tray::start(private_mode, offline, symbolic) {
                Ok(started) => started,
                Err(error) => {
                    warn!(%error);
                    return false;
                }
            };
        *self.desktop.tray.borrow_mut() = Some(tray);
        self.install_tray_command_pump(receiver);
        true
    }

    fn shutdown_tray(&self) {
        if let Some(source) = self.desktop.tray_command_source.borrow_mut().take() {
            source.remove();
        }
        if let Some(tray) = self.desktop.tray.borrow_mut().take() {
            tray.shutdown();
        }
    }

    pub(crate) fn refresh_tray(&self) {
        let settings = self.settings.current.borrow();
        if let Some(tray) = self.desktop.tray.borrow().as_ref() {
            tray.update(
                settings.application.private_mode,
                settings.application.offline,
                settings.symbolic_tray_icon,
            );
        }
    }

    fn install_tray_command_pump(
        self: &Rc<Self>,
        receiver: Receiver<desktop_integration::TrayIntent>,
    ) {
        if let Some(source) = self.desktop.tray_command_source.borrow_mut().take() {
            source.remove();
        }
        let shell = Rc::clone(self);
        let source = glib::timeout_add_local(TRAY_POLL_INTERVAL, move || {
            while let Ok(intent) = receiver.try_recv() {
                match intent {
                    desktop_integration::TrayIntent::Present => shell.present_from_tray(),
                    desktop_integration::TrayIntent::PlayPause => {
                        shell.products.playback.play_pause();
                    }
                    desktop_integration::TrayIntent::PreviousTrack => {
                        shell.products.playback.previous();
                    }
                    desktop_integration::TrayIntent::NextTrack => {
                        shell.products.playback.next();
                    }
                    desktop_integration::TrayIntent::TogglePrivateMode => {
                        let enabled = !shell.settings.current.borrow().application.private_mode;
                        shell.set_private_mode(enabled);
                    }
                    desktop_integration::TrayIntent::ToggleOffline => {
                        let offline = !shell.settings.current.borrow().application.offline;
                        if let Err(error) = shell.products.source.set_offline_shown(offline) {
                            warn!(%error, "could not switch offline from the tray");
                        }
                    }
                    desktop_integration::TrayIntent::Quit => {
                        shell.request_quit("tray action");
                        return glib::ControlFlow::Break;
                    }
                }
            }
            glib::ControlFlow::Continue
        });
        *self.desktop.tray_command_source.borrow_mut() = Some(source);
    }

    fn present_from_tray(&self) {
        crate::shell::application::present_window(&self.chrome.window);
    }
}

pub(crate) fn install_desktop_lifecycle(shell: &Rc<Shell>) {
    {
        let settings = shell.settings.current.borrow().clone();
        if settings.tray_enabled {
            shell.ensure_tray();
        }
        if settings.keep_running_after_close || settings.start_minimized {
            shell.request_background_access();
        }
    }
    #[cfg(target_os = "windows")]
    {
        attach_taskbar(shell);
        desktop_integration::jump_list::publish();
    }
    let close_shell = Rc::clone(shell);
    shell
        .chrome
        .window
        .connect_close_request(move |_| close_window(&close_shell));
}

/// The taskbar thumbnail's buttons belong to the window's native handle, which exists once the
/// window is realized.
#[cfg(target_os = "windows")]
fn attach_taskbar(shell: &Rc<Shell>) {
    fn attach(shell: &Shell) {
        let Some(surface) = shell.chrome.window.surface() else {
            return;
        };
        let Ok(surface) = surface.downcast::<gdk4_win32::Win32Surface>() else {
            return;
        };
        shell
            .desktop
            .media_controls
            .attach_window(surface.handle().0);
    }
    if shell.chrome.window.is_realized() {
        attach(shell);
    }
    let weak = Rc::downgrade(shell);
    shell.chrome.window.connect_realize(move |_| {
        if let Some(shell) = weak.upgrade() {
            attach(&shell);
        }
    });
}

fn close_window(shell: &Rc<Shell>) -> glib::Propagation {
    let settings = shell.settings.current.borrow().clone();
    let tray_available = settings.tray_enabled && shell.ensure_tray();
    if settings.keep_running_after_close {
        shell.request_background_access();
    }
    if close_should_hide(
        settings.keep_running_after_close,
        tray_available,
        host_is_sandboxed(),
        shell.background_access_available(),
    ) {
        hide_to_tray(shell);
    } else {
        close_without_tray(shell);
    }
    glib::Propagation::Stop
}

/// The window goes, and on macOS its Dock icon with it: the menu bar item brings both back.
fn hide_to_tray(shell: &Shell) {
    shell.save_window_state();
    shell.chrome.window.set_visible(false);
    #[cfg(target_os = "macos")]
    desktop_integration::show_in_dock(false);
}

/// macOS keeps an app running with its windows closed, in the Dock; elsewhere closing quits.
#[cfg(target_os = "macos")]
fn close_without_tray(shell: &Rc<Shell>) {
    shell.save_window_state();
    if let Err(error) =
        gtk::prelude::WidgetExt::activate_action(&shell.chrome.window, "gtkinternal.hide", None)
    {
        warn!(%error, "could not hide Rufin");
    }
}

#[cfg(not(target_os = "macos"))]
fn close_without_tray(shell: &Rc<Shell>) {
    shell.request_quit("window close");
}

fn close_should_hide(
    keep_running: bool,
    tray_available: bool,
    sandboxed: bool,
    background_access_available: bool,
) -> bool {
    if !keep_running {
        return false;
    }
    if tray_available {
        return true;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        return !sandboxed || background_access_available;
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (sandboxed, background_access_available);
        false
    }
}

fn host_is_sandboxed() -> bool {
    #[cfg(target_os = "linux")]
    {
        return ashpd::is_sandboxed();
    }
    #[cfg(not(target_os = "linux"))]
    false
}

pub(crate) fn present_initial_window(shell: &Rc<Shell>, force_visible: bool) {
    let settings = shell.settings.current.borrow().clone();
    let tray_available = settings.tray_enabled && settings.start_minimized && shell.ensure_tray();
    if !force_visible && settings.tray_enabled && settings.start_minimized && tray_available {
        shell.chrome.window.set_visible(false);
        #[cfg(target_os = "macos")]
        desktop_integration::show_in_dock(false);
    } else {
        crate::shell::application::present_window(&shell.chrome.window);
    }
}

#[cfg(test)]
mod tests {
    use super::close_should_hide;

    #[test]
    fn close_setting_off_never_hides() {
        assert!(!close_should_hide(false, true, false, true));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn unix_without_a_tray_needs_native_or_portal_support() {
        assert!(close_should_hide(true, false, false, false));
        assert!(close_should_hide(true, false, true, true));
        assert!(!close_should_hide(true, false, true, false));
    }
}
