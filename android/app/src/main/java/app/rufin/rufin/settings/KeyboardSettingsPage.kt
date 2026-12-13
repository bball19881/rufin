package app.rufin.rufin.settings

import android.view.KeyEvent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.rufin.rufin.app.KeyPress
import app.rufin.rufin.browse.BrowseSwipeAction
import app.rufin.rufin.app.RufinConnection
import app.rufin.rufin.app.shortcutShown
import app.rufin.rufin.core.translate
import app.rufin.rufin.shared.rufin_core.KeyCombo
import app.rufin.rufin.shared.rufin_core.KeyPlatform
import app.rufin.rufin.shared.rufin_core.ShortcutAction
import app.rufin.rufin.shared.rufin_core.ShortcutGroup
import app.rufin.rufin.shared.rufin_core.ShortcutRow
import app.rufin.rufin.shared.rufin_core.TrackClick
import app.rufin.rufin.shared.rufin_core.keyFromPress
import app.rufin.rufin.shared.rufin_core.shortcutCaps
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import app.rufin.rufin.ui.PageLoading
import app.rufin.rufin.ui.RufinIcon

/** What a tap on a track or a middle-click on an item does, drawn as the swipes draw theirs. */
private fun trackClickIcon(click: TrackClick) = when (click) {
    TrackClick.PLAY -> "rufin-media-playback-start-symbolic"
    TrackClick.PLAY_NEXT -> BrowseSwipeAction.PlayNext.icon
    TrackClick.PLAY_LATER -> BrowseSwipeAction.PlayLater.icon
    TrackClick.NOTHING -> "rufin-action-unavailable-symbolic"
}

/** A key as its caps read, joined as Android writes them. */
private fun capsText(caps: List<String>) = caps.joinToString("+") { translate(it) }

/** Controls: what a tap, a swipe and a middle-click on a row do, Type to search, and every key, set by tapping
 *  its row and pressing the keys. `wide` lists the keys of side panels, which wide windows show. */
@Composable
internal fun KeyboardSettingsPage(model: RufinConnection, preferences: PreferencesConnection, wide: Boolean) {
    val committed = model.preferences
    val page = committed?.shortcuts
    if (page == null) { PageLoading(); return }
    // The row listening for its key, while one does.
    var listening by remember { mutableStateOf<ShortcutAction?>(null) }
    DisposableEffect(listening) {
        val action = listening
        model.keyCapture = if (action == null) null else { event ->
            val press = KeyPress.of(event)
            when {
                press.plain && event.keyCode == KeyEvent.KEYCODE_ESCAPE -> listening = null
                press.plain && event.keyCode == KeyEvent.KEYCODE_DEL -> { listening = null; save(model, preferences, action, null) }
                else -> keyFromPress(press.modifiers, press.key)?.let { combo -> listening = null; save(model, preferences, action, combo) }
            }
            true
        }
        onDispose { model.keyCapture = null }
    }
    SettingsPage {
        SettingsGroup(translate("Rows")) {
            // Each row shows its action's icon, a track's as a swipe's does.
            val clicks = page.trackClicks.map { it.click to translate(it.title) }
            val clickPreview: @Composable (TrackClick) -> Unit = { click -> RufinIcon(trackClickIcon(click), null, Modifier.size(24.dp)) }
            PreferenceChoice(translate("Tap a track"), page.trackActivation, clicks, preview = clickPreview) { click ->
                preferences.changePreference { setTrackActivation(click) }
            }
            val swipeActions = BrowseSwipeAction.entries.map { it.name to it.label }
            val preview: @Composable (String) -> Unit = { id -> BrowseSwipeAction.entries.find { it.name == id }?.let { RufinIcon(it.icon, null, Modifier.size(24.dp)) } }
            PreferenceChoice(translate("Swipe right"), preferences.swipeRight.name, swipeActions, preview = preview,
                select = { preferences.selectSwipeAction(false, it) })
            PreferenceChoice(translate("Swipe left"), preferences.swipeLeft.name, swipeActions, preview = preview,
                select = { preferences.selectSwipeAction(true, it) })
            PreferenceChoice(translate("Middle-click an item"), page.trackMiddleClick, clicks, preview = clickPreview) { click ->
                preferences.changePreference { setTrackMiddleClick(click) }
            }
        }
        SettingsGroup(translate("Typing")) {
            SettingsSwitch(translate("Type to search"), committed.typeToSearch) {
                preferences.changePreference { setTypeToSearch(it) }
            }
        }
        page.groups.forEach { group ->
            val rows = page.rows.filter { it.group == group.group && shortcutShown(it.action, it.place, wide) }
            val digits = if (group.group == ShortcutGroup.NAVIGATION) page.digits else emptyList()
            if (rows.isEmpty() && digits.isEmpty()) return@forEach
            SettingsGroup(translate(group.title), reset = group.section) {
                rows.forEach { row ->
                    KeyRow(row, listening == row.action, { listening = if (listening == row.action) null else row.action }) {
                        save(model, preferences, row.action, null)
                    }
                }
                digits.forEach { digit ->
                    PreferenceChoice(translate(digit.title), digit.keys,
                        digit.choices.map { it.keys to if (it.caps.isEmpty()) translate("Off") else capsText(it.caps) }) { keys ->
                        preferences.changePreference { setDigitKeys(digit.row, keys, KeyPlatform.OTHER) }
                    }
                }
            }
        }
    }
}

/** Sets `action`'s key, or removes it; a key another action had moves here, and a toast says from where. */
private fun save(model: RufinConnection, preferences: PreferencesConnection, action: ShortcutAction, combo: KeyCombo?) =
    model.runAction {
        val settings = preferences.settingsOwner ?: return@runAction
        val from = withContext(Dispatchers.IO) {
            val from = combo?.let { settings.shortcutHolder(action, it, KeyPlatform.OTHER, false) }
            settings.setShortcut(action, combo, KeyPlatform.OTHER, false)
            from
        }
        if (combo != null && from != null) model.showFeedback(translate("{key} moved here from “{action}”")
            .replace("{key}", capsText(shortcutCaps(combo, KeyPlatform.OTHER))).replace("{action}", translate(from)))
    }

/** A key's row, as GNOME Settings' shortcut rows: the key as text or Disabled ("Press keys" while it listens), a
 *  clear button that slides in while a key is set, and the edit icon. Tapping it listens for the keys, which it
 *  saves. */
@Composable
private fun KeyRow(row: ShortcutRow, listening: Boolean, listen: () -> Unit, clear: () -> Unit) {
    val set = !listening && row.caps.isNotEmpty()
    SettingsRow(translate(row.title), modifier = Modifier.clickable(onClick = listen), trailing = {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(when {
                listening -> translate("Press keys")
                row.caps.isEmpty() -> translate("Disabled")
                else -> capsText(row.caps)
            }, color = if (listening) MaterialTheme.colorScheme.primary else LocalContentColor.current,
                style = MaterialTheme.typography.bodyMedium)
            AnimatedVisibility(set, enter = expandHorizontally(expandFrom = Alignment.Start) + fadeIn(),
                exit = shrinkHorizontally(shrinkTowards = Alignment.End) + fadeOut()) {
                IconButton(clear) { RufinIcon("rufin-edit-clear-symbolic", translate("Remove Shortcut"), Modifier.size(20.dp)) }
            }
            RufinIcon("rufin-document-edit-symbolic", null, Modifier.padding(start = if (set) 0.dp else 12.dp).size(20.dp))
        }
    })
}
