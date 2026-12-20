//! Keyboard shortcuts and mouse actions: what each client binds, its defaults per platform,
//! and the one key format every client writes, reads and matches.
//!
//! A key is written `Primary+Shift+Right`: modifiers, then a key name. `Primary` is Ctrl, or ⌘
//! on macOS; `Ctrl` is the Control key where that differs (macOS). Key names are GDK's
//! keysym names (`space`, `Return`, `Right`, `comma`, `F5`, `a`); a letter is lower case, and
//! a symbol is the one the key typed, so Shift is not written beside it (`Primary+question`).

use std::collections::BTreeMap;

use localization::msgid;
use serde::{Deserialize, Serialize};

use super::{SettingsError, SettingsOwner, SettingsSection, app::Settings};

/// The platform whose conventions pick a default and name a key.
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyPlatform {
    Mac,
    Other,
}

impl KeyPlatform {
    pub const fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::Other
        }
    }
}

/// Where an action can run.
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutPlace {
    /// Every client.
    Everywhere,
    /// Where the layout has side panels: desktop, the browser, and wide Android windows.
    SidePanels,
    /// Desktop windows only: the browser and Android have their own.
    Desktop,
}

#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutGroup {
    Playback,
    QueueAndSelection,
    Navigation,
    Playlists,
    View,
    App,
}

impl ShortcutGroup {
    pub const ALL: [Self; 6] = [
        Self::Playback,
        Self::QueueAndSelection,
        Self::Navigation,
        Self::Playlists,
        Self::View,
        Self::App,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Playback => msgid("Playback"),
            Self::QueueAndSelection => msgid("Queue and selection"),
            Self::Navigation => msgid("Navigation"),
            Self::Playlists => msgid("Playlists"),
            Self::View => msgid("View"),
            Self::App => msgid("App"),
        }
    }

    pub fn section(self) -> SettingsSection {
        match self {
            Self::Playback => SettingsSection::ShortcutsPlayback,
            Self::QueueAndSelection => SettingsSection::ShortcutsQueueAndSelection,
            Self::Navigation => SettingsSection::ShortcutsNavigation,
            Self::Playlists => SettingsSection::ShortcutsPlaylists,
            Self::View => SettingsSection::ShortcutsView,
            Self::App => SettingsSection::ShortcutsApp,
        }
    }
}

macro_rules! shortcut_actions {
    ($( $variant:ident = $id:literal, $title:literal, $group:ident, $place:ident, global: $global:literal,
        other: $other:literal, mac: $mac:literal; )*) => {
        /// Something a key can do.
        #[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
        #[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        pub enum ShortcutAction { $( #[serde(rename = $id)] $variant, )* }

        impl ShortcutAction {
            pub const ALL: &[Self] = &[$( Self::$variant, )*];

            /// Its name in `rufin.toml` and GTK's action name.
            pub fn id(self) -> &'static str {
                match self { $( Self::$variant => $id, )* }
            }

            pub fn from_id(id: &str) -> Option<Self> {
                match id { $( $id => Some(Self::$variant), )* _ => None }
            }

            pub fn title(self) -> &'static str {
                match self { $( Self::$variant => msgid($title), )* }
            }

            pub fn group(self) -> ShortcutGroup {
                match self { $( Self::$variant => ShortcutGroup::$group, )* }
            }

            pub fn place(self) -> ShortcutPlace {
                match self { $( Self::$variant => ShortcutPlace::$place, )* }
            }

            /// Whether it can run while Rufin is in the background.
            pub fn can_be_global(self) -> bool {
                match self { $( Self::$variant => $global, )* }
            }

            /// Its key when the user set none.
            pub fn default_key(self, platform: KeyPlatform) -> Option<KeyCombo> {
                let key = match (self, platform) {
                    $( (Self::$variant, KeyPlatform::Mac) => $mac,
                       (Self::$variant, KeyPlatform::Other) => $other, )*
                };
                (!key.is_empty()).then(|| KeyCombo::parse(key).expect("a default key parses"))
            }
        }
    };
}

