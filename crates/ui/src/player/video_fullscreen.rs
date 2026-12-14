//! A video's picture over the whole window, and the button on Now Playing's picture that
//! opens it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;
use localization::{msgid, tr};
use playback::{QueueRepeatMode, TransportStatus};
use rufin_core::settings::presentation::format_duration;

use super::bottom::{configure_play_button, configure_transport_side_button};
use super::icons::{
    play_icon_button, repeat_icon_button, set_repeat_button_icon, set_volume_icon,
    shuffle_icon_button, skip_icon_button, volume_icon_state, widget_icon_button,
};
use crate::player::state::current_playback_media_id;
use crate::widgets::artwork::ArtworkTile;
use crate::widgets::controls::set_active;

/// How long the title and controls stay once the pointer rests.
const CONTROLS_REST: Duration = Duration::from_secs(3);
/// Below this width the bar's buttons take two rows, the transport on the first.
const NARROW_WIDTH: i32 = 800;
/// From this width Up next opens as the queue's pane beside the video.
const VIDEO_QUEUE_PANE_WIDTH: i32 = 1200;
/// How far the buttons beside Play step.
const SEEK_STEP_MILLIS: i64 = 10_000;
/// The covers and the chapters' pictures in the bar's lists.
const LIST_COVER_SIZE: i32 = 40;

pub struct VideoParts {
    /// The buttons on the fullscreen player's cover or picture.
    pub(super) osd: gtk::Box,
    pub(super) osd_fullscreen: gtk::Button,
    pub(super) osd_switch: gtk::ToggleButton,
    /// The Video switch on the bar's cover, which the pointer over it shows.
    pub(super) bar_switch: gtk::ToggleButton,
    /// Whether the track has a video, and whether it shows: the Video switches' state.
    pub(super) toggle: Cell<Option<bool>>,
    /// The subtitles on Now Playing's picture and on the sidebar's.
    pub(super) lines: std::cell::OnceCell<(gtk::Box, gtk::Box)>,
    /// The track whose picture showed last.
    pub(super) track: RefCell<Option<String>>,
    fullscreen: RefCell<Option<Fullscreen>>,
}

struct Fullscreen {
    /// The video and the queue's pane beside it.
    view: gtk::Box,
    root: gtk::Overlay,
    queue: gtk::ToggleButton,
    queue_pane: adw::Bin,
    picture: gtk::Picture,
    title: gtk::Label,
    artist: gtk::Label,
    /// The chapter that plays, and when the video ends.
    chapter: gtk::Label,
    ends: gtk::Label,
    elapsed: gtk::Label,
    seek: gtk::Scale,
    duration: gtk::Label,
    transport: Transport,
    mute_icon: gtk::Image,
    volume: gtk::Scale,
    chapters_button: gtk::MenuButton,
    layout: Layout,
    /// The file's chapters, which the seek bar marks.
    chapters: Rc<RefCell<Vec<playback::Chapter>>>,
    refresh: glib::SourceId,
    rest: Rc<RefCell<Option<glib::SourceId>>>,
    /// Opening it made the window fullscreen, so leaving it gives the window back its size.
    took_screen: bool,
}

/// The bottom player's transport, with the ten-second steps inside Previous and Next.
struct Transport {
    shuffle: gtk::Button,
    previous: gtk::Button,
    back: gtk::Button,
    play: gtk::Button,
    play_icon: gtk::Image,
    forward: gtk::Button,
    next: gtk::Button,
    repeat: gtk::Button,
}

/// What moves between the wide bar and the narrow one's two rows.
struct Layout {
    narrow: Cell<Option<bool>>,
    bar: gtk::CenterBox,
    second: gtk::Box,
    volume_group: gtk::Box,
    tools: gtk::Box,
    leave: gtk::Button,
    heading_end: gtk::Box,
}

impl Layout {
    /// The wide bar: volume, the transport and the tools on one row. The narrow one: the
    /// transport, then volume's button and the tools, with Leave fullscreen by the title.
    fn arrange(&self, volume: &gtk::Scale, narrow: bool) {
        if self.narrow.replace(Some(narrow)) == Some(narrow) {
            return;
        }
        volume.set_visible(!narrow);
        if narrow {
            self.bar.set_start_widget(None::<&gtk::Widget>);
            self.bar.set_end_widget(None::<&gtk::Widget>);
            self.tools.remove(&self.leave);
            self.second.append(&self.volume_group);
            self.second.append(&self.tools);
            self.heading_end.append(&self.leave);
        } else if self.volume_group.parent().as_ref() == Some(self.second.upcast_ref()) {
            self.second.remove(&self.volume_group);
            self.second.remove(&self.tools);
            self.heading_end.remove(&self.leave);
            self.tools.append(&self.leave);
            self.bar.set_start_widget(Some(&self.volume_group));
            self.bar.set_end_widget(Some(&self.tools));
        }
        self.second.set_visible(narrow);
    }
}

/// The buttons on a picture: the Video switch, and Fullscreen, which opens the video's view.
/// The sidebar's share the lyrics' bottom row: plain icon buttons at its end, as the lyrics'
/// tools hold the pane's top.
pub(super) fn build_osd(sidebar: bool) -> (gtk::Box, gtk::Button, gtk::ToggleButton) {
    let resource = "player/video_osd.ui";
    let builder = crate::ui_resource::builder(resource);
    crate::objects!(builder, resource, {
        osd: gtk::Box,
        fullscreen: gtk::Button,
        video_switch: gtk::ToggleButton,
    });
    configure_video_switch(&video_switch, !sidebar);
    if sidebar {
        osd.set_valign(gtk::Align::End);
        osd.add_css_class("sidebar-video-osd");
        for button in [
            fullscreen.upcast_ref::<gtk::Widget>(),
            video_switch.upcast_ref(),
        ] {
            button.remove_css_class("osd");
            for class in ["icon-button", "flat", "circular"] {
                button.add_css_class(class);
            }
        }
    }
    (osd, fullscreen, video_switch)
}

