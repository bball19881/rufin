//! Play/Pause, Previous Track and Next Track in the taskbar button's right-click menu.
//!
//! Each task runs Rufin with the `rufin` command's verb, which reaches the running Rufin, so
//! the tasks are there only while it runs.

#![allow(unsafe_code)]

use std::path::{Path, PathBuf};

use app_identity::APP_ID;
use localization::tr;
use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0, PropVariantClear,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, SHStrDupW,
    ShellLink,
};
use windows::core::{HSTRING, Interface};

const PREVIOUS_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/icons/hicolor/scalable/actions/rufin-media-skip-backward-symbolic.svg"
));
const PLAY_PAUSE_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/icons/hicolor/scalable/actions/rufin-media-playback-start-symbolic.svg"
));
const NEXT_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/icons/hicolor/scalable/actions/rufin-media-skip-forward-symbolic.svg"
));
const ICON_SIZE: u32 = 32;

fn list() -> windows::core::Result<ICustomDestinationList> {
    // SAFETY: COM is initialized on this thread by `Platform::initialize`.
    let list: ICustomDestinationList =
        unsafe { CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER) }?;
    // SAFETY: names the identity the process and its shortcuts carry.
    unsafe { list.SetAppID(&HSTRING::from(APP_ID)) }?;
    Ok(list)
}

/// Puts the tasks in the menu.
pub fn publish() {
    if let Err(error) = write() {
        tracing::warn!(%error, "could not fill the taskbar jump list");
    }
}

/// Empties the menu, when Rufin stops answering its tasks.
pub fn clear() {
    // SAFETY: removes this app's own list.
    if let Err(error) = list().and_then(|list| unsafe { list.DeleteList(&HSTRING::from(APP_ID)) }) {
        tracing::warn!(%error, "could not empty the taskbar jump list");
    }
}

fn write() -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let icons = rufin_core::paths::project_cache_dir()
        .ok_or("Rufin's folders could not be found")?
        .join("jump-list");
    std::fs::create_dir_all(&icons).map_err(|error| error.to_string())?;
    let list = list().map_err(|error| error.to_string())?;
    let mut slots = 0;
    // SAFETY: starts the list this call commits.
    let _removed: IObjectArray =
        unsafe { list.BeginList(&mut slots) }.map_err(|error| error.to_string())?;
    // SAFETY: as `list`.
    let tasks: IObjectCollection =
        unsafe { CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER) }
            .map_err(|error| error.to_string())?;
    for (verb, title, svg) in [
        ("toggle", tr("Play/Pause"), PLAY_PAUSE_SVG),
        ("previous", tr("Previous Track"), PREVIOUS_SVG),
        ("next", tr("Next Track"), NEXT_SVG),
    ] {
        let icon = icons.join(format!("{verb}.ico"));
        write_icon(&icon, svg)?;
        let task = task(&executable, verb, &title, &icon).map_err(|error| error.to_string())?;
        // SAFETY: the collection takes its own reference to the task.
        unsafe { tasks.AddObject(&task) }.map_err(|error| error.to_string())?;
    }
    let tasks: IObjectArray = tasks.cast().map_err(|error| error.to_string())?;
    // SAFETY: adds to the list `BeginList` started, then commits it.
    unsafe {
        list.AddUserTasks(&tasks)
            .and_then(|()| list.CommitList())
            .map_err(|error| error.to_string())
    }
}

fn task(
    executable: &Path,
    verb: &str,
    title: &str,
    icon: &Path,
) -> windows::core::Result<IShellLinkW> {
    // SAFETY: as `list`; the setters copy their strings.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(executable.as_os_str()))?;
        link.SetArguments(&HSTRING::from(verb))?;
        link.SetIconLocation(&HSTRING::from(icon.as_os_str()), 0)?;
        let properties: IPropertyStore = link.cast()?;
        // A VT_LPWSTR in COM's allocator, which PropVariantClear frees, as
        // InitPropVariantFromString makes it.
        let mut value = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    Anonymous: PROPVARIANT_0_0_0 {
                        pwszVal: SHStrDupW(&HSTRING::from(title))?,
                    },
                    ..Default::default()
                }),
            },
        };
        let set = properties.SetValue(&PKEY_Title, &value);
        let _ = PropVariantClear(&mut value);
        set?;
        properties.Commit()?;
        Ok(link)
    }
}

/// The glyph in the taskbar's contrast color, as an icon file holding one PNG.
fn write_icon(path: &PathBuf, svg: &str) -> Result<(), String> {
    let color = if crate::light_taskbar() {
        "#000000"
    } else {
        "#ffffff"
    };
    let png = crate::render_symbolic_png(svg, color, ICON_SIZE)?;
    let mut icon = Vec::with_capacity(22 + png.len());
    icon.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    icon.extend_from_slice(&[ICON_SIZE as u8, ICON_SIZE as u8, 0, 0, 1, 0, 32, 0]);
    icon.extend_from_slice(&(png.len() as u32).to_le_bytes());
    icon.extend_from_slice(&22u32.to_le_bytes());
    icon.extend_from_slice(&png);
    std::fs::write(path, icon).map_err(|error| error.to_string())
}