shortcut_actions! {
    PlayPause = "play-pause", "Play/Pause", Playback, Everywhere, global: true, other: "space", mac: "space";
    NextTrack = "next-track", "Next track", Playback, Everywhere, global: true, other: "Primary+Right", mac: "Primary+Right";
    PreviousTrack = "previous-track", "Previous track", Playback, Everywhere, global: true, other: "Primary+Left", mac: "Primary+Left";
    SeekForward = "seek-forward", "Seek forward", Playback, Everywhere, global: true, other: "Shift+Right", mac: "Primary+Alt+Right";
    SeekBackward = "seek-backward", "Seek backward", Playback, Everywhere, global: true, other: "Shift+Left", mac: "Primary+Alt+Left";
    VolumeUp = "volume-up", "Volume up", Playback, Everywhere, global: true, other: "Primary+Up", mac: "Primary+Up";
    VolumeDown = "volume-down", "Volume down", Playback, Everywhere, global: true, other: "Primary+Down", mac: "Primary+Down";
    Mute = "mute", "Mute", Playback, Everywhere, global: true, other: "Primary+m", mac: "Primary+Alt+Down";
    ToggleShuffle = "toggle-shuffle", "Shuffle", Playback, Everywhere, global: true, other: "Primary+s", mac: "Alt+s";
    CycleRepeat = "cycle-repeat", "Repeat", Playback, Everywhere, global: true, other: "Primary+r", mac: "Alt+r";
    ToggleFavorite = "toggle-favorite", "Favorite playing track", Playback, Everywhere, global: true, other: "Alt+Shift+b", mac: "Alt+Shift+b";
    ToggleAutoDj = "toggle-auto-dj", "Auto DJ", Playback, Everywhere, global: true, other: "", mac: "";
    CrossfadeOff = "crossfade-off", "Crossfade off", Playback, Everywhere, global: false, other: "", mac: "";
    CrossfadeFixed = "crossfade-fixed", "Fixed crossfade", Playback, Everywhere, global: false, other: "", mac: "";
    CrossfadeAdaptive = "crossfade-adaptive", "Adaptive crossfade", Playback, Everywhere, global: false, other: "", mac: "";
    PreviousAudioOutput = "previous-audio-output", "Previous audio output", Playback, Everywhere, global: true, other: "Primary+Shift+Up", mac: "Primary+Alt+Shift+Up";
    NextAudioOutput = "next-audio-output", "Next audio output", Playback, Everywhere, global: true, other: "Primary+Shift+Down", mac: "Primary+Alt+Shift+Down";
    SelectionPlayNext = "selection-play-next", "Play selection next", QueueAndSelection, Everywhere, global: false, other: "Primary+Return", mac: "Primary+Return";
    SelectionPlayLater = "selection-play-later", "Add selection to queue", QueueAndSelection, Everywhere, global: false, other: "Primary+Shift+Return", mac: "Primary+Shift+Return";
    SelectionEditMetadata = "selection-edit-metadata", "Edit selection's metadata", QueueAndSelection, Everywhere, global: false, other: "Alt+Return", mac: "Primary+i";
    SelectionAddToPlaylist = "selection-add-to-playlist", "Add selection to playlist", QueueAndSelection, Everywhere, global: false, other: "", mac: "";
    SelectionDownload = "selection-download", "Download selection", QueueAndSelection, Everywhere, global: false, other: "", mac: "";
    SelectionRemove = "selection-remove", "Remove selection", QueueAndSelection, Everywhere, global: false, other: "Delete", mac: "BackSpace";
    ClearQueue = "clear-queue", "Clear queue", QueueAndSelection, Everywhere, global: false, other: "", mac: "";
    PlayMix = "play-mix", "Play a mix", QueueAndSelection, Everywhere, global: false, other: "", mac: "";
    PlayMixNext = "play-mix-next", "Play a mix next", QueueAndSelection, Everywhere, global: false, other: "", mac: "";
    PlayMixLater = "play-mix-later", "Add a mix to queue", QueueAndSelection, Everywhere, global: false, other: "", mac: "";
    PlaylistMoveUp = "playlist-move-up", "Move playlist entry up", QueueAndSelection, Everywhere, global: false, other: "Alt+Up", mac: "Alt+Up";
    PlaylistMoveDown = "playlist-move-down", "Move playlist entry down", QueueAndSelection, Everywhere, global: false, other: "Alt+Down", mac: "Alt+Down";
    PlaylistMoveStart = "playlist-move-start", "Move playlist entry to top", QueueAndSelection, Everywhere, global: false, other: "Alt+Home", mac: "Alt+Home";
    PlaylistMoveEnd = "playlist-move-end", "Move playlist entry to bottom", QueueAndSelection, Everywhere, global: false, other: "Alt+End", mac: "Alt+End";
    NavigateSearch = "navigate-search", "Search everything", Navigation, Everywhere, global: false, other: "Primary+k", mac: "Primary+k";
    FocusSearch = "focus-search", "Search this page", Navigation, Everywhere, global: false, other: "Primary+f", mac: "Primary+f";
    GoBack = "go-back", "Back", Navigation, Everywhere, global: false, other: "Alt+Left", mac: "Primary+bracketleft";
    GoForward = "go-forward", "Forward", Navigation, Everywhere, global: false, other: "Alt+Right", mac: "Primary+bracketright";
    RefreshLibrary = "refresh-library", "Refresh library", Navigation, Everywhere, global: false, other: "F5", mac: "Primary+r";
    CycleTabs = "cycle-tabs", "Next tab", Navigation, Everywhere, global: false, other: "Primary+Tab", mac: "Ctrl+Tab";
    NextSource = "next-source", "Next library", Navigation, Everywhere, global: false, other: "Primary+Alt+Tab", mac: "Primary+Alt+Tab";
    ListeningOverview = "listening-overview", "Listening overview", Navigation, Everywhere, global: false, other: "", mac: "";
    ShowReleaseNotes = "show-release-notes", "What's new", Navigation, Everywhere, global: false, other: "", mac: "";
    NewPlaylist = "new-playlist", "New playlist", Playlists, Everywhere, global: false, other: "Primary+n", mac: "Primary+n";
    NewSmartPlaylist = "new-smart-playlist", "New smart playlist", Playlists, Everywhere, global: false, other: "", mac: "";
    NewPlaylistFolder = "new-playlist-folder", "New playlist folder", Playlists, Everywhere, global: false, other: "", mac: "";
    ImportPlaylist = "import-playlist", "Import playlist", Playlists, Everywhere, global: false, other: "", mac: "";
    ToggleLeftSidebar = "toggle-left-sidebar", "Sidebar", View, SidePanels, global: false, other: "F9", mac: "Ctrl+Primary+s";
    ToggleQueue = "toggle-queue", "Queue panel", View, SidePanels, global: false, other: "Alt+Shift+q", mac: "Primary+Alt+u";
    ShowLyricsPanel = "show-lyrics-panel", "Lyrics panel", View, SidePanels, global: false, other: "", mac: "";
    ShowVisualizerPanel = "show-visualizer-panel", "Visualizer panel", View, SidePanels, global: false, other: "", mac: "";
    ShowVisualizerLyricsPanel = "show-visualizer-lyrics-panel", "Lyrics and visualizer panel", View, SidePanels, global: false, other: "", mac: "";
    ToggleLyrics = "toggle-lyrics", "Lyrics", View, Everywhere, global: false, other: "", mac: "";
    CycleLayout = "cycle-layout", "Next layout", View, Everywhere, global: false, other: "", mac: "";
    ToggleFullscreenPlayer = "toggle-fullscreen-player", "Now playing", View, Everywhere, global: false, other: "Primary+Shift+f", mac: "Primary+Shift+f";
    ToggleFullscreen = "toggle-fullscreen", "Fullscreen window", View, Desktop, global: false, other: "F11", mac: "Ctrl+Primary+f";
    TogglePrivateMode = "toggle-private-mode", "Private mode", View, Everywhere, global: false, other: "", mac: "";
    ToggleOffline = "toggle-offline", "Offline", View, Everywhere, global: false, other: "", mac: "";
    Preferences = "preferences", "Preferences", App, Everywhere, global: false, other: "Primary+comma", mac: "Primary+comma";
    ShowShortcuts = "show-shortcuts", "Keyboard shortcuts", App, Desktop, global: false, other: "Primary+question", mac: "Primary+slash";
    ShowPrimaryMenu = "show-primary-menu", "Main menu", App, Desktop, global: false, other: "F10", mac: "";
    Troubleshooting = "troubleshooting", "Troubleshooting", App, Everywhere, global: false, other: "Primary+Shift+i", mac: "Primary+Alt+i";
    CloseWindow = "close-window", "Close window", App, Desktop, global: false, other: "Primary+w", mac: "Primary+w";
    Quit = "quit", "Quit", App, Desktop, global: false, other: "Primary+q", mac: "Primary+q";
}

