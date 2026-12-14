package app.rufin.rufin.player

import app.rufin.rufin.ui.RufinSlider

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import app.rufin.rufin.shared.library.QueueRepeatMode
import app.rufin.rufin.ui.focusRing
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.rufin.rufin.browse.MediaMenuBackdrop
import app.rufin.rufin.core.translate
import app.rufin.rufin.settings.LocalReduceMotion
import app.rufin.rufin.shared.playback.SleepTimerChoice
import app.rufin.rufin.shared.playback.SleepTimerView
import app.rufin.rufin.shared.rufin_core.SleepTimerRequest
import app.rufin.rufin.shared.rufin_core.SleepTimerText
import app.rufin.rufin.shared.rufin_core.sleepTimerPresets
import app.rufin.rufin.shared.rufin_core.sleepTimerText
import app.rufin.rufin.ui.ChoiceChip
import app.rufin.rufin.ui.RufinIcon
import app.rufin.rufin.ui.SegmentedChoice
import app.rufin.rufin.ui.RufinSheet
import app.rufin.rufin.settings.settingsTextFieldColors
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import kotlinx.coroutines.delay
import kotlin.math.roundToInt
import kotlinx.coroutines.launch
import androidx.compose.animation.togetherWith
import androidx.compose.ui.layout.Layout
import app.rufin.rufin.browse.SelectAction

/** The running timer and its texts, counting a running time down every second. */
@Composable
internal fun rememberSleepTimer(player: PlayerConnection): Pair<SleepTimerView?, SleepTimerText?> {
    val timer by remember(player) { derivedStateOf { player.playback?.controls?.sleepTimer } }
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(timer) {
        now = System.currentTimeMillis()
        while (timer?.endsAtUnixMillis != null) { delay(1_000 - now % 1_000); now = System.currentTimeMillis() }
    }
    return timer to timer?.let { sleepTimerText(it, now) }
}

/** The row atop the player's More sheet: Auto DJ, Mix and Sleep timer. */
@Composable
internal fun PlayerMenuActions(player: PlayerConnection, onMix: () -> Unit, onSleepTimer: () -> Unit, onAutoDjSettings: () -> Unit) {
    val autoDj by remember(player) { derivedStateOf { player.playback?.controls?.autoDjEnabled == true } }
    val (timer, text) = rememberSleepTimer(player)
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp)) {
        Row(Modifier.fillMaxWidth().padding(bottom = 8.dp)) {
            // A room's Auto DJ is its host's.
            PlayerMenuTile("rufin-auto-dj-symbolic", translate("Auto DJ"), Modifier.weight(1f), active = autoDj,
                enabled = player.model.room.room?.hosting != false,
                onClick = player::autoDj, onLongClick = onAutoDjSettings, longClickLabel = translate("Settings"))
            PlayerMenuTile("rufin-mix-symbolic", translate("Mix"), Modifier.weight(1f), onClick = onMix)
            PlayerMenuTile("rufin-sleep-timer-symbolic", text?.short?.ifEmpty { null } ?: translate("Sleep timer"),
                Modifier.weight(1f), active = timer != null, onClick = onSleepTimer)
        }
        HorizontalDivider(Modifier.padding(top = 4.dp, bottom = 8.dp))
    }
}

/** The queue panel's foot: Up next's modes, or Select mode's bar in their place at their height, crossfading as
 *  Select mode comes and goes, so the list above never changes height. */
@Composable
internal fun QueueFoot(player: PlayerConnection, panel: QueuePanelState, modifier: Modifier = Modifier, transport: () -> Float = { 0f },
    onAutoDjSettings: () -> Unit) {
    val time = if (LocalReduceMotion.current) 0 else 180
    androidx.compose.animation.AnimatedContent(panel.selecting, modifier.height(64.dp), transitionSpec = {
        (androidx.compose.animation.fadeIn(tween(time)) togetherWith androidx.compose.animation.fadeOut(tween(time)))
            .using(androidx.compose.animation.SizeTransform(clip = false))
    }, label = "queueFoot") { selecting ->
        if (selecting) QueueSelectBar(player, panel)
        else QueueModes(player, Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp), transport, onAutoDjSettings)
    }
    panel.adding?.let { uris ->
        app.rufin.rufin.browse.PlaylistPickerSheet(player.model, player.model.browse, null, player,
            selectionOf = { app.rufin.rufin.shared.library.MemberSelection.fromUris(uris) }) { panel.adding = null }
    }
}