/// The Video switch: the video's icon, and what it switches to, named while the video shows
/// where there is room.
pub(super) fn configure_video_switch(switch: &gtk::ToggleButton, named: bool) {
    switch.set_icon_name("rufin-video-x-generic-symbolic");
    let label = named.then(|| {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        content.set_halign(gtk::Align::Center);
        content.append(&gtk::Image::from_icon_name(
            "rufin-video-x-generic-symbolic",
        ));
        let label = gtk::Label::new(None);
        label.set_visible(false);
        content.append(&label);
        switch.set_child(Some(&content));
        label
    });
    let name = move |switch: &gtk::ToggleButton| {
        let text = if switch.is_active() {
            tr("Switch to track")
        } else {
            tr("Switch to video")
        };
        if let Some(label) = &label {
            label.set_label(&text);
            label.set_visible(switch.is_active());
        }
        switch.set_tooltip_text(Some(&text));
        switch.update_property(&[gtk::accessible::Property::Label(&text)]);
    };
    name(switch);
    switch.connect_active_notify(name);
    switch.set_focus_on_click(false);
    switch.add_css_class("video-switch");
}

pub fn build_video_parts(cover: &ArtworkTile, bar_cover: &ArtworkTile) -> VideoParts {
    let (osd, fullscreen, osd_switch) = build_osd(false);
    cover.area.add_overlay(&osd);
    // The bar's cover is small: its switch is the icon alone, in its corner, while the pointer
    // is over the cover.
    let bar_switch = gtk::ToggleButton::new();
    configure_video_switch(&bar_switch, false);
    bar_switch.add_css_class("osd");
    bar_switch.add_css_class("bar-video-switch");
    bar_switch.set_halign(gtk::Align::End);
    bar_switch.set_valign(gtk::Align::Start);
    bar_switch.set_visible(false);
    bar_cover.area.add_overlay(&bar_switch);
    VideoParts {
        osd,
        osd_fullscreen: fullscreen,
        osd_switch,
        bar_switch,
        toggle: Cell::new(None),
        lines: std::cell::OnceCell::new(),
        track: RefCell::new(None),
        fullscreen: RefCell::new(None),
    }
}

pub(crate) fn connect_video_controls(shell: &Rc<super::PlayerUi>) {
    // The sidebar's picture has the button too.
    for button in [
        &shell.views.video.osd_fullscreen,
        &shell.right_panel.video_fullscreen,
    ] {
        let weak = Rc::downgrade(shell);
        button.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.open_video_fullscreen();
            }
        });
    }
    for switch in [
        &shell.views.video.osd_switch,
        &shell.views.video.bar_switch,
        &shell.right_panel.video_switch,
    ] {
        connect_video_switch(shell, switch);
    }
    // The bar's switch shows while the pointer is over its cover and the track has a video.
    let hover = gtk::EventControllerMotion::new();
    let weak = Rc::downgrade(shell);
    hover.connect_enter(move |_, _, _| {
        if let Some(shell) = weak.upgrade() {
            let video = shell.views.video.toggle.get().is_some();
            shell.views.video.bar_switch.set_visible(video);
        }
    });
    let weak = Rc::downgrade(shell);
    hover.connect_leave(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.views.video.bar_switch.set_visible(false);
        }
    });
    shell.views.player_controls.cover.area.add_controller(hover);
    let (stage_line, side_line) = (shell.subtitle(), shell.subtitle());
    for line in [&stage_line, &side_line] {
        line.set_visible(false);
    }
    let cover = &shell.views.fullscreen_player.cover.area;
    cover.add_overlay(&stage_line);
    cover.set_measure_overlay(&stage_line, false);
    cover.set_clip_overlay(&stage_line, true);
    shell.right_panel.video.add_overlay(&side_line);
    shell.right_panel.video.set_clip_overlay(&side_line, true);
    let _ = shell.views.video.lines.set((stage_line, side_line));
    // A click on the fullscreen player's video opens its view too.
    let click = gtk::GestureClick::builder()
        .button(gtk::gdk::BUTTON_PRIMARY)
        .build();
    let weak = Rc::downgrade(shell);
    click.connect_released(move |gesture, presses, _, _| {
        let Some(shell) = weak.upgrade() else {
            return;
        };
        if presses == 1 && shell.views.fullscreen_player.cover.video_ratio().is_some() {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            shell.open_video_fullscreen();
        }
    });
    shell
        .views
        .fullscreen_player
        .cover
        .area
        .add_controller(click);
}

/// A Video switch turns the video on and off, keeping the sound.
fn connect_video_switch(shell: &Rc<super::PlayerUi>, switch: &gtk::ToggleButton) {
    let weak = Rc::downgrade(shell);
    switch.connect_clicked(move |switch| {
        if let Some(shell) = weak.upgrade() {
            shell.set_video(switch.is_active());
        }
    });
}