/// A row of ten keys: a modifier with the digits 1 to 0.
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DigitRow {
    /// Opens the sidebar's items.
    SidebarItems,
    /// Picks a library.
    Libraries,
}

impl DigitRow {
    pub const ALL: [Self; 2] = [Self::SidebarItems, Self::Libraries];

    pub fn title(self) -> &'static str {
        match self {
            Self::SidebarItems => msgid("Sidebar items 1–10"),
            Self::Libraries => msgid("Libraries 1–10"),
        }
    }

    pub fn default_keys(self, platform: KeyPlatform) -> DigitKeys {
        match (self, platform) {
            (Self::SidebarItems, KeyPlatform::Mac) => DigitKeys::Primary,
            (Self::SidebarItems, KeyPlatform::Other) => DigitKeys::Alt,
            (Self::Libraries, _) => DigitKeys::PrimaryAlt,
        }
    }
}

/// The modifiers that go with the digits.
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DigitKeys {
    Alt,
    Primary,
    PrimaryAlt,
    Off,
}

impl DigitKeys {
    pub const ALL: [Self; 4] = [Self::Alt, Self::Primary, Self::PrimaryAlt, Self::Off];

    pub fn modifiers(self) -> Option<u8> {
        match self {
            Self::Alt => Some(ALT),
            Self::Primary => Some(PRIMARY),
            Self::PrimaryAlt => Some(PRIMARY | ALT),
            Self::Off => None,
        }
    }

    /// The caps of its first key, as a choice names it.
    pub fn caps(self, platform: KeyPlatform) -> Vec<String> {
        self.modifiers()
            .map(|modifiers| {
                KeyCombo {
                    modifiers,
                    key: "1".into(),
                }
                .caps(platform)
            })
            .unwrap_or_default()
    }
}

/// What a double-click on a track (a tap on Android) or a middle-click on an item does.
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackClick {
    /// Plays the list from that track.
    Play,
    PlayNext,
    PlayLater,
    Nothing,
}

impl TrackClick {
    pub const ALL: [Self; 4] = [Self::Play, Self::PlayNext, Self::PlayLater, Self::Nothing];

    pub fn title(self) -> &'static str {
        match self {
            Self::Play => msgid("Play"),
            Self::PlayNext => msgid("Play Next"),
            Self::PlayLater => msgid("Play Later"),
            Self::Nothing => msgid("Nothing"),
        }
    }
}

/// Keys and clicks: only what the user changed is kept.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct InputSettings {
    /// Keys the user set, by action; an empty key removes the default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub shortcuts: BTreeMap<ShortcutAction, String>,
    /// Keys that work while Rufin is in the background, where Rufin owns them (not on
    /// Wayland, where the desktop keeps them).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub global_shortcuts: BTreeMap<ShortcutAction, String>,
    /// The digit rows the user set; one left out keeps its default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub digits: BTreeMap<DigitRow, DigitKeys>,
    #[serde(default = "default_track_activation")]
    pub track_activation: TrackClick,
    #[serde(default = "default_track_middle_click")]
    pub track_middle_click: TrackClick,
    /// Whether the desktop's global shortcuts portal has Rufin's actions, so a start binds
    /// them again without asking.
    #[serde(default)]
    pub portal_shortcuts_bound: bool,
}

fn default_track_activation() -> TrackClick {
    TrackClick::Play
}

fn default_track_middle_click() -> TrackClick {
    TrackClick::Nothing
}

impl Default for InputSettings {
    fn default() -> Self {
        Self {
            shortcuts: BTreeMap::new(),
            global_shortcuts: BTreeMap::new(),
            digits: BTreeMap::new(),
            track_activation: default_track_activation(),
            track_middle_click: default_track_middle_click(),
            portal_shortcuts_bound: false,
        }
    }
}

pub const PRIMARY: u8 = 1;
/// The Control key where it is not Primary (macOS); elsewhere it reads as Primary.
pub const CONTROL: u8 = 2;
pub const ALT: u8 = 4;
pub const SHIFT: u8 = 8;
pub const SUPER: u8 = 16;

const MODIFIER_NAMES: [(u8, &str); 5] = [
    (CONTROL, "Ctrl"),
    (PRIMARY, "Primary"),
    (ALT, "Alt"),
    (SHIFT, "Shift"),
    (SUPER, "Super"),
];

/// One key with its modifiers.
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
pub struct KeyCombo {
    pub modifiers: u8,
    pub key: String,
}

/// Why a pressed key can't be a shortcut.
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyRefusal {
    /// Only modifiers so far: keep listening.
    Incomplete,
    /// It moves through the page (Escape, Tab, arrows, Enter, Home, End, Page Up/Down).
    MovesFocus,
}