/** Select mode's bar, the playlist selection's: the picked rows move up or down together, go into a playlist or leave. */
@Composable
private fun QueueSelectBar(player: PlayerConnection, panel: QueuePanelState) {
    val scope = rememberCoroutineScope()
    val total = player.playback?.queue?.total ?: 0UL
    val picked = panel.picked
    val first = picked.minOrNull()
    val last = picked.maxOrNull()
    app.rufin.rufin.browse.SelectBar(Modifier.fillMaxHeight(), vertical = 0.dp) {
        SelectAction("rufin-go-up-symbolic", "Move up", first != null && first > 0UL) {
            val from = first ?: return@SelectAction
            val chosen = picked.sorted()
            scope.launch { player.moveQueue(chosen, from - 1UL) }
            panel.picked = (0 until chosen.size).map { from - 1UL + it.toULong() }.toSet()
        }
        SelectAction("rufin-go-down-symbolic", "Move down", last != null && last + 1UL < total) {
            val to = last ?: return@SelectAction
            val chosen = picked.sorted()
            scope.launch { player.moveQueue(chosen, to + 1UL, after = true) }
            val start = to + 2UL - chosen.size.toULong()
            panel.picked = (0 until chosen.size).map { start + it.toULong() }.toSet()
        }
        SelectAction("rufin-list-add-symbolic", "Add to…", picked.isNotEmpty()) {
            val chosen = picked.sorted()
            scope.launch { panel.adding = queueUris(player, chosen) }
        }
        SelectAction("rufin-list-remove-symbolic", "Remove", picked.isNotEmpty()) {
            player.removeQueue(picked.toList()); panel.picked = emptySet()
        }
    }
}

/** The tracks at the queue's [positions], in their order, read a page at a time. */
private suspend fun queueUris(player: PlayerConnection, positions: List<ULong>): List<String> {
    val wanted = positions.toSet()
    val found = mutableMapOf<ULong, String>()
    for (chunk in positions.map { it / 80UL * 80UL }.distinct()) {
        player.queuePage(chunk)?.rows?.forEach { row -> if (row.position() in wanted) found[row.position()] = row.track().mediaUri }
    }
    return positions.mapNotNull(found::get)
}

/** Up next's modes: Auto DJ, Mix, Sleep timer and Room, sharing the row evenly, each named where its share fits the
 *  name. Shuffle and Repeat stand either side of them by [transport], 0 while a transport beside the queue holds them
 *  and 1 once it does not; then only the modes that are on keep their names. */
@Composable
internal fun QueueModes(player: PlayerConnection, modifier: Modifier = Modifier, transport: () -> Float = { 0f }, onAutoDjSettings: () -> Unit) {
    val controls by remember(player) { derivedStateOf { player.playback?.controls } }
    val (timer, text) = rememberSleepTimer(player)
    var sleepTimer by remember { mutableStateOf(false) }
    var mix by remember { mutableStateOf(false) }
    val repeat = controls?.repeatMode ?: QueueRepeatMode.OFF
    val rooms = player.model.room
    // A station plays alone: it has no order to set.
    val ordered = !player.live
    val autoDj = controls?.autoDjEnabled == true
    val sleeping = timer != null
    val inRoom = rooms.room != null
    Row(modifier, verticalAlignment = Alignment.CenterVertically) {
        QueueModeSide(transport, start = true) {
            QueueMode("rufin-shuffle-symbolic", translate("Shuffle"), null, Modifier.size(44.dp), active = controls?.shuffleEnabled == true,
                enabled = ordered, onClick = player::shuffle)
        }
        Layout(content = {
            QueueMode("rufin-auto-dj-symbolic", translate("Auto DJ"), translate("Auto DJ"), Modifier, fold = { if (autoDj) 0f else transport() },
                // A room's Auto DJ is its host's to turn on and off.
                active = autoDj, enabled = ordered && rooms.room?.hosting != false, onClick = player::autoDj,
                onLongClick = onAutoDjSettings, longClickLabel = translate("Settings"))
            QueueMode("rufin-mix-symbolic", translate("Mix"), translate("Mix"), Modifier, fold = transport, active = false, onClick = { mix = true })
            QueueMode("rufin-sleep-timer-symbolic", translate("Sleep timer"), text?.short?.ifEmpty { null } ?: translate("Sleep timer"),
                Modifier, fold = { if (sleeping) 0f else transport() }, active = sleeping, onClick = { sleepTimer = true })
            QueueMode("rufin-people-symbolic", translate("Room"), translate("Room"), Modifier, fold = { if (inRoom) 0f else transport() },
                active = inRoom, onClick = { rooms.sheet = true })
        }, modifier = Modifier.weight(1f)) { measurables, constraints ->
            // Equal shares, whatever is on.
            val gap = 6.dp.roundToPx()
            val height = 44.dp.roundToPx()
            val width = ((constraints.maxWidth - gap * (measurables.size - 1)) / measurables.size).coerceAtLeast(height)
            val placeables = measurables.map { it.measure(androidx.compose.ui.unit.Constraints.fixed(width, height)) }
            layout(constraints.maxWidth, height) {
                var x = 0
                placeables.forEach { it.place(x, 0); x += width + gap }
            }
        }
        QueueModeSide(transport, start = false) {
            QueueMode(if (repeat == QueueRepeatMode.ONE) "rufin-repeat-one-symbolic" else "rufin-repeat-symbolic",
                translate(when (repeat) { QueueRepeatMode.ONE -> "Repeat one"; QueueRepeatMode.ALL -> "Repeat all"; else -> "Repeat off" }),
                null, Modifier.size(44.dp), active = repeat != QueueRepeatMode.OFF, enabled = ordered, onClick = player::repeat)
        }
    }
    if (sleepTimer) SleepTimerSheet(player) { sleepTimer = false }
    if (mix) app.rufin.rufin.browse.MixSheet(player.model, player.model.browse) { mix = false }
}

