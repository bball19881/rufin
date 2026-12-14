//! Where the picture of what plays shows: one place at a time.

use std::rc::Rc;

use gtk::prelude::*;

impl super::PlayerUi {
    /// The sidebar shows the lyrics: its lyrics panel is on, and no picture plays in the
    /// panel it shares with the visualizer, where the lyrics are the picture's subtitle.
    pub(super) fn right_lyrics_shown(&self) -> bool {
        self.lyrics.panel_visible.get()
            && !(self.right_panel.video.is_visible()
                && self
                    .shell()
                    .is_some_and(|shell| shell.settings.current.borrow().right_panel.combined))
    }

    /// The Video toggle: every track with a video plays it, until it is turned off again.
    pub fn set_video(self: &Rc<Self>, on: bool) {
        let Some(shell) = self.shell() else {
            return;
        };
        shell
            .settings
            .update_app_settings("video toggle", |settings| {
                let changed = settings.playback.video_mode != on;
                settings.playback.video_mode = on;
                changed
            });
        self.sync_picture();
    }

    /// Whether the track's video shows: it has one, and Video is on. The fullscreen player is
    /// then the video's view.
    pub(crate) fn video_shows(&self) -> bool {
        let Some(shell) = self.shell() else {
            return false;
        };
        let settings = shell.settings.current.borrow();
        let player = self.selected_playback();
        settings.playback.show_video
            && settings.playback.video_mode
            && rufin_core::playback::video_toggle(
                &settings,
                player
                    .as_ref()
                    .and_then(|player| player.transport.current.as_ref()),
            ) == Some(true)
    }

    /// Plays the picture in one place: over the whole window while the video's view is open,
    /// else in the mini players' cover, else in the sidebar or the bar's cover. Tells playback
    /// whether a picture shows at all.
    pub fn sync_picture(self: &Rc<Self>) {
        let Some(shell) = self.shell() else {
            return;
        };
        let (offered, shown) = {
            let settings = shell.settings.current.borrow();
            let offered = settings.playback.show_video;
            (offered, offered && settings.playback.video_mode)
        };
        crate::video::set_offered(offered);
        shell.products.playback.set_picture_enabled(shown);
        // The Video toggle, beside More in the bar and among Now Playing's toggles.
        let toggle = {
            let settings = shell.settings.current.borrow();
            let player = self.selected_playback();
            rufin_core::playback::video_toggle(
                &settings,
                player
                    .as_ref()
                    .and_then(|player| player.transport.current.as_ref()),
            )
        };
        let has_video = toggle == Some(true);
        // A video that has not started has its picture still to come.
        let starting = self.selected_playback().is_some_and(|player| {
            matches!(
                player.transport.state,
                playback::TransportStatus::Resolving | playback::TransportStatus::Buffering
            )
        });
        // The Video switches, on the pictures and the covers of a track with a video.
        self.views.video.toggle.set(toggle);
        for switch in self.video_switches() {
            if switch.is_active() != has_video {
                switch.set_active(has_video);
            }
        }
        if toggle.is_none() {
            self.views.video.bar_switch.set_visible(false);
        }
        // The fullscreen player is the video's view while the video shows: the view stays
        // through a change of track, and leaves with the video for the player.
        if self.video_fullscreen_open() && !(shown && has_video) {
            self.close_video_fullscreen();
            self.show_fullscreen_player(false);
            return;
        }
        if shown
            && has_video
            && self.fullscreen_player_visible()
            && self.mini.get() == super::MiniPlayer::Off
        {
            self.hide_fullscreen_player(None, false);
            self.open_video_fullscreen();
            return;
        }
        let picture = crate::video::picture().filter(|_| shown);
        // The video whose picture leaves has its own cover under it; another track's cover
        // is still to come.
        let track = self.selected_playback().and_then(|player| {
            (player.transport.current.as_ref()).map(|current| current.id.media_uri.clone())
        });
        if picture.is_some() {
            self.views.video.track.replace(track.clone());
        }
        let same_track = *self.views.video.track.borrow() == track;
        let whole = self.video_fullscreen_open();
        let now_playing = !whole && self.fullscreen_player_visible();
        // The lyrics' offset editor has the sidebar's panel: its lines are picked as they
        // start, so the picture plays in the bar meanwhile.
        let syncing = self.lyrics.panel_visible.get()
            && (self.selected_lyrics()).is_some_and(|lyrics| lyrics.right_pane.syncing());
        let sidebar = !whole
            && !now_playing
            && !syncing
            && self.right_sidebar_visible()
            && shell.settings.current.borrow().playback.video_in_sidebar;
        self.set_video_fullscreen_picture(picture.as_ref().filter(|_| whole));
        for (cover, here) in [
            (&self.views.fullscreen_player.cover, now_playing),
            (
                &self.views.player_controls.cover,
                !whole && !now_playing && !sidebar,
            ),
        ] {
            // A picture that left a video that still plays has news on its way.
            let awaited = here && has_video && (starting || cover.shows_video());
            cover.set_video(picture.as_ref().filter(|_| here), awaited);
            if !awaited && same_track {
                cover.show_cover();
            }
        }
        // The picture lies over the cover, under its subtitle and its buttons.
        let stage = &self.views.fullscreen_player.cover.area;
        let line = self.views.video.lines.get().map(|(line, _)| line);
        for over in line.into_iter().chain([&self.views.video.osd]) {
            over.insert_before(stage, gtk::Widget::NONE);
        }
        let bar = &self.views.player_controls.cover.area;
        (self.views.video.bar_switch).insert_before(bar, gtk::Widget::NONE);
        // In the sidebar the picture has the visualizer's panel, which shows for it.
        let panel = &self.right_panel;
        let in_sidebar = picture.as_ref().filter(|_| sidebar);
        panel.picture.set_paintable(in_sidebar);
        if panel.video.is_visible() != in_sidebar.is_some() {
            panel.video.set_visible(in_sidebar.is_some());
            self.arrange_sidebar_panels();
        }
        // A picture has the lyrics line on it where the lyrics do not show beside it.
        if let Some((stage, side)) = self.views.video.lines.get() {
            stage.set_visible(
                now_playing && picture.is_some() && !self.fullscreen_lyrics_surface_visible(),
            );
            side.set_visible(in_sidebar.is_some() && !self.right_lyrics_shown());
        }
        // Over a picture in the panel they share, the lyrics keep their controls and leave
        // their text to the picture's subtitle.
        if let Some(lyrics) = self.selected_lyrics() {
            lyrics
                .right_pane
                .set_text_hidden(self.lyrics.panel_visible.get() && !self.right_lyrics_shown());
        }
        panel.video_osd.set_visible(in_sidebar.is_some());
        if in_sidebar.is_some() && !self.right_lyrics_shown() {
            panel.lyrics_host.add_css_class("over-video");
        } else {
            panel.lyrics_host.remove_css_class("over-video");
        }
        self.request_auto_lyrics_if_needed();
        self.views
            .visualizer
            .sidebar_area
            .set_visible(panel.visualizer_visible.get() && in_sidebar.is_none());
        // The mini players' picture has the switch and Fullscreen; a video's cover the switch.
        self.views
            .video
            .osd
            .set_visible(now_playing && toggle.is_some());
        self.views
            .video
            .osd_fullscreen
            .set_visible(picture.is_some() && now_playing);
        if now_playing {
            self.apply_fullscreen_responsive_layout();
        }
    }
}