impl KeyCombo {
    pub fn parse(text: &str) -> Option<Self> {
        let mut modifiers = 0;
        let mut parts = text.split('+').peekable();
        let mut key = None;
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                key = Some(part);
                break;
            }
            let (bit, _) = MODIFIER_NAMES.iter().find(|(_, name)| *name == part)?;
            modifiers |= bit;
        }
        let key = key.filter(|key| !key.is_empty())?;
        Some(Self::new(modifiers, key))
    }

    /// A key as a client read it: `key` is the keysym name of what the key typed.
    pub fn new(modifiers: u8, key: &str) -> Self {
        let mut modifiers = modifiers;
        let key = canonical_name(key);
        let key = if key.chars().count() == 1 {
            let character = key.chars().next().unwrap_or_default();
            if character.is_alphabetic() {
                character.to_lowercase().to_string()
            } else {
                // A symbol is what Shift typed, so Shift is part of it.
                if !character.is_ascii_digit() {
                    modifiers &= !SHIFT;
                }
                symbol_name(character).unwrap_or(key).to_string()
            }
        } else {
            if symbol_name_is_shifted(key) {
                modifiers &= !SHIFT;
            }
            key.to_string()
        };
        Self { modifiers, key }
    }

    /// The pressed key as a shortcut, or why it can't be one.
    pub fn from_press(modifiers: u8, key: &str) -> Result<Self, KeyRefusal> {
        if key.is_empty() || is_modifier_key(canonical_name(key)) {
            return Err(KeyRefusal::Incomplete);
        }
        let combo = Self::new(modifiers, key);
        if combo.modifiers & !SHIFT == 0 && MOVES_FOCUS.contains(&combo.key.as_str()) {
            return Err(KeyRefusal::MovesFocus);
        }
        Ok(combo)
    }

    /// `modifiers` as `platform` reads them: Control is Primary except on macOS.
    pub fn modifiers_on(&self, platform: KeyPlatform) -> u8 {
        if platform == KeyPlatform::Other && self.modifiers & CONTROL != 0 {
            (self.modifiers & !CONTROL) | PRIMARY
        } else {
            self.modifiers
        }
    }

    /// Whether it fires while the user types: no modifier but Shift.
    pub fn is_plain(&self) -> bool {
        self.modifiers & !SHIFT == 0
    }

    /// GTK's accelerator string on `platform`. GTK reads `<Primary>` as Control everywhere, so
    /// Command on macOS is `<Meta>`.
    pub fn accelerator(&self, platform: KeyPlatform) -> String {
        let modifiers = self.modifiers_on(platform);
        let primary = if platform == KeyPlatform::Mac {
            "<Meta>"
        } else {
            "<Control>"
        };
        let mut text = String::new();
        for (bit, name) in [
            (CONTROL, "<Control>"),
            (PRIMARY, primary),
            (ALT, "<Alt>"),
            (SHIFT, "<Shift>"),
            (SUPER, "<Super>"),
        ] {
            if modifiers & bit != 0 {
                text.push_str(name);
            }
        }
        text.push_str(&self.key);
        text
    }

    /// The caps a client draws for it, in `platform`'s order and names. Words are msgids.
    pub fn caps(&self, platform: KeyPlatform) -> Vec<String> {
        let modifiers = self.modifiers_on(platform);
        let mut caps = Vec::new();
        let order: &[(u8, &str)] = match platform {
            KeyPlatform::Mac => &[(CONTROL, "⌃"), (ALT, "⌥"), (SHIFT, "⇧"), (PRIMARY, "⌘")],
            KeyPlatform::Other => &[
                (PRIMARY, msgid("Ctrl")),
                (ALT, msgid("Alt")),
                (SHIFT, msgid("Shift")),
                (SUPER, msgid("Super")),
            ],
        };
        for (bit, name) in order {
            if modifiers & bit != 0 {
                caps.push((*name).to_string());
            }
        }
        caps.push(key_cap(&self.key, platform));
        caps
    }
}

impl std::fmt::Display for KeyCombo {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (bit, name) in MODIFIER_NAMES {
            if self.modifiers & bit != 0 {
                write!(formatter, "{name}+")?;
            }
        }
        formatter.write_str(&self.key)
    }
}

/// The keys a press can't be without a modifier, because they move through a page.
pub const MOVES_FOCUS: &[&str] = &[
    "Escape",
    "Tab",
    "ISO_Left_Tab",
    "Up",
    "Down",
    "Left",
    "Right",
    "Return",
    "KP_Enter",
    "Home",
    "End",
    "Page_Up",
    "Page_Down",
];

fn is_modifier_key(key: &str) -> bool {
    matches!(
        key,
        "Control_L"
            | "Control_R"
            | "Shift_L"
            | "Shift_R"
            | "Alt_L"
            | "Alt_R"
            | "Meta_L"
            | "Meta_R"
            | "Super_L"
            | "Super_R"
            | "Hyper_L"
            | "Hyper_R"
            | "ISO_Level3_Shift"
            | "Caps_Lock"
    )
}

/// A symbol's keysym name, and whether Shift types it (and so isn't written).
pub const SYMBOLS: &[(char, &str, bool)] = &[
    (' ', "space", false),
    (',', "comma", false),
    ('.', "period", false),
    ('/', "slash", false),
    (';', "semicolon", false),
    ('\'', "apostrophe", false),
    ('[', "bracketleft", false),
    (']', "bracketright", false),
    ('\\', "backslash", false),
    ('-', "minus", false),
    ('=', "equal", false),
    ('`', "grave", false),
    ('?', "question", true),
    ('!', "exclam", true),
    ('@', "at", true),
    ('#', "numbersign", true),
    ('$', "dollar", true),
    ('%', "percent", true),
    ('^', "asciicircum", true),
    ('&', "ampersand", true),
    ('*', "asterisk", true),
    ('(', "parenleft", true),
    (')', "parenright", true),
    ('_', "underscore", true),
    ('+', "plus", true),
    (':', "colon", true),
    ('"', "quotedbl", true),
    ('<', "less", true),
    ('>', "greater", true),
    ('{', "braceleft", true),
    ('}', "braceright", true),
    ('|', "bar", true),
    ('~', "asciitilde", true),
];

fn symbol_name(character: char) -> Option<&'static str> {
    SYMBOLS
        .iter()
        .find(|(symbol, _, _)| *symbol == character)
        .map(|(_, name, _)| *name)
}

fn symbol_name_is_shifted(name: &str) -> bool {
    SYMBOLS
        .iter()
        .any(|(_, symbol, shifted)| *shifted && *symbol == name)
}