/** Shuffle or Repeat beside the bar's named buttons: as wide as [shown] of its button and the gap to them. */
@Composable
private fun QueueModeSide(shown: () -> Float, start: Boolean, content: @Composable () -> Unit) {
    Box(Modifier.graphicsLayer { alpha = shown() }.clipToBounds().layout { measurable, constraints ->
        val placeable = measurable.measure(constraints)
        val width = (placeable.width * shown()).roundToInt()
        layout(width, placeable.height) { placeable.place(if (start) width - placeable.width else 0, 0) }
    }.padding(start = if (start) 0.dp else 6.dp, end = if (start) 6.dp else 0.dp)) { content() }
}

/** A button of the queue's bar: filled like the player's tools, in the accent while its mode is on. [text], where it
 *  has one, names it beside its icon when the button's width fits it, else the icon stands alone; with [fold] the
 *  name fades out. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun QueueMode(icon: String, label: String, text: String?, modifier: Modifier, active: Boolean, enabled: Boolean = true,
    fold: (() -> Float)? = null, onClick: () -> Unit, onLongClick: (() -> Unit)? = null, longClickLabel: String? = null) {
    val time = tween<Color>(if (LocalReduceMotion.current) 0 else 180)
    val container by animateColorAsState(if (active) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainerHigh, time, label = "queueMode")
    val content by animateColorAsState(if (active) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurface, time, label = "queueModeContent")
    Surface(modifier.alpha(if (enabled) 1f else .38f).focusRing(RoundedCornerShape(14.dp)).clip(RoundedCornerShape(14.dp))
        .combinedClickable(enabled = enabled, onClick = onClick, onLongClick = onLongClick, onLongClickLabel = longClickLabel)
        // A folding button may show no name: it keeps one for a screen reader.
        .semantics { selected = active; if (fold != null) contentDescription = label }, color = container, contentColor = content) {
        // The icon and its name stand together in the middle; a name that does not fit leaves the icon alone there.
        Layout(content = {
            RufinIcon(icon, label.takeIf { text == null }, Modifier.size(18.dp), tint = content, glyph = true)
            if (text != null) Text(text, Modifier.graphicsLayer { alpha = 1f - (fold?.invoke() ?: 0f) }
                .then(if (fold == null) Modifier else Modifier.clearAndSetSemantics { }), maxLines = 1, softWrap = false,
                style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
        }) { measurables, constraints ->
            val side = 12.dp.roundToPx()
            val space = 8.dp.roundToPx()
            val iconPlaced = measurables[0].measure(androidx.compose.ui.unit.Constraints())
            val name = measurables.getOrNull(1)?.measure(androidx.compose.ui.unit.Constraints())
                ?.takeIf { side * 2 + iconPlaced.width + space + it.width <= constraints.maxWidth }
            // A fading name gives up its room as it goes, so the icon ends in the middle.
            val shown = 1f - (fold?.invoke() ?: 0f).coerceIn(0f, 1f)
            val used = iconPlaced.width + (name?.let { ((space + it.width) * shown).roundToInt() } ?: 0)
            layout(constraints.maxWidth, constraints.maxHeight) {
                val x = (constraints.maxWidth - used) / 2
                iconPlaced.place(x, (constraints.maxHeight - iconPlaced.height) / 2)
                if (shown > 0f) name?.place(x + iconPlaced.width + space, (constraints.maxHeight - name.height) / 2)
            }
        }
    }
}

/** The sleep timer's own sheet, on the playing track's cover as the More sheet. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SleepTimerSheet(player: PlayerConnection, onDismiss: () -> Unit) {
    val (timer, text) = rememberSleepTimer(player)
    RufinSheet(onDismiss,
        containerColor = Color.Transparent, contentColor = MaterialTheme.colorScheme.onSurface,
        contentWindowInsets = { WindowInsets(0, 0, 0, 0) }, dragHandle = null,
        sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))) {
        MediaMenuBackdrop(player.currentItem?.artworkBinding, player) {
            Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).windowInsetsPadding(WindowInsets.safeDrawing)
                .padding(top = 8.dp, bottom = 16.dp)) {
                BottomSheetDefaults.DragHandle(Modifier.align(Alignment.CenterHorizontally))
                Text(translate("Sleep timer"), Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    style = MaterialTheme.typography.titleLarge)
                SleepTimerPanel(player, timer, text, onDismiss)
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun PlayerMenuTile(icon: String, label: String, modifier: Modifier, active: Boolean = false, enabled: Boolean = true,
    /** A fill for a tile on a plain sheet; the More sheet's stand on its cover unfilled. */
    container: Color = Color.Transparent,
    onClick: () -> Unit, onLongClick: (() -> Unit)? = null, longClickLabel: String? = null) {
    val tint by animateColorAsState(if (active) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
        tween(if (LocalReduceMotion.current) 0 else 180), label = "playerMenuTile")
    Surface(modifier.alpha(if (enabled) 1f else .38f).clip(RoundedCornerShape(16.dp)).combinedClickable(enabled = enabled, onClick = onClick,
        onLongClick = onLongClick, onLongClickLabel = longClickLabel), color = container, contentColor = tint) {
        Column(Modifier.padding(vertical = 10.dp, horizontal = 4.dp), horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(8.dp)) {
            RufinIcon(icon, null, Modifier.size(26.dp), tint = tint)
            Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge,
                fontWeight = if (active) FontWeight.SemiBold else null)
        }
    }
}

