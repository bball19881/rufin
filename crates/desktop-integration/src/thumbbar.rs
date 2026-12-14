//! Previous, play/pause and next under the window's taskbar thumbnail.
//!
//! Windows takes the buttons only once the shell has made the window's taskbar button, which it
//! announces with the registered `TaskbarButtonCreated` message, and again each time it remakes
//! that button (the window coming back from the tray). Their clicks arrive as `WM_COMMAND`. Both
//! are the window's messages, so the toolbar subclasses the window.

#![allow(unsafe_code)]

use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Arc;

use localization::tr;
use rufin_core::playback::PlaybackOwner;
use tracing::warn;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    DefSubclassProc, ITaskbarList3, RemoveWindowSubclass, SetWindowSubclass, THB_FLAGS, THB_ICON,
    THB_TOOLTIP, THBF_DISABLED, THBF_ENABLED, THUMBBUTTON, TaskbarList,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIcon, DestroyIcon, GetSystemMetrics, HICON, RegisterWindowMessageW, SM_CXSMICON,
    WM_COMMAND,
};
use windows::core::w;

/// `WM_COMMAND`'s notification code for a thumbnail button, from `shobjidl_core.h`.
const THBN_CLICKED: u32 = 0x1800;
const SUBCLASS_ID: usize = 0x5275_6669;

const PREVIOUS: u32 = 1;
const PLAY_PAUSE: u32 = 2;
const NEXT: u32 = 3;

const PREVIOUS_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/icons/hicolor/scalable/actions/rufin-media-skip-backward-symbolic.svg"
));
const PLAY_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/icons/hicolor/scalable/actions/rufin-media-playback-start-symbolic.svg"
));
const PAUSE_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/icons/hicolor/scalable/actions/rufin-media-playback-pause-symbolic.svg"
));
const NEXT_SVG: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../resources/icons/hicolor/scalable/actions/rufin-media-skip-forward-symbolic.svg"
));

/// What the buttons show.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) struct Shown {
    pub(crate) playing: bool,
    pub(crate) can_play: bool,
    pub(crate) can_previous: bool,
    pub(crate) can_next: bool,
}

struct Icons {
    previous: HICON,
    play: HICON,
    pause: HICON,
    next: HICON,
}

impl Icons {
    fn new() -> Result<Self, String> {
        // SAFETY: GetSystemMetrics only reads a system value.
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
        let color = if crate::light_taskbar() {
            "#000000"
        } else {
            "#ffffff"
        };
        Ok(Self {
            previous: icon(PREVIOUS_SVG, color, size)?,
            play: icon(PLAY_SVG, color, size)?,
            pause: icon(PAUSE_SVG, color, size)?,
            next: icon(NEXT_SVG, color, size)?,
        })
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        for icon in [self.previous, self.play, self.pause, self.next] {
            // SAFETY: each icon was made by CreateIcon and is no longer on a button.
            let _ = unsafe { DestroyIcon(icon) };
        }
    }
}

fn icon(svg: &str, color: &str, size: u32) -> Result<HICON, String> {
    let rgba = crate::render_symbolic(svg, color, size)?;
    let bgra: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
        .collect();
    // The 32-bit color plane carries the alpha; an empty mask leaves it in charge.
    let mask = vec![0u8; (size as usize).div_ceil(16) * 2 * size as usize];
    let side = size as i32;
    // SAFETY: both planes hold `size` rows of `size` pixels in the layout CreateIcon reads.
    unsafe { CreateIcon(None, side, side, 1, 32, mask.as_ptr(), bgra.as_ptr()) }
        .map_err(|error| format!("could not make a thumbnail button icon: {error}"))
}

struct Shared {
    window: HWND,
    taskbar: ITaskbarList3,
    created: u32,
    icons: Icons,
    shown: Cell<Shown>,
    transport: Arc<PlaybackOwner>,
}

impl Shared {
    fn buttons(&self) -> [THUMBBUTTON; 3] {
        let shown = self.shown.get();
        let (play_pause, play_pause_tip) = if shown.playing {
            (self.icons.pause, tr("Pause"))
        } else {
            (self.icons.play, tr("Play"))
        };
        [
            button(
                PREVIOUS,
                self.icons.previous,
                &tr("Previous Track"),
                shown.can_previous,
            ),
            button(PLAY_PAUSE, play_pause, &play_pause_tip, shown.can_play),
            button(NEXT, self.icons.next, &tr("Next Track"), shown.can_next),
        ]
    }