/// Spellings clients send for keys the catalog names otherwise: browsers' and keypads'.
pub const KEY_ALIASES: &[(&str, &str)] = &[
    ("Enter", "Return"),
    ("enter", "Return"),
    ("return", "Return"),
    ("Backspace", "BackSpace"),
    ("backspace", "BackSpace"),
    ("Esc", "Escape"),
    ("escape", "Escape"),
    ("PageUp", "Page_Up"),
    ("Prior", "Page_Up"),
    ("PageDown", "Page_Down"),
    ("Next", "Page_Down"),
    ("ArrowUp", "Up"),
    ("KP_Up", "Up"),
    ("ArrowDown", "Down"),
    ("KP_Down", "Down"),
    ("ArrowLeft", "Left"),
    ("KP_Left", "Left"),
    ("ArrowRight", "Right"),
    ("KP_Right", "Right"),
    ("Space", "space"),
    ("KP_Space", "space"),
    ("Del", "Delete"),
    ("KP_Delete", "Delete"),
    ("KP_Home", "Home"),
    ("KP_End", "End"),
    ("MediaPlayPause", "AudioPlay"),
    ("MediaTrackNext", "AudioNext"),
    ("MediaTrackPrevious", "AudioPrev"),
    ("MediaStop", "AudioStop"),
    ("AudioVolumeUp", "AudioRaiseVolume"),
    ("AudioVolumeDown", "AudioLowerVolume"),
    ("AudioVolumeMute", "AudioMute"),
    // Android's key codes, as KeyEvent.keyCodeToString names them; letters, digits and F keys are
    // KEYCODE_ and the key.
    ("KEYCODE_SPACE", "space"),
    ("KEYCODE_ENTER", "Return"),
    ("KEYCODE_NUMPAD_ENTER", "KP_Enter"),
    ("KEYCODE_DEL", "BackSpace"),
    ("KEYCODE_FORWARD_DEL", "Delete"),
    ("KEYCODE_ESCAPE", "Escape"),
    ("KEYCODE_TAB", "Tab"),
    ("KEYCODE_DPAD_UP", "Up"),
    ("KEYCODE_DPAD_DOWN", "Down"),
    ("KEYCODE_DPAD_LEFT", "Left"),
    ("KEYCODE_DPAD_RIGHT", "Right"),
    ("KEYCODE_MOVE_HOME", "Home"),
    ("KEYCODE_MOVE_END", "End"),
    ("KEYCODE_PAGE_UP", "Page_Up"),
    ("KEYCODE_PAGE_DOWN", "Page_Down"),
    ("KEYCODE_INSERT", "Insert"),
    ("KEYCODE_COMMA", "comma"),
    ("KEYCODE_PERIOD", "period"),
    ("KEYCODE_SLASH", "slash"),
    ("KEYCODE_BACKSLASH", "backslash"),
    ("KEYCODE_SEMICOLON", "semicolon"),
    ("KEYCODE_APOSTROPHE", "apostrophe"),
    ("KEYCODE_GRAVE", "grave"),
    ("KEYCODE_MINUS", "minus"),
    ("KEYCODE_EQUALS", "equal"),
    ("KEYCODE_LEFT_BRACKET", "bracketleft"),
    ("KEYCODE_RIGHT_BRACKET", "bracketright"),
    ("KEYCODE_CTRL_LEFT", "Control_L"),
    ("KEYCODE_CTRL_RIGHT", "Control_R"),
    ("KEYCODE_SHIFT_LEFT", "Shift_L"),
    ("KEYCODE_SHIFT_RIGHT", "Shift_R"),
    ("KEYCODE_ALT_LEFT", "Alt_L"),
    ("KEYCODE_ALT_RIGHT", "Alt_R"),
    ("KEYCODE_META_LEFT", "Super_L"),
    ("KEYCODE_META_RIGHT", "Super_R"),
    ("KEYCODE_CAPS_LOCK", "Caps_Lock"),
    ("KEYCODE_MEDIA_PLAY_PAUSE", "AudioPlay"),
    ("KEYCODE_MEDIA_NEXT", "AudioNext"),
    ("KEYCODE_MEDIA_PREVIOUS", "AudioPrev"),
    ("KEYCODE_MEDIA_STOP", "AudioStop"),
    ("KEYCODE_VOLUME_UP", "AudioRaiseVolume"),
    ("KEYCODE_VOLUME_DOWN", "AudioLowerVolume"),
    ("KEYCODE_VOLUME_MUTE", "AudioMute"),
];

fn canonical_name(key: &str) -> &str {
    if let Some(name) = KEY_ALIASES
        .iter()
        .find(|(alias, _)| *alias == key)
        .map(|(_, name)| *name)
    {
        return name;
    }
    match key.strip_prefix("KEYCODE_") {
        Some(name)
            if name.len() == 1
                || (name
                    .strip_prefix('F')
                    .is_some_and(|number| number.parse::<u8>().is_ok())) =>
        {
            name
        }
        _ => key,
    }
}

/// The pressed key as a shortcut, or none while it can't be one yet (modifiers only, or a key
/// that moves through the page): the client keeps listening.
#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn key_from_press(modifiers: u8, key: String) -> Option<KeyCombo> {
    KeyCombo::from_press(modifiers, &key).ok()
}

/// `key`'s caps on `platform`, as msgids.
#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn shortcut_caps(key: KeyCombo, platform: KeyPlatform) -> Vec<String> {
    key.caps(platform)
}

/// `key`'s Android key code name, for the system's list of the app's keys.
#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn android_key_code(key: String) -> Option<String> {
    if let Some((alias, _)) = KEY_ALIASES
        .iter()
        .find(|(alias, name)| *name == key && alias.starts_with("KEYCODE_"))
    {
        return Some(alias.to_string());
    }
    let single = key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric());
    let function = key
        .strip_prefix('F')
        .is_some_and(|number| number.parse::<u8>().is_ok());
    (single || function).then(|| format!("KEYCODE_{}", key.to_uppercase()))
}

