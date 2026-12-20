package app.rufin.rufin.app

import android.view.KeyEvent
import android.view.KeyboardShortcutGroup
import android.view.KeyboardShortcutInfo
import app.rufin.rufin.core.translate
import app.rufin.rufin.shared.rufin_core.ShortcutPage
import app.rufin.rufin.shared.rufin_core.ShortcutAction
import app.rufin.rufin.shared.rufin_core.ShortcutPlace
import app.rufin.rufin.shared.rufin_core.androidKeyCode

/** A hardware key press as core names it: Ctrl is Primary, the Meta key Super. */
internal class KeyPress(val modifiers: UByte, val key: String) {
    /** No modifier but Shift: the key types into a field that has the focus. */
    val plain get() = modifiers.toInt() and SHIFT.inv() == 0

    companion object {
        const val PRIMARY = 1
        const val ALT = 4
        const val SHIFT = 8
        const val SUPER = 16

        fun of(event: KeyEvent): KeyPress {
            var modifiers = 0
            if (event.isCtrlPressed) modifiers = modifiers or PRIMARY
            if (event.isAltPressed) modifiers = modifiers or ALT
            if (event.isShiftPressed) modifiers = modifiers or SHIFT
            if (event.isMetaPressed) modifiers = modifiers or SUPER
            // What the key types on this layout, else its code's name; core reads both.
            val typed = event.getUnicodeChar(event.metaState and KeyEvent.META_SHIFT_MASK)
                .takeIf { it > 0 && it != ' '.code && !Character.isISOControl(it) }
            return KeyPress(modifiers.toUByte(), typed?.let { String(Character.toChars(it)) } ?: KeyEvent.keyCodeToString(event.keyCode))
        }

        /** Keys the system and the media session keep: volume and media keys. */
        fun systemKey(event: KeyEvent) = event.keyCode in systemKeys

        /** `KeyEvent.isMediaSessionKey`'s keys (API 31), the volume keys and Back. */
        private val systemKeys = setOf(
            KeyEvent.KEYCODE_MEDIA_PLAY, KeyEvent.KEYCODE_MEDIA_PAUSE, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE,
            KeyEvent.KEYCODE_MUTE, KeyEvent.KEYCODE_HEADSETHOOK, KeyEvent.KEYCODE_MEDIA_STOP,
            KeyEvent.KEYCODE_MEDIA_NEXT, KeyEvent.KEYCODE_MEDIA_PREVIOUS, KeyEvent.KEYCODE_MEDIA_REWIND,
            KeyEvent.KEYCODE_MEDIA_RECORD, KeyEvent.KEYCODE_MEDIA_FAST_FORWARD,
            KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_VOLUME_DOWN, KeyEvent.KEYCODE_VOLUME_MUTE, KeyEvent.KEYCODE_BACK,
        )
    }
}

/** The actions Android has a part for; Controls lists only these. Side panels' keys work where the window
 *  is wide enough to show them. */
internal val androidShortcutActions = setOf(
    ShortcutAction.PLAY_PAUSE, ShortcutAction.NEXT_TRACK, ShortcutAction.PREVIOUS_TRACK, ShortcutAction.SEEK_FORWARD,
    ShortcutAction.SEEK_BACKWARD, ShortcutAction.VOLUME_UP, ShortcutAction.VOLUME_DOWN, ShortcutAction.MUTE,
    ShortcutAction.TOGGLE_SHUFFLE, ShortcutAction.CYCLE_REPEAT, ShortcutAction.TOGGLE_FAVORITE, ShortcutAction.TOGGLE_AUTO_DJ,
    ShortcutAction.CROSSFADE_OFF, ShortcutAction.CROSSFADE_FIXED, ShortcutAction.CROSSFADE_ADAPTIVE, ShortcutAction.CLEAR_QUEUE,
    ShortcutAction.NAVIGATE_SEARCH, ShortcutAction.FOCUS_SEARCH, ShortcutAction.GO_BACK, ShortcutAction.REFRESH_LIBRARY,
    ShortcutAction.NEXT_SOURCE, ShortcutAction.LISTENING_OVERVIEW, ShortcutAction.SHOW_RELEASE_NOTES,
    ShortcutAction.NEW_PLAYLIST, ShortcutAction.NEW_SMART_PLAYLIST, ShortcutAction.NEW_PLAYLIST_FOLDER, ShortcutAction.IMPORT_PLAYLIST,
    ShortcutAction.TOGGLE_LEFT_SIDEBAR, ShortcutAction.TOGGLE_QUEUE, ShortcutAction.TOGGLE_FULLSCREEN_PLAYER,
    ShortcutAction.TOGGLE_PRIVATE_MODE, ShortcutAction.TOGGLE_OFFLINE, ShortcutAction.PREFERENCES, ShortcutAction.TROUBLESHOOTING,
)

internal fun shortcutShown(action: ShortcutAction, place: ShortcutPlace, wide: Boolean) =
    action in androidShortcutActions && (place == ShortcutPlace.EVERYWHERE || place == ShortcutPlace.SIDE_PANELS && wide)

/** What the shell does with a hardware key: its shortcuts, and the list the system shows of them (Meta+/). */
internal interface HardwareKeys {
    /** Runs `press`'s action; `typing` while a text field has the focus. */
    fun press(event: KeyEvent, typing: Boolean): Boolean
    fun groups(): List<KeyboardShortcutGroup>
}

/** The system's list of the app's keys, as Controls sets them. */
internal fun shortcutGroups(page: ShortcutPage, wide: Boolean): List<KeyboardShortcutGroup> {
    return page.groups.mapNotNull { group ->
        val items = page.rows.filter { it.group == group.group && shortcutShown(it.action, it.place, wide) }.mapNotNull { row ->
            val key = row.key ?: return@mapNotNull null
            val code = androidKeyCode(key.key)?.let(KeyEvent::keyCodeFromString)?.takeIf { it != KeyEvent.KEYCODE_UNKNOWN } ?: return@mapNotNull null
            var meta = 0
            val modifiers = key.modifiers.toInt()
            if (modifiers and (KeyPress.PRIMARY or 2) != 0) meta = meta or KeyEvent.META_CTRL_ON
            if (modifiers and KeyPress.ALT != 0) meta = meta or KeyEvent.META_ALT_ON
            if (modifiers and KeyPress.SHIFT != 0) meta = meta or KeyEvent.META_SHIFT_ON
            if (modifiers and KeyPress.SUPER != 0) meta = meta or KeyEvent.META_META_ON
            KeyboardShortcutInfo(translate(row.title), code, meta)
        }
        if (items.isEmpty()) null else KeyboardShortcutGroup(translate(group.title), items)
    }
}