    fn add(&self) -> windows::core::Result<()> {
        // SAFETY: the window is alive while it is subclassed.
        unsafe {
            self.taskbar
                .ThumbBarAddButtons(self.window, &self.buttons())
        }
    }

    fn clicked(&self, id: u32) {
        match id {
            PREVIOUS => self.transport.previous(),
            PLAY_PAUSE => self.transport.play_pause(),
            NEXT => self.transport.next(),
            _ => {}
        }
    }
}

fn button(id: u32, icon: HICON, tip: &str, enabled: bool) -> THUMBBUTTON {
    let mut text = [0u16; 260];
    for (slot, unit) in text.iter_mut().zip(tip.encode_utf16().take(259)) {
        *slot = unit;
    }
    THUMBBUTTON {
        dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
        iId: id,
        hIcon: icon,
        szTip: text,
        dwFlags: if enabled { THBF_ENABLED } else { THBF_DISABLED },
        ..Default::default()
    }
}

/// The toolbar of one window, for as long as it is kept.
pub(crate) struct ThumbBar(Rc<Shared>);

impl ThumbBar {
    pub(crate) fn install(
        window: *mut c_void,
        transport: Arc<PlaybackOwner>,
        shown: Shown,
    ) -> Result<Self, String> {
        let window = HWND(window);
        // SAFETY: COM is initialized on this thread by `Platform::initialize`.
        let taskbar: ITaskbarList3 =
            unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER) }
                .map_err(|error| format!("the taskbar is unavailable: {error}"))?;
        // SAFETY: HrInit is called once, before any other method.
        unsafe { taskbar.HrInit() }
            .map_err(|error| format!("the taskbar is unavailable: {error}"))?;
        // SAFETY: registering a message name has no other effect.
        let created = unsafe { RegisterWindowMessageW(w!("TaskbarButtonCreated")) };
        let shared = Rc::new(Shared {
            window,
            taskbar,
            created,
            icons: Icons::new()?,
            shown: Cell::new(shown),
            transport,
        });
        // SAFETY: the subclass holds a pointer to `shared`, which this toolbar keeps alive until
        // it removes the subclass.
        let installed = unsafe {
            SetWindowSubclass(
                window,
                Some(procedure),
                SUBCLASS_ID,
                Rc::as_ptr(&shared) as usize,
            )
        };
        if !installed.as_bool() {
            return Err("could not watch the window for its taskbar button".to_owned());
        }
        // A window already on the taskbar has had its TaskbarButtonCreated. One that is not yet
        // there refuses the buttons until it is.
        let _ = shared.add();
        Ok(Self(shared))
    }

    pub(crate) fn show(&self, shown: Shown) {
        if self.0.shown.replace(shown) == shown {
            return;
        }
        // SAFETY: the window is alive while it is subclassed. Before the taskbar button exists
        // this fails, and its TaskbarButtonCreated adds the buttons as shown.
        let _ = unsafe {
            self.0
                .taskbar
                .ThumbBarUpdateButtons(self.0.window, &self.0.buttons())
        };
    }
}

impl Drop for ThumbBar {
    fn drop(&mut self) {
        // SAFETY: removes the subclass `install` set, before `shared` goes.
        let _ = unsafe { RemoveWindowSubclass(self.0.window, Some(procedure), SUBCLASS_ID) };
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    shared: usize,
) -> LRESULT {
    // SAFETY: `shared` is the pointer `install` gave, alive while the subclass is.
    let shared = unsafe { &*(shared as *const Shared) };
    if message == shared.created
        && let Err(error) = shared.add()
    {
        warn!(%error, "could not add the taskbar thumbnail buttons");
    } else if message == WM_COMMAND && (wparam.0 >> 16) as u32 & 0xffff == THBN_CLICKED {
        shared.clicked(wparam.0 as u32 & 0xffff);
        return LRESULT(0);
    }
    // SAFETY: passes every message on along the window's subclass chain.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}