fn key_cap(key: &str, platform: KeyPlatform) -> String {
    let mac = platform == KeyPlatform::Mac;
    let named = match key {
        "Left" => "←",
        "Right" => "→",
        "Up" => "↑",
        "Down" => "↓",
        "space" => msgid("Space"),
        "Return" | "KP_Enter" => msgid("Enter"),
        "BackSpace" if mac => "⌫",
        "BackSpace" => msgid("Backspace"),
        "Delete" if mac => "⌦",
        "Delete" => msgid("Delete"),
        "Escape" => msgid("Esc"),
        "Tab" => msgid("Tab"),
        "Home" => msgid("Home"),
        "End" => msgid("End"),
        "Page_Up" => msgid("Page Up"),
        "Page_Down" => msgid("Page Down"),
        "Insert" => msgid("Insert"),
        other => {
            if let Some((symbol, _, _)) = SYMBOLS.iter().find(|(_, name, _)| *name == other) {
                return symbol.to_string();
            }
            return other.to_uppercase();
        }
    };
    named.to_string()
}

/// One action's row, as every client's Controls page shows it.
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShortcutRow {
    pub action: ShortcutAction,
    pub group: ShortcutGroup,
    pub place: ShortcutPlace,
    /// Its title, a msgid.
    pub title: String,
    pub key: Option<KeyCombo>,
    /// `key` as written, for clients that match it themselves.
    pub text: Option<String>,
    pub caps: Vec<String>,
}

/// A shortcut group as Controls heads it, with the section its Reset clears.
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
#[derive(Clone, Debug, Serialize)]
pub struct ShortcutGroupView {
    pub group: ShortcutGroup,
    /// A msgid.
    pub title: String,
    pub section: SettingsSection,
}

/// A digit row's choice: its modifiers' caps (msgids), none for Off.
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
#[derive(Clone, Debug, Serialize)]
pub struct DigitChoice {
    pub keys: DigitKeys,
    pub caps: Vec<String>,
}

#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
#[derive(Clone, Debug, Serialize)]
pub struct DigitRowView {
    pub row: DigitRow,
    /// A msgid.
    pub title: String,
    pub keys: DigitKeys,
    /// `keys`' modifiers; none when Off.
    pub modifiers: Option<u8>,
    pub choices: Vec<DigitChoice>,
}

#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
#[derive(Clone, Debug, Serialize)]
pub struct TrackClickChoice {
    pub click: TrackClick,
    /// A msgid.
    pub title: String,
}

/// What Controls lists, for clients that draw it from one read.
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
#[derive(Clone, Debug, Serialize)]
pub struct ShortcutPage {
    pub rows: Vec<ShortcutRow>,
    pub groups: Vec<ShortcutGroupView>,
    pub digits: Vec<DigitRowView>,
    pub track_clicks: Vec<TrackClickChoice>,
    pub track_activation: TrackClick,
    pub track_middle_click: TrackClick,
}

impl InputSettings {
    pub fn page(&self, platform: KeyPlatform) -> ShortcutPage {
        ShortcutPage {
            rows: self.rows(platform, false),
            groups: ShortcutGroup::ALL
                .into_iter()
                .map(|group| ShortcutGroupView {
                    group,
                    title: group.title().into(),
                    section: group.section(),
                })
                .collect(),
            digits: DigitRow::ALL
                .into_iter()
                .map(|row| {
                    let keys = self.digit_keys(row, platform);
                    DigitRowView {
                        row,
                        title: row.title().into(),
                        keys,
                        modifiers: keys.modifiers(),
                        choices: DigitKeys::ALL
                            .into_iter()
                            .map(|keys| {
                                let mut caps = keys.caps(platform);
                                caps.pop();
                                DigitChoice { keys, caps }
                            })
                            .collect(),
                    }
                })
                .collect(),
            track_clicks: TrackClick::ALL
                .into_iter()
                .map(|click| TrackClickChoice {
                    click,
                    title: click.title().into(),
                })
                .collect(),
            track_activation: self.track_activation,
            track_middle_click: self.track_middle_click,
        }
    }
}

/// A pressed digit key's row and the position it picks, from 1.
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DigitPress {
    pub row: DigitRow,
    pub position: u32,
}

/// What has a key: an action, or a digit row that picks by position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyHolder {
    Action(ShortcutAction),
    Digits(DigitRow),
}

impl KeyHolder {
    /// Its title, a msgid.
    pub fn title(self) -> &'static str {
        match self {
            Self::Action(action) => action.title(),
            Self::Digits(row) => row.title(),
        }
    }
}

impl InputSettings {
    fn map(&self, global: bool) -> &BTreeMap<ShortcutAction, String> {
        if global {
            &self.global_shortcuts
        } else {
            &self.shortcuts
        }
    }

    fn map_mut(&mut self, global: bool) -> &mut BTreeMap<ShortcutAction, String> {
        if global {
            &mut self.global_shortcuts
        } else {
            &mut self.shortcuts
        }
    }

    /// The key `action` has on `platform`: the user's, or its default. Global keys have no
    /// default.
    pub fn key(
        &self,
        action: ShortcutAction,
        platform: KeyPlatform,
        global: bool,
    ) -> Option<KeyCombo> {
        match self.map(global).get(&action) {
            Some(stored) => KeyCombo::parse(stored),
            None if global => None,
            None => action.default_key(platform),
        }
    }

    pub fn rows(&self, platform: KeyPlatform, global: bool) -> Vec<ShortcutRow> {
        ShortcutAction::ALL
            .iter()
            .filter(|action| !global || action.can_be_global())
            .map(|&action| {
                let key = self.key(action, platform, global);
                ShortcutRow {
                    action,
                    group: action.group(),
                    place: action.place(),
                    title: action.title().to_string(),
                    text: key.as_ref().map(ToString::to_string),
                    caps: key
                        .as_ref()
                        .map(|key| key.caps(platform))
                        .unwrap_or_default(),
                    key,
                }
            })
            .collect()
    }