/** The running timer, then its kinds: a preset or the slider picks the value, Start starts it. */
@Composable
private fun SleepTimerPanel(player: PlayerConnection, timer: SleepTimerView?, text: SleepTimerText?, onDone: () -> Unit) {
    val presets = remember { sleepTimerPresets() }
    var tracks by remember(timer?.choice is SleepTimerChoice.Tracks) { mutableStateOf(timer?.choice is SleepTimerChoice.Tracks) }
    var finishTrack by remember(timer?.finishTrack) { mutableStateOf(timer?.finishTrack == true) }
    // The running timer's value, or 30 minutes or the end of this track; a preset fills it, Start starts it.
    var custom by remember(tracks) { mutableFloatStateOf(when (val choice = timer?.choice) {
        is SleepTimerChoice.Minutes -> if (tracks) 1f else choice.minutes.toFloat()
        is SleepTimerChoice.Tracks -> if (tracks) choice.tracks.toFloat() else 30f
        null -> if (tracks) 1f else 30f
    }) }
    fun start(choice: SleepTimerChoice) {
        player.sleepTimer(SleepTimerRequest.Start(choice, choice is SleepTimerChoice.Minutes && finishTrack))
        onDone()
    }
    // The sheet's backdrop is its cover under a tint of the surface's own shade: the buttons take the
    // content's, so they stand out from it.
    val shade = MaterialTheme.colorScheme.onSurface
    val most = (if (tracks) presets.mostTracks else presets.mostMinutes).toFloat()
    // The value as it is typed, while its box has the exact entry open.
    var entry by remember { mutableStateOf<String?>(null) }
    Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (timer != null && text != null) {
            Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(text.countdown, fontSize = 44.sp, fontWeight = FontWeight.Light, textAlign = TextAlign.Center)
                if (text.caption.isNotEmpty()) Text(text.caption, style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton({ player.sleepTimer(SleepTimerRequest.Extend) }, Modifier.weight(1f),
                    colors = ButtonDefaults.filledTonalButtonColors(containerColor = shade.copy(alpha = .14f),
                        contentColor = MaterialTheme.colorScheme.onSurface)) { Text(text.extend) }
                TextButton({ player.sleepTimer(SleepTimerRequest.Off); onDone() }, Modifier.weight(1f),
                    colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error)) { Text(translate("Turn off")) }
            }
        }
        SegmentedChoice(listOf(false, true), tracks, { tracks = it }, Modifier.fillMaxWidth()) { kind ->
            Text(translate(if (kind) "Tracks" else "Time"), maxLines = 1)
        }
        val choices = if (tracks) presets.tracks.map { SleepTimerChoice.Tracks(it) to if (it == 1u) translate("End of this track") else it.toString() }
            else presets.minutes.map { SleepTimerChoice.Minutes(it) to translate("{minutes} min").replace("{minutes}", it.toString()) }
        // Four columns; End of this track takes two, as GTK's grid.
        val rows = choices.fold(mutableListOf<MutableList<Pair<SleepTimerChoice, String>>>()) { rows, choice ->
            val units = rows.lastOrNull()?.sumOf { if (it.first == SleepTimerChoice.Tracks(1u)) 2 else 1 } ?: 4
            if (units >= 4) rows.add(mutableListOf(choice)) else rows.last().add(choice)
            rows
        }
        Column(Modifier.padding(top = 4.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            rows.forEach { row -> Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                row.forEach { (choice, label) ->
                    val value = when (choice) { is SleepTimerChoice.Minutes -> choice.minutes; is SleepTimerChoice.Tracks -> choice.tracks }
                    ChoiceChip(custom.roundToInt().toUInt() == value, { custom = value.toFloat() },
                        label = { Text(label, Modifier.fillMaxWidth(), textAlign = TextAlign.Center, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        modifier = Modifier.weight(if (choice == SleepTimerChoice.Tracks(1u)) 2f else 1f).height(40.dp))
                }
            } }
        }
        // The slider, and its value in a box that opens exact entry.
        Row(Modifier.padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            RufinSlider(custom, { custom = it.roundToInt().toFloat() }, Modifier.weight(1f), valueRange = 1f..most)
            Surface({ entry = custom.roundToInt().toString() }, shape = MaterialTheme.shapes.small, color = shade.copy(alpha = .1f)) {
                Text(if (tracks) custom.roundToInt().toString() else translate("{minutes} min").replace("{minutes}", custom.roundToInt().toString()),
                    Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                    style = MaterialTheme.typography.labelLarge.copy(fontFeatureSettings = "tnum"))
            }
        }
        if (!tracks) Row(Modifier.fillMaxWidth().heightIn(min = 56.dp).toggleable(finishTrack, role = Role.Switch) {
            finishTrack = it
            if (timer?.choice is SleepTimerChoice.Minutes) player.sleepTimer(SleepTimerRequest.FinishTrack(it))
        }, verticalAlignment = Alignment.CenterVertically) {
            Text(translate("Finish the last track"), Modifier.weight(1f))
            Switch(finishTrack, null)
        }
        Button({ start(if (tracks) SleepTimerChoice.Tracks(custom.roundToInt().toUInt()) else SleepTimerChoice.Minutes(custom.roundToInt().toUInt())) },
            Modifier.fillMaxWidth().height(48.dp)) { Text(translate("Start")) }
    }
    entry?.let { typing ->
        val typed = typing.toIntOrNull()?.takeIf { it in 1..most.toInt() }
        AlertDialog(onDismissRequest = { entry = null }, title = { Text(translate("Sleep timer")) }, text = {
            OutlinedTextField(typing, { entry = it.filter(Char::isDigit).take(3) }, label = { Text(translate(if (tracks) "Tracks" else "Time")) },
                singleLine = true, colors = settingsTextFieldColors(), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
        }, confirmButton = { TextButton({ typed?.let { custom = it.toFloat() }; entry = null }, enabled = typed != null) { Text(translate("Apply")) } },
            dismissButton = { TextButton({ entry = null }) { Text(translate("Cancel")) } })
    }
}