impl super::PlayerUi {
    pub(crate) fn video_fullscreen_open(&self) -> bool {
        self.views.video.fullscreen.borrow().is_some()
    }

    /// Every Video switch: on the pictures and the bar's cover.
    pub(super) fn video_switches(&self) -> Vec<gtk::ToggleButton> {
        let video = &self.views.video;
        vec![
            video.osd_switch.clone(),
            video.bar_switch.clone(),
            self.right_panel.video_switch.clone(),
        ]
    }

    /// The picture the fullscreen view plays, or none so the view gives it up.
    pub(super) fn set_video_fullscreen_picture(&self, picture: Option<&gtk::gdk::Paintable>) {
        if let Some(view) = self.views.video.fullscreen.borrow().as_ref() {
            view.picture.set_paintable(picture);
        }
    }

    pub fn open_video_fullscreen(self: &Rc<Self>) {
        let Some(shell) = self.shell() else {
            return;
        };
        if self.video_fullscreen_open() {
            return;
        }
        let resource = "player/video_fullscreen.ui";
        let builder = crate::ui_resource::builder(resource);
        crate::objects!(builder, resource, {
            view: gtk::Box,
            root: gtk::Overlay,
            queue_pane: adw::Bin,
            picture: gtk::Picture,
            title: gtk::Label,
            artist: gtk::Label,
            more: gtk::Button,
            heading_end: gtk::Box,
            chapter: gtk::Label,
            ends: gtk::Label,
            elapsed: gtk::Label,
            seek: gtk::Scale,
            duration: gtk::Label,
            bar: gtk::CenterBox,
            volume_group: gtk::Box,
            mute: gtk::Button,
            mute_icon: gtk::Image,
            volume: gtk::Scale,
            transport: gtk::Box,
            tools: gtk::Box,
            settings: gtk::MenuButton,
            fill: gtk::ToggleButton,
            chapters: gtk::MenuButton,
            queue: gtk::ToggleButton,
            tracks: gtk::MenuButton,
            leave: gtk::Button,
            second: gtk::Box,
            controls: gtk::Box,
        });
        let chapters_button = chapters;
        let buttons = self.build_video_transport(&transport);
        // The track's own menu, as the bottom player's title has it.
        let weak = Rc::downgrade(self);
        let menu_weak = weak.clone();
        more.connect_clicked(move |button| {
            if let Some(shell) = menu_weak.upgrade().and_then(|player| player.shell()) {
                super::bottom::present_current_track_context_menu(button, &shell, None);
            }
        });
        // A right-click or long press anywhere on the video opens the same menu at the pointer.
        let menu_weak = weak.clone();
        crate::widgets::interactions::install_context_menu_openers(
            &root,
            Rc::new(move |target, position| {
                if let Some(shell) = menu_weak.upgrade().and_then(|player| player.shell()) {
                    super::bottom::present_current_track_context_menu(target, &shell, position);
                }
            }),
        );
        more.update_property(&[gtk::accessible::Property::Label(&tr("More actions"))]);
        let weak = Rc::downgrade(self);
        mute.connect_clicked(move |_| {
            let Some(player) = weak.upgrade() else {
                return;
            };
            let muted = player.selected_playback().map(|view| view.controls.muted);
            if let (Some(shell), Some(muted)) = (player.shell(), muted) {
                shell.products.playback.set_muted(!muted);
            }
        });
        crate::widgets::scale::install_scale_fill_updates(&volume);
        let weak = Rc::downgrade(self);
        volume.connect_change_value(move |_, _, value| {
            if let Some(player) = weak.upgrade() {
                player.apply_user_volume(value);
            }
            glib::Propagation::Proceed
        });
        // Fill crops the picture to the screen's shape; Fit shows all of it.
        let filled = picture.downgrade();
        fill.connect_toggled(move |fill| {
            if let Some(picture) = filled.upgrade() {
                picture.set_content_fit(if fill.is_active() {
                    gtk::ContentFit::Cover
                } else {
                    gtk::ContentFit::Contain
                });
            }
        });
        // The bar's playback settings, speed among them, without the sidebar's switches.
        if let Some(shell) = self.shell() {
            super::playback_settings::configure_playback_settings_popover(&settings, &shell, false);
        }
        let weak = Rc::downgrade(self);
        chapters_button.set_create_popup_func(move |button| {
            if let Some(player) = weak.upgrade() {
                button.set_popover(Some(&player.video_chapters_popover()));
            }
        });
        // Up next: the queue's pane beside the video in a wide window, a popover otherwise.
        let weak = Rc::downgrade(self);
        queue.connect_clicked(move |queue| {
            if let Some(player) = weak.upgrade() {
                player.show_video_queue(queue.is_active());
            }
        });
        // The bar's seeking: a drag previews, the release seeks.
        super::bottom::connect_seek_scale(self, &seek);
        crate::widgets::scale::install_scale_fill_updates(&seek);
        // The wheel does nothing on the seek bar: GtkRange would seek to the current second.
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        wheel.connect_scroll(|_, _, _| glib::Propagation::Stop);
        seek.add_controller(wheel);
        // Under the pointer, the time there and the video's picture at it.
        let (bubble, frame, time) = (
            gtk::Popover::new(),
            gtk::Picture::new(),
            gtk::Label::new(None),
        );
        bubble.set_autohide(false);
        bubble.set_focusable(false);
        bubble.set_has_arrow(false);
        bubble.set_position(gtk::PositionType::Top);
        bubble.add_css_class("slider-value-popover");
        bubble.add_css_class("player-slider-preview");
        frame.set_can_shrink(false);
        frame.set_visible(false);
        frame.add_css_class("seek-frame");
        time.add_css_class("tabular-numeric");
        let place = gtk::Box::new(gtk::Orientation::Vertical, 4);
        place.append(&frame);
        place.append(&time);
        bubble.set_child(Some(&place));
        let chapters = Rc::new(RefCell::new(Vec::<playback::Chapter>::new()));
        let named = Rc::clone(&chapters);
        crate::widgets::scale::install_pointer_value_bubble(
            &seek,
            bubble,
            time,
            move |scale, x, y| {
                let scale = scale.downcast_ref::<gtk::Scale>()?;
                let seconds = crate::widgets::scale::scale_value_at(scale, x, y);
                scale.set_fill_level(seconds);
                let millis = (seconds * 1_000.0) as u64;
                crate::video::show_seek_frame(&frame, millis);
                let range = scale.range_rect();
                let time = format_duration(seconds.round() as u32);
                // The chapter the place is in is named with its time.
                let chapter = (named.borrow().iter().rev())
                    .find(|chapter| chapter.start_millis <= millis)
                    .and_then(|chapter| chapter.title.clone());
                Some((
                    chapter.map_or(time.clone(), |chapter| format!("{time} · {chapter}")),
                    f64::from(range.y()) + f64::from(range.height()) / 2.0,
                ))
            },
        );
        let weak = Rc::downgrade(self);
        tracks.set_create_popup_func(move |button| {
            if let Some(shell) = weak.upgrade() {
                button.set_popover(Some(&shell.video_tracks_popover()));
            }
        });
        // The lyrics line stands just above the controls' first row while they show, and near
        // the bottom once they rest, moving between the two as they fade.
        let line = self.subtitle();
        root.add_overlay(&line);
        let lift = Rc::new(Cell::new(1.0));
        let moving = adw::TimedAnimation::new(
            &root,
            1.0,
            1.0,
            200,
            adw::CallbackAnimationTarget::new({
                let (lift, root) = (Rc::clone(&lift), root.downgrade());
                move |value| {
                    lift.set(value);
                    if let Some(root) = root.upgrade() {
                        root.queue_allocate();
                    }
                }
            }),
        );
        root.connect_css_classes_notify(move |root| {
            let to = if root.has_css_class("resting") {
                0.0
            } else {
                1.0
            };
            if moving.value_to() != to {
                moving.set_value_from(moving.value());
                moving.set_value_to(to);
                moving.play();
            }
        });
        let shown = line.downgrade();
        root.connect_get_child_position(move |root, child| {
            let line = shown
                .upgrade()
                .filter(|line| line.upcast_ref::<gtk::Widget>() == child)?;
            let width = line
                .preferred_size()
                .1
                .width()
                .min(root.width() - 96)
                .max(0);
            let height = line.measure(gtk::Orientation::Vertical, width).1;
            let rested = root.height() - 36;
            let shown = std::iter::successors(controls.first_child(), |row| row.next_sibling())
                .find(|row| row.is_visible())
                .and_then(|row| row.compute_bounds(root))
                .map_or(rested, |bounds| bounds.y() as i32 - 12);
            let bottom = rested as f64 + (shown - rested) as f64 * lift.get();
            Some(gtk::gdk::Rectangle::new(
                (root.width() - width) / 2,
                bottom as i32 - height,
                width,
                height,
            ))
        });
        let weak = Rc::downgrade(self);
        leave.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.close_video_fullscreen();
            }
        });

        // The title and controls show while the pointer moves and a while after, and while one
        // of their lists is open.
        let rest = Rc::new(RefCell::new(None::<glib::SourceId>));
        let menus: Rc<[glib::WeakRef<gtk::Widget>]> = [
            settings.upcast_ref::<gtk::Widget>(),
            chapters_button.upcast_ref(),
            queue.upcast_ref(),
            tracks.upcast_ref(),
            more.upcast_ref(),
            root.upcast_ref(),
        ]
        .map(|menu| menu.downgrade())
        .into();
        let wake = {
            let (root, rest) = (root.downgrade(), Rc::clone(&rest));
            move || {
                let Some(root) = root.upgrade() else {
                    return;
                };
                root.remove_css_class("resting");
                root.set_cursor(None);
                if let Some(timer) = rest.borrow_mut().take() {
                    timer.remove();
                }
                let (resting, timer, menus) =
                    (root.downgrade(), Rc::clone(&rest), Rc::clone(&menus));
                let source = glib::timeout_add_local_once(CONTROLS_REST, move || {
                    timer.borrow_mut().take();
                    // A button's list is a popover among its children.
                    let open = menus.iter().filter_map(|menu| menu.upgrade()).any(|menu| {
                        std::iter::successors(menu.first_child(), |child| child.next_sibling())
                            .any(|child| child.is::<gtk::Popover>() && child.is_visible())
                    });
                    if let Some(root) = resting.upgrade().filter(|_| !open) {
                        root.add_css_class("resting");
                        root.set_cursor_from_name(Some("none"));
                    }
                });
                rest.borrow_mut().replace(source);
            }
        };
        let motion = gtk::EventControllerMotion::new();
        let last = Cell::new((f64::NAN, f64::NAN));
        motion.connect_motion({
            let wake = wake.clone();
            move |_, x, y| {
                // A layout change under a resting pointer reports its place again.
                if last.replace((x, y)) != (x, y) {
                    wake();
                }
            }
        });
        root.add_controller(motion);
        // The wheel turns the volume by its step, as the volume shortcuts do. The seek bar
        // keeps the wheel to itself, and the volume slider moves itself.
        let wheel = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::DISCRETE,
        );
        let weak = Rc::downgrade(self);
        wheel.connect_scroll({
            let wake = wake.clone();
            move |_, _, dy| {
                if dy == 0.0 {
                    return glib::Propagation::Proceed;
                }
                wake();
                if let Some(shell) = weak.upgrade().and_then(|player| player.shell()) {
                    crate::shell::shell::actions::adjust_volume(&shell, -dy);
                }
                glib::Propagation::Stop
            }
        });
        root.add_controller(wheel);
        // A list that closes starts the rest again.
        for menu in [&settings, &chapters_button, &tracks] {
            let wake = wake.clone();
            menu.connect_active_notify(move |_| wake());
        }
        let woken = wake.clone();
        queue.connect_active_notify(move |_| woken());
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed({
            let wake = wake.clone();
            move |_, key, _, _| {
                wake();
                match (key, weak.upgrade()) {
                    (gtk::gdk::Key::Escape, Some(shell)) => {
                        shell.close_video_fullscreen();
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            }
        });
        root.add_controller(keys);
        // A click plays or pauses, as the setting says; a double-click leaves. A tap on a
        // touch screen shows the controls, as there is no pointer to wake them.
        let click = gtk::GestureClick::builder()
            .button(gtk::gdk::BUTTON_PRIMARY)
            .build();
        let weak = Rc::downgrade(self);
        click.connect_pressed({
            let wake = wake.clone();
            move |gesture, presses, _, _| {
                let Some(player) = weak.upgrade() else {
                    return;
                };
                let Some(shell) = player.shell() else {
                    return;
                };
                let touch = gesture
                    .current_event_device()
                    .is_some_and(|device| device.source() == gtk::gdk::InputSource::Touchscreen);
                let toggles = !touch
                    && shell
                        .settings
                        .current
                        .borrow()
                        .player_display
                        .video_click_toggles_playback;
                match presses {
                    1 if touch => wake(),
                    1 if toggles => shell.products.playback.play_pause(),
                    2 => {
                        // The first click of the two played or paused; the second gives that
                        // back as it leaves.
                        if toggles {
                            shell.products.playback.play_pause();
                        }
                        player.close_video_fullscreen();
                    }
                    _ => {}
                }
            }
        });
        picture.add_controller(click);

        let weak = Rc::downgrade(self);
        let refresh = glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            shell.refresh_video_fullscreen();
            glib::ControlFlow::Continue
        });

        let overlay = &shell.chrome.app_root_overlay;
        overlay.add_overlay(&view);
        overlay.set_measure_overlay(&view, false);
        // The window's header is not part of the picture.
        shell.chrome.topbar.header.set_visible(false);
        let window = &shell.chrome.window;
        let took_screen = !window.is_fullscreen();
        if took_screen {
            window.fullscreen();
        }
        root.grab_focus();
        wake();
        self.views.video.fullscreen.replace(Some(Fullscreen {
            view,
            root,
            queue,
            queue_pane,
            picture,
            title,
            artist,
            chapter,
            ends,
            elapsed,
            seek,
            duration,
            transport: buttons,
            mute_icon,
            volume,
            chapters_button,
            layout: Layout {
                narrow: Cell::new(None),
                bar,
                second,
                volume_group,
                tools,
                leave,
                heading_end,
            },
            chapters,
            refresh,
            rest,
            took_screen,
        }));
        self.refresh_video_fullscreen();
        // The track's lyrics load for the line on the picture.
        self.request_auto_lyrics_if_needed();
        self.sync_picture();
    }

    pub fn close_video_fullscreen(self: &Rc<Self>) {
        let Some(view) = self.views.video.fullscreen.borrow_mut().take() else {
            return;
        };
        view.refresh.remove();
        if let Some(timer) = view.rest.borrow_mut().take() {
            timer.remove();
        }
        view.picture.set_paintable(gtk::gdk::Paintable::NONE);
        // The queue goes back to the fullscreen player.
        let fullscreen = &self.views.fullscreen_player;
        super::queue_panel::host(&fullscreen.queue_host, &fullscreen.queue.root);
        if let Some(shell) = self.shell() {
            shell.chrome.app_root_overlay.remove_overlay(&view.view);
            shell.chrome.topbar.header.set_visible(true);
            if view.took_screen {
                shell.chrome.window.unfullscreen();
            }
        }
        self.sync_picture();
    }

    /// Shows `subtitle` on the playing video's picture.
    fn show_video_subtitle(self: &Rc<Self>, subtitle: &rufin_core::lyrics::VideoSubtitle) {
        use rufin_core::lyrics::VideoSubtitle;
        let lines = !matches!(subtitle, VideoSubtitle::Off | VideoSubtitle::Track { .. });
        self.update_playback_settings(|settings| {
            if !matches!(subtitle, VideoSubtitle::Track { .. }) {
                settings.lyrics_on_video = lines;
            }
        });
        let Some(window) = self.shell() else {
            return;
        };
        window.products.playback.set_subtitle_track(match subtitle {
            VideoSubtitle::Track { id } => Some(id.clone()),
            _ => None,
        });
        let label = match subtitle {
            VideoSubtitle::Subtitles { label } => Some(label.clone()),
            VideoSubtitle::Lyrics => None,
            VideoSubtitle::Off | VideoSubtitle::Track { .. } => return,
        };
        if let Some(media_id) = current_playback_media_id(self.selected_playback().as_deref()) {
            window.products.lyrics.choose_subtitle(media_id, label);
        }
    }

    /// The subtitles and the audio tracks the playing file can play, each a choice.
    fn video_tracks_popover(self: &Rc<Self>) -> gtk::Popover {
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        list.add_css_class("video-tracks");
        let heading = |text: String| {
            let heading = gtk::Label::new(Some(&text));
            heading.set_xalign(0.0);
            heading.add_css_class("heading");
            list.append(&heading);
        };
        let popover = gtk::Popover::new();
        let choices = |items: Vec<(String, bool, Box<dyn Fn(&Rc<Self>)>)>| {
            let mut group = None::<gtk::CheckButton>;
            for (label, active, choose) in items {
                let choice = gtk::CheckButton::with_label(&label);
                choice.set_group(group.as_ref());
                choice.set_active(active);
                let (weak, shown) = (Rc::downgrade(self), popover.downgrade());
                choice.connect_toggled(move |choice| {
                    if choice.is_active()
                        && let Some(shell) = weak.upgrade()
                    {
                        choose(&shell);
                        if let Some(shown) = shown.upgrade() {
                            shown.popdown();
                        }
                    }
                });
                group.get_or_insert(choice.clone());
                list.append(&choice);
            }
        };
        let tracks = (self.selected_playback())
            .and_then(|player| player.transport.current.as_ref()?.stream.clone())
            .map(|stream| stream.tracks)
            .unwrap_or_default();
        let lyrics = (self.shell())
            .is_some_and(|shell| shell.settings.current.borrow().playback.lyrics_on_video);
        let named = |index: usize, track: &playback::MediaTrack| {
            (track.title.clone())
                .or_else(|| track.language.clone())
                .unwrap_or_else(|| {
                    tr("Track {number}").replace("{number}", &(index + 1).to_string())
                })
        };
        // Off, the lyrics' own lines, one of the video's subtitles, or a track of the file.
        let current_lyrics = (self.selected_lyrics())
            .map(|lyrics| lyrics.projection.borrow().clone())
            .unwrap_or(rufin_core::lyrics::CurrentLyrics::Cleared);
        heading(tr("Subtitles"));
        choices(
            rufin_core::lyrics::video_subtitle_choices(&current_lyrics, tracks.clone(), lyrics)
                .into_iter()
                .map(|choice| {
                    let choose: Box<dyn Fn(&Rc<Self>)> = Box::new(move |shell: &Rc<Self>| {
                        shell.show_video_subtitle(&choice.subtitle);
                    });
                    (choice.title, choice.active, choose)
                })
                .collect(),
        );
        if tracks.audio.len() > 1 {
            heading(tr("Audio"));
            choices(
                tracks
                    .audio
                    .iter()
                    .enumerate()
                    .map(|(index, track)| {
                        let id = track.id.clone();
                        let choose: Box<dyn Fn(&Rc<Self>)> = Box::new(move |shell| {
                            if let Some(window) = shell.shell() {
                                window.products.playback.set_audio_track(id.clone());
                            }
                        });
                        (
                            named(index, track),
                            tracks.audio_playing.as_ref() == Some(&track.id),
                            choose,
                        )
                    })
                    .collect(),
            );
        }
        popover.set_child(Some(&list));
        popover
    }

    /// The transport's buttons, in `row`, and what each does.
    fn build_video_transport(self: &Rc<Self>, row: &gtk::Box) -> Transport {
        let step = |forward: bool| {
            let (icon, label) = if forward {
                (
                    "rufin-media-seek-forward-symbolic",
                    msgid("Forward 10 seconds"),
                )
            } else {
                (
                    "rufin-media-seek-backward-symbolic",
                    msgid("Back 10 seconds"),
                )
            };
            let button = widget_icon_button(label, &gtk::Image::from_icon_name(icon));
            button.update_property(&[gtk::accessible::Property::Label(&tr(label))]);
            button
        };
        let (play, play_icon) = play_icon_button("Play");
        let transport = Transport {
            shuffle: shuffle_icon_button("Shuffle"),
            previous: skip_icon_button(false, "Previous"),
            back: step(false),
            play,
            play_icon,
            forward: step(true),
            next: skip_icon_button(true, "Next"),
            repeat: repeat_icon_button("Repeat off"),
        };
        let Transport {
            shuffle,
            previous,
            back,
            play,
            forward,
            next,
            repeat,
            ..
        } = &transport;
        for button in [shuffle, previous, back, forward, next, repeat] {
            configure_transport_side_button(button);
        }
        configure_play_button(play);
        for button in [shuffle, previous, back, play, forward, next, repeat] {
            button.set_valign(gtk::Align::Center);
            row.append(button);
        }
        let act = |button: &gtk::Button,
                   act: fn(&Rc<Self>, &rufin_core::playback::PlaybackOwner)| {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(player) = weak.upgrade()
                    && let Some(shell) = player.shell()
                {
                    act(&player, &shell.products.playback);
                }
            });
        };
        act(shuffle, |player, playback| {
            if let Some(enabled) = player
                .selected_playback()
                .map(|view| view.controls.shuffle_enabled)
            {
                playback.set_shuffle(!enabled);
            }
        });
        act(previous, |_, playback| playback.previous());
        act(back, |_, playback| playback.seek_by(-SEEK_STEP_MILLIS));
        act(play, |_, playback| playback.play_pause());
        act(forward, |_, playback| playback.seek_by(SEEK_STEP_MILLIS));
        act(next, |_, playback| playback.next());
        act(repeat, |player, playback| {
            if player.selected_playback().is_some() {
                playback.cycle_repeat();
            }
        });
        transport
    }

    /// A list under a heading, of rows that each act once activated, in a popover.
    fn video_list_popover(heading: &str, rows: Vec<adw::ActionRow>) -> gtk::Popover {
        let popover = gtk::Popover::new();
        popover.add_css_class("video-fullscreen-list");
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("video-fullscreen-rows");
        let current = rows.iter().position(|row| row.has_css_class("current"));
        for row in rows {
            list.append(&row);
        }
        let shown = popover.downgrade();
        list.connect_row_activated(move |_, _| {
            if let Some(popover) = shown.upgrade() {
                popover.popdown();
            }
        });
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(420)
            .width_request(320)
            .child(&list)
            .build();
        let title = gtk::Label::new(Some(heading));
        title.set_xalign(0.0);
        title.add_css_class("heading");
        let content = gtk::Box::new(gtk::Orientation::Vertical, 2);
        content.append(&title);
        content.append(&scroller);
        popover.set_child(Some(&content));
        // The row that plays shows as the list opens.
        if let Some(index) = current {
            popover.connect_map(move |popover| {
                let list = popover
                    .child()
                    .and_then(|content| content.last_child())
                    .and_downcast::<gtk::ScrolledWindow>()
                    .and_then(|scroller| scroller.child())
                    .and_then(|viewport| viewport.first_child())
                    .and_downcast::<gtk::ListBox>();
                if let Some(row) = list.and_then(|list| list.row_at_index(index as i32)) {
                    row.grab_focus();
                }
            });
        }
        popover
    }

    /// The file's chapters, each with its picture and where it starts: one seeks there.
    fn video_chapters_popover(self: &Rc<Self>) -> gtk::Popover {
        let chapters = self
            .views
            .video
            .fullscreen
            .borrow()
            .as_ref()
            .map(|view| view.chapters.borrow().clone())
            .unwrap_or_default();
        let position = self.playback_position_now();
        let playing = chapters
            .iter()
            .rposition(|chapter| chapter.start_millis <= position);
        let rows = chapters
            .into_iter()
            .enumerate()
            .map(|(index, chapter)| {
                let start = chapter.start_millis;
                let row = adw::ActionRow::builder()
                    .title(rufin_core::playback::chapter_title(chapter, index as u32))
                    .subtitle(format_duration((start / 1_000) as u32))
                    .activatable(true)
                    .build();
                let frame = gtk::Picture::new();
                frame.set_can_shrink(true);
                frame.add_css_class("video-chapter-frame");
                crate::video::show_seek_frame(&frame, start);
                // The picture keeps its shape at a cover's height.
                let width = LIST_COVER_SIZE * 16 / 9;
                let clamp = adw::Clamp::builder()
                    .maximum_size(width)
                    .tightening_threshold(width)
                    .valign(gtk::Align::Center)
                    .child(&frame)
                    .build();
                clamp.set_size_request(width, -1);
                row.add_prefix(&clamp);
                if playing == Some(index) {
                    row.add_css_class("current");
                }
                let weak = Rc::downgrade(self);
                row.connect_activated(move |_| {
                    if let Some(shell) = weak.upgrade().and_then(|player| player.shell()) {
                        shell.products.playback.seek_millis(start);
                    }
                });
                row
            })
            .collect();
        Self::video_list_popover(&tr("Chapters"), rows)
    }

    /// The queue from the row that plays on: one plays from there.
    fn video_queue_popover(self: &Rc<Self>) -> gtk::Popover {
        let Some(shell) = self.shell() else {
            return gtk::Popover::new();
        };
        let (rows, current) = self
            .selected_playback()
            .map(|view| {
                let current = (view.transport.current.as_ref()).map(|current| current.row.position);
                (view.queue_window.clone(), current)
            })
            .unwrap_or_default();
        let rows = rows
            .into_iter()
            .filter(|row| current.is_none_or(|current| row.position >= current))
            .map(|entry: Arc<library::QueueRow>| {
                let track = &entry.track.metadata;
                let length = format_duration((track.duration_millis.max(0) / 1_000) as u32);
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&track.title))
                    .subtitle(glib::markup_escape_text(&format!(
                        "{} · {length}",
                        track.artist
                    )))
                    .activatable(true)
                    .build();
                let tile = ArtworkTile::new(LIST_COVER_SIZE);
                shell.artwork.bind_artwork_tile(
                    &tile,
                    crate::widgets::library_fields::opaque_artwork(
                        entry.track.artwork_binding.as_deref(),
                    ),
                    LIST_COVER_SIZE,
                );
                row.add_prefix(&tile.widget());
                if Some(entry.position) == current {
                    row.add_css_class("current");
                }
                let (weak, position) = (Rc::downgrade(&shell), entry.position);
                row.connect_activated(move |_| {
                    if let Some(shell) = weak.upgrade() {
                        shell.products.playback.activate(position);
                    }
                });
                row
            })
            .collect();
        Self::video_list_popover(&tr("Up next"), rows)
    }

    /// Shows or hides Up next: as the queue's pane beside the video in a wide window, and as a
    /// popover over the Up next button otherwise.
    fn show_video_queue(self: &Rc<Self>, shown: bool) {
        let guard = self.views.video.fullscreen.borrow();
        let Some(view) = guard.as_ref() else {
            return;
        };
        let wide = view.view.width() >= VIDEO_QUEUE_PANE_WIDTH;
        let fullscreen = &self.views.fullscreen_player;
        if shown && wide {
            super::queue_panel::host(&view.queue_pane, &fullscreen.queue.root);
            view.queue_pane.set_visible(true);
            drop(guard);
            self.render_queue_panel();
            return;
        }
        view.queue_pane.set_visible(false);
        if !shown {
            return;
        }
        let popover = self.video_queue_popover();
        popover.set_parent(&view.queue);
        popover.set_position(gtk::PositionType::Top);
        let queue = view.queue.downgrade();
        popover.connect_closed(move |popover| {
            if let Some(queue) = queue.upgrade() {
                queue.set_active(false);
            }
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
    }

    fn refresh_video_fullscreen(&self) {
        let view = self.views.video.fullscreen.borrow();
        let (Some(view), Some(player)) = (view.as_ref(), self.selected_playback()) else {
            return;
        };
        let narrow = view.root.width() > 0 && view.root.width() < NARROW_WIDTH;
        view.layout.arrange(&view.volume, narrow);
        // A window too narrow for the pane closes it.
        if view.queue_pane.is_visible() && view.view.width() < VIDEO_QUEUE_PANE_WIDTH {
            view.queue_pane.set_visible(false);
            view.queue.set_active(false);
        }
        let transport = &player.transport;
        let live = (transport.current.as_ref()).is_some_and(|current| current.live.is_some());
        if let Some(current) = &transport.current {
            let track = &current.row.track.metadata;
            view.title.set_text(&track.title);
            view.artist.set_text(&track.artist);
        }
        let state = transport.effective_state();
        let buttons = &view.transport;
        let playing = matches!(
            state,
            TransportStatus::Playing | TransportStatus::Buffering | TransportStatus::Resolving
        );
        buttons.play_icon.set_icon_name(Some(if playing {
            "rufin-media-playback-pause-symbolic"
        } else {
            "rufin-media-playback-start-symbolic"
        }));
        let name = super::bottom::playback_state_label(state);
        if buttons.play.tooltip_text().as_deref() != Some(name.as_str()) {
            buttons.play.set_tooltip_text(Some(&name));
            buttons
                .play
                .update_property(&[gtk::accessible::Property::Label(&name)]);
        }
        // In a room without control, going back and seeking are the host's.
        let ruled = (self.room.borrow().as_ref()).is_some_and(|room| !room.can_control);
        buttons.previous.set_sensitive(!live && !ruled);
        buttons.next.set_sensitive(!live);
        for step in [&buttons.back, &buttons.forward] {
            step.set_sensitive(transport.can_seek && !ruled);
        }
        set_active(&buttons.shuffle, player.controls.shuffle_enabled);
        let repeat = player.controls.repeat_mode;
        set_active(&buttons.repeat, repeat != QueueRepeatMode::Off);
        set_repeat_button_icon(&buttons.repeat, repeat);
        buttons
            .repeat
            .set_tooltip_text(Some(&super::bottom::repeat_label(repeat)));
        // The bar's volume follows the player's, as the bottom player's does.
        let (muted, volume) = (player.controls.muted, player.controls.volume);
        set_volume_icon(&view.mute_icon, volume_icon_state(muted, volume));
        if (view.volume.value() - volume).abs() > f64::EPSILON {
            view.volume.set_value(volume);
        }
        // A held output with no level of its own plays at its fixed level.
        view.volume.set_sensitive(
            !(transport.current.as_ref())
                .and_then(|current| current.stream.as_ref())
                .is_some_and(|stream| stream.fixed_volume),
        );
        let duration = (transport.duration_millis / 1_000).min(u64::from(u32::MAX)) as u32;
        let chapters = (transport.current.as_ref())
            .and_then(|current| current.stream.as_ref())
            .map(|stream| stream.tracks.chapters.clone())
            .unwrap_or_default();
        if *view.chapters.borrow() != chapters {
            view.seek.clear_marks();
            for chapter in &chapters {
                view.seek.add_mark(
                    (chapter.start_millis / 1_000) as f64,
                    gtk::PositionType::Top,
                    None,
                );
            }
            view.chapters_button.set_visible(!chapters.is_empty());
            view.chapters.replace(chapters);
        }
        // A drag shows where its release would land until playback is there.
        let position = self
            .seek_preview_seconds()
            .unwrap_or((self.playback_position_now() / 1_000) as u32)
            .min(duration);
        view.seek.set_range(0.0, f64::from(duration.max(1)));
        view.seek.set_value(f64::from(position));
        view.seek.set_sensitive(transport.can_seek && !ruled);
        view.elapsed.set_text(&format_duration(position));
        view.duration.set_text(&format_duration(duration));
        let rate = (self.shell())
            .map(|shell| shell.settings.current.borrow().playback.playback_rate)
            .unwrap_or(1.0);
        let caption = rufin_core::playback::video_caption(
            view.chapters.borrow().clone(),
            u64::from(position) * 1_000,
            if live { 0 } else { transport.duration_millis },
            rate,
            glib::real_time() / 1_000,
        );
        view.chapter
            .set_text(caption.chapter.as_deref().unwrap_or_default());
        view.ends
            .set_text(caption.ends_at.as_deref().unwrap_or_default());
    }
}