    /// The action `combo` runs on `platform`.
    pub fn action_for(
        &self,
        combo: &KeyCombo,
        platform: KeyPlatform,
        global: bool,
    ) -> Option<ShortcutAction> {
        let modifiers = combo.modifiers_on(platform);
        ShortcutAction::ALL.iter().copied().find(|&action| {
            self.key(action, platform, global)
                .is_some_and(|key| key.key == combo.key && key.modifiers_on(platform) == modifiers)
        })
    }

    /// The modifiers `row`'s digits take on `platform`.
    pub fn digit_keys(&self, row: DigitRow, platform: KeyPlatform) -> DigitKeys {
        self.digits
            .get(&row)
            .copied()
            .unwrap_or_else(|| row.default_keys(platform))
    }

    /// The digit row `combo` is a key of, and the position it picks, from 1.
    pub fn digit_position(
        &self,
        combo: &KeyCombo,
        platform: KeyPlatform,
    ) -> Option<(DigitRow, u32)> {
        let digit = combo
            .key
            .chars()
            .next()
            .filter(|_| combo.key.len() == 1)?
            .to_digit(10)?;
        let modifiers = combo.modifiers_on(platform);
        let row = DigitRow::ALL
            .into_iter()
            .find(|&row| self.digit_keys(row, platform).modifiers() == Some(modifiers))?;
        Some((row, if digit == 0 { 10 } else { digit }))
    }

    /// Gives `row`'s digits `keys`; another row with the same modifiers, or an action with
    /// one of its keys, loses them.
    pub fn set_digits(&mut self, row: DigitRow, keys: DigitKeys, platform: KeyPlatform) {
        if let Some(modifiers) = keys.modifiers() {
            for other in DigitRow::ALL.into_iter().filter(|&other| other != row) {
                if self.digit_keys(other, platform).modifiers() == Some(modifiers) {
                    self.digits.insert(other, DigitKeys::Off);
                }
            }
            for &action in ShortcutAction::ALL {
                if self.key(action, platform, false).is_some_and(|key| {
                    key.modifiers_on(platform) == modifiers
                        && key.key.len() == 1
                        && key.key.chars().all(|c| c.is_ascii_digit())
                }) {
                    self.store(action, false, Some(String::new()));
                    self.settle(action, platform, false);
                }
            }
        }
        if keys == row.default_keys(platform) {
            self.digits.remove(&row);
        } else {
            self.digits.insert(row, keys);
        }
    }

    fn stored(&self, action: ShortcutAction, global: bool) -> Option<String> {
        self.map(global).get(&action).cloned()
    }

    fn store(&mut self, action: ShortcutAction, global: bool, stored: Option<String>) {
        match stored {
            Some(stored) => self.map_mut(global).insert(action, stored),
            None => self.map_mut(global).remove(&action),
        };
    }

    /// What already has `combo` that giving it to `action` would take it from: another
    /// action, or a digit row.
    pub fn holder(
        &self,
        action: ShortcutAction,
        combo: &KeyCombo,
        platform: KeyPlatform,
        global: bool,
    ) -> Option<KeyHolder> {
        if let Some(other) = self
            .action_for(combo, platform, global)
            .filter(|&other| other != action)
        {
            return Some(KeyHolder::Action(other));
        }
        (!global)
            .then(|| self.digit_position(combo, platform))
            .flatten()
            .map(|(row, _)| KeyHolder::Digits(row))
    }

    /// Gives `action` the key `combo` (none removes it). An action or digit row that had the
    /// same key loses it.
    pub fn set_key(
        &mut self,
        action: ShortcutAction,
        combo: Option<&KeyCombo>,
        platform: KeyPlatform,
        global: bool,
    ) {
        match combo.and_then(|combo| self.holder(action, combo, platform, global)) {
            Some(KeyHolder::Action(other)) => {
                self.store(other, global, Some(String::new()));
                self.settle(other, platform, global);
            }
            Some(KeyHolder::Digits(row)) => {
                self.digits.insert(row, DigitKeys::Off);
            }
            None => {}
        }
        self.store(
            action,
            global,
            Some(combo.map(ToString::to_string).unwrap_or_default()),
        );
        self.settle(action, platform, global);
    }

    /// Drops a stored key that equals the default, so a later default change reaches it.
    fn settle(&mut self, action: ShortcutAction, platform: KeyPlatform, global: bool) {
        let default = if global {
            None
        } else {
            action.default_key(platform)
        };
        let stored = self.stored(action, global);
        let same = match (stored.as_deref(), default) {
            (Some(""), None) => true,
            (Some(stored), Some(default)) => KeyCombo::parse(stored).as_ref() == Some(&default),
            _ => false,
        };
        if same {
            self.store(action, global, None);
        }
    }

    pub fn reset_group(&mut self, group: ShortcutGroup) {
        self.shortcuts.retain(|action, _| action.group() != group);
        if group == ShortcutGroup::Navigation {
            self.digits.clear();
        }
    }
}

impl Settings {
    pub(super) fn reset_shortcut_section(&mut self, section: SettingsSection) -> bool {
        let group = match section {
            SettingsSection::ShortcutsPlayback => ShortcutGroup::Playback,
            SettingsSection::ShortcutsQueueAndSelection => ShortcutGroup::QueueAndSelection,
            SettingsSection::ShortcutsNavigation => ShortcutGroup::Navigation,
            SettingsSection::ShortcutsPlaylists => ShortcutGroup::Playlists,
            SettingsSection::ShortcutsView => ShortcutGroup::View,
            SettingsSection::ShortcutsApp => ShortcutGroup::App,
            SettingsSection::GlobalShortcuts => {
                self.input.global_shortcuts.clear();
                return true;
            }
            _ => return false,
        };
        self.input.reset_group(group);
        true
    }
}

#[cfg_attr(feature = "bindings", uniffi::export)]
impl SettingsOwner {
    /// Every action's row for `platform`; `global` lists the keys that work in the background.
    pub fn shortcut_rows(&self, platform: KeyPlatform, global: bool) -> Vec<ShortcutRow> {
        self.file.load().ui.input.rows(platform, global)
    }

    /// What Controls lists for `platform`.
    pub fn shortcut_page(&self, platform: KeyPlatform) -> ShortcutPage {
        self.file.load().ui.input.page(platform)
    }

