//! Native desktop services and playback integrations.
//!
//! Each integration keeps only the state required by its external protocol.
//! GTK window policy and Rufin's current-media authority remain with their
//! existing owners.

mod folders;
#[cfg(target_os = "windows")]
pub mod jump_list;
mod media_controls;
mod notification;
#[cfg(target_os = "macos")]
mod open_events;
mod path_display;
#[cfg(target_os = "windows")]
mod thumbbar;
mod tray;

#[cfg(target_os = "windows")]
use tracing::warn;

#[cfg(any(
    target_os = "windows",
    all(unix, not(any(target_os = "android", target_vendor = "apple")))
))]
pub(crate) use app_identity::APP_ID;

#[cfg(target_os = "macos")]
pub use folders::open_in_finder;
pub use folders::{FolderTarget, folder_target};
pub use media_controls::MediaControls;
pub use notification::{
    Notifications, now_playing_notification_can_send, now_playing_notification_should_withdraw,
};
#[cfg(target_os = "macos")]
pub use open_events::OpenLinks;
pub use path_display::display_path;
pub use tray::{Tray, TrayIntent};

pub struct Platform {
    #[cfg(target_os = "windows")]
    _com: Option<winsafe::guard::CoUninitializeGuard>,
}

impl Platform {
    #[cfg(target_os = "windows")]
    pub fn attach_parent_console() {
        let _ = winsafe::AttachConsole(winsafe::PidParent::Parent);
    }

    #[cfg(target_os = "windows")]
    pub fn allow_foreground_activation(process_id: u32) -> Result<(), String> {
        winsafe::AllowSetForegroundWindow(Some(process_id))
            .map_err(|error| format!("could not pass window activation to Rufin: {error}"))
    }

    pub fn initialize() -> Self {
        #[cfg(target_os = "windows")]
        {
            let com = winsafe::CoInitializeEx(
                winsafe::co::COINIT::APARTMENTTHREADED | winsafe::co::COINIT::DISABLE_OLE1DDE,
            )
            .map_err(|error| {
                warn!(?error, "failed to initialize Windows desktop integration");
            })
            .ok();
            if let Err(error) = winsafe::SetCurrentProcessExplicitAppUserModelID(APP_ID) {
                warn!(?error, "failed to set the Windows application identity");
            }
            return Self { _com: com };
        }
        #[cfg(not(target_os = "windows"))]
        Self {}
    }
}

/// Whether the taskbar, and the flyouts above it, are light.
#[cfg(target_os = "windows")]
pub(crate) fn light_taskbar() -> bool {
    matches!(
        winsafe::HKEY::CURRENT_USER.RegGetValue(
            Some(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            Some("SystemUsesLightTheme"),
            winsafe::co::RRF::RT_REG_DWORD,
        ),
        Ok(winsafe::RegistryValue::Dword(1))
    )
}

/// A 16-pixel symbolic icon drawn in `color` at `size` pixels square.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn draw_symbolic(svg: &str, color: &str, size: u32) -> Result<resvg::tiny_skia::Pixmap, String> {
    use resvg::{tiny_skia, usvg};

    // `color` reaches currentColor and `fill` the shapes that name no color of their own.
    let svg = svg.replacen(
        "<svg ",
        &format!("<svg color=\"{color}\" fill=\"{color}\" "),
        1,
    );
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default())
        .map_err(|error| format!("failed to parse a symbolic icon: {error}"))?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)
        .ok_or_else(|| "failed to allocate a symbolic icon".to_string())?;
    let scale = size as f32 / 16.0;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}

/// [`draw_symbolic`]'s icon as straight RGBA rows.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn render_symbolic(svg: &str, color: &str, size: u32) -> Result<Vec<u8>, String> {
    Ok(draw_symbolic(svg, color, size)?
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let pixel = pixel.demultiply();
            [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()]
        })
        .collect())
}

/// [`draw_symbolic`]'s icon as a PNG file.
#[cfg(target_os = "windows")]
pub(crate) fn render_symbolic_png(svg: &str, color: &str, size: u32) -> Result<Vec<u8>, String> {
    draw_symbolic(svg, color, size)?
        .encode_png()
        .map_err(|error| format!("failed to encode a symbolic icon: {error}"))
}

/// Shows Rufin in the Dock as the active app, or leaves it only in the menu bar while its window is
/// closed to it. GTK activates the app only for a window's first showing, so a window brought back
/// from the menu bar would otherwise open behind the active app.
#[cfg(target_os = "macos")]
pub fn show_in_dock(shown: bool) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

    let main_thread = MainThreadMarker::new().expect("GTK runs on the main thread");
    let application = NSApplication::sharedApplication(main_thread);
    let policy = if shown {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    };
    let _ = application.setActivationPolicy(policy);
    if shown {
        // `activate` only asks, and macOS turns it down while another app is in front.
        #[allow(deprecated)]
        application.activateIgnoringOtherApps(true);
    }
}