    /// The action a pressed key runs, if any.
    pub fn shortcut_action(
        &self,
        platform: KeyPlatform,
        modifiers: u8,
        key: String,
    ) -> Option<ShortcutAction> {
        let combo = KeyCombo::new(modifiers, &key);
        self.file
            .load()
            .ui
            .input
            .action_for(&combo, platform, false)
    }

    /// The digit row a pressed key is a key of, and the position it picks, from 1.
    pub fn shortcut_digit(
        &self,
        platform: KeyPlatform,
        modifiers: u8,
        key: String,
    ) -> Option<DigitPress> {
        let combo = KeyCombo::new(modifiers, &key);
        self.file
            .load()
            .ui
            .input
            .digit_position(&combo, platform)
            .map(|(row, position)| DigitPress { row, position })
    }

    pub fn digit_keys(&self, row: DigitRow, platform: KeyPlatform) -> DigitKeys {
        self.file.load().ui.input.digit_keys(row, platform)
    }

    /// Sets `action`'s key; none removes it.
    pub fn set_shortcut(
        &self,
        action: ShortcutAction,
        key: Option<KeyCombo>,
        platform: KeyPlatform,
        global: bool,
    ) -> Result<(), SettingsError> {
        self.update_preferences(move |ui| {
            ui.input.set_key(action, key.as_ref(), platform, global);
            Ok(())
        })
        .map_err(Into::into)
    }

    /// The title (a msgid) of what already has `key` and would lose it to `action`.
    pub fn shortcut_holder(
        &self,
        action: ShortcutAction,
        key: KeyCombo,
        platform: KeyPlatform,
        global: bool,
    ) -> Option<String> {
        self.file
            .load()
            .ui
            .input
            .holder(action, &key, platform, global)
            .map(|holder| holder.title().to_string())
    }

    pub fn set_digit_keys(
        &self,
        row: DigitRow,
        keys: DigitKeys,
        platform: KeyPlatform,
    ) -> Result<(), SettingsError> {
        self.update_preferences(move |ui| {
            ui.input.set_digits(row, keys, platform);
            Ok(())
        })
        .map_err(Into::into)
    }

    pub fn set_track_activation(&self, click: TrackClick) -> Result<(), SettingsError> {
        self.update_preferences(move |ui| {
            ui.input.track_activation = click;
            Ok(())
        })
        .map_err(Into::into)
    }

    pub fn set_track_middle_click(&self, click: TrackClick) -> Result<(), SettingsError> {
        self.update_preferences(move |ui| {
            ui.input.track_middle_click = click;
            Ok(())
        })
        .map_err(Into::into)
    }

    /// Remembers that the desktop's global shortcuts portal has Rufin's actions.
    pub fn set_portal_shortcuts_bound(&self, bound: bool) -> Result<(), SettingsError> {
        self.update_preferences(move |ui| {
            ui.input.portal_shortcuts_bound = bound;
            Ok(())
        })
        .map_err(Into::into)
    }

    pub fn set_type_to_search(&self, enabled: bool) -> Result<(), SettingsError> {
        self.update_preferences(move |ui| {
            ui.type_to_search_enabled = enabled;
            Ok(())
        })
        .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_parses_and_no_two_actions_share_a_default() {
        for platform in [KeyPlatform::Mac, KeyPlatform::Other] {
            let input = InputSettings::default();
            for &action in ShortcutAction::ALL {
                if let Some(key) = action.default_key(platform) {
                    assert_eq!(
                        input.action_for(&key, platform, false),
                        Some(action),
                        "{action:?} on {platform:?}"
                    );
                    assert_eq!(
                        input.digit_position(&key, platform),
                        None,
                        "{action:?} on {platform:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_pressed_symbol_keeps_its_name_and_drops_the_shift_that_typed_it() {
        assert_eq!(
            KeyCombo::new(PRIMARY | SHIFT, "?").to_string(),
            "Primary+question"
        );
        assert_eq!(
            KeyCombo::new(PRIMARY | SHIFT, "question").to_string(),
            "Primary+question"
        );
        assert_eq!(KeyCombo::new(ALT | SHIFT, "B").to_string(), "Alt+Shift+b");
        assert_eq!(
            KeyCombo::new(PRIMARY | SHIFT, "Return").to_string(),
            "Primary+Shift+Return"
        );
        assert_eq!(KeyCombo::new(0, "ArrowRight").key, "Right");
        assert_eq!(KeyCombo::new(PRIMARY, "KEYCODE_K").to_string(), "Primary+k");
        assert_eq!(KeyCombo::new(0, "KEYCODE_DPAD_LEFT").key, "Left");
        assert_eq!(
            android_key_code("Left".into()).as_deref(),
            Some("KEYCODE_DPAD_LEFT")
        );
        assert_eq!(android_key_code("k".into()).as_deref(), Some("KEYCODE_K"));
    }

    #[test]
    fn a_taken_key_moves() {
        let platform = KeyPlatform::Other;
        let mut input = InputSettings::default();
        let find = KeyCombo::parse("Primary+f").unwrap();
        assert_eq!(
            input.holder(ShortcutAction::ToggleAutoDj, &find, platform, false),
            Some(KeyHolder::Action(ShortcutAction::FocusSearch))
        );
        input.set_key(ShortcutAction::ToggleAutoDj, Some(&find), platform, false);
        assert_eq!(
            input.key(ShortcutAction::FocusSearch, platform, false),
            None
        );
        assert_eq!(
            input.action_for(&find, platform, false),
            Some(ShortcutAction::ToggleAutoDj)
        );
    }

    #[test]
    fn plain_keys_that_move_focus_are_refused() {
        assert_eq!(KeyCombo::from_press(0, "Tab"), Err(KeyRefusal::MovesFocus));
        assert_eq!(
            KeyCombo::from_press(SHIFT, "Shift_L"),
            Err(KeyRefusal::Incomplete)
        );
        assert!(KeyCombo::from_press(ALT, "Up").is_ok());
        assert!(KeyCombo::from_press(0, "m").is_ok());
    }
}
