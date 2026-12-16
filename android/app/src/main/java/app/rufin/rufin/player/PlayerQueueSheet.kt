package app.rufin.rufin.player

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.togetherWith
import androidx.activity.compose.BackHandler
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.font.FontWeight
import app.rufin.rufin.ui.focusRing
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import app.rufin.rufin.ui.CoverShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.unit.sp
import androidx.compose.ui.text.withLink
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.nestedScroll
import app.rufin.rufin.ui.ToolButton
import app.rufin.rufin.ui.clockText
import androidx.compose.ui.zIndex
import app.rufin.rufin.shared.rufin_core.PreparedQueuePage
import app.rufin.rufin.shared.rufin_core.RoomAction
import app.rufin.rufin.shared.rufin_core.Route
import app.rufin.rufin.browse.*
import app.rufin.rufin.shared.library.QueueRow
import app.rufin.rufin.core.trackCountText
import app.rufin.rufin.core.translate
import app.rufin.rufin.browse.BrowseItem
import app.rufin.rufin.browse.BrowseMenuSheet
import app.rufin.rufin.browse.PlaylistPickerSheet
import app.rufin.rufin.browse.PlaylistCreateSheet
import app.rufin.rufin.ui.PlayingIndicator
import app.rufin.rufin.ui.rufinMarquee
import app.rufin.rufin.metadata.MetadataEditorScreen
import app.rufin.rufin.settings.LocalReduceMotion
import app.rufin.rufin.settings.LocalTranslationRevision
import app.rufin.rufin.ui.Artwork
import app.rufin.rufin.ui.RufinIcon
import app.rufin.rufin.ui.rememberArtwork
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/** The queue panel's tabs: Up next, the room's Chat while in one, and the earlier Queues. */
internal enum class QueueTab(val icon: String, val label: String) {
    UP_NEXT("rufin-queue-symbolic", "Up next"),
    CHAT("rufin-chat-bubble-symbolic", "Chat"),
    QUEUES("rufin-history-symbolic", "Queues"),
}

/** What the queue panel shows: its tab and Select mode. Its host keeps it, so the foot a phone's sheet draws over
 *  its end and the tabs a wide player's pane draws in its own row follow the panel. */
@Stable
internal class QueuePanelState {
    var tab by mutableStateOf(QueueTab.UP_NEXT)
    var selecting by mutableStateOf(false)
    /** The picked rows' queue positions. */
    var picked by mutableStateOf(setOf<ULong>())
    /** The picked tracks Add to… puts in a playlist, while its sheet is open. */
    var adding by mutableStateOf<List<String>?>(null)
    /** The foot shows: Up next's modes, or the selection's bar. */
    val footShown get() = tab == QueueTab.UP_NEXT
    fun leaveSelect() { selecting = false; picked = emptySet() }
    /** Another tab leaves Select mode. */
    fun open(next: QueueTab) { if (next != tab) leaveSelect(); tab = next }
}

@Composable
internal fun rememberQueuePanel() = remember { QueuePanelState() }

/** A tab of a pane's row: the queue's own, or one its host shows before them (the player's Lyrics). */
internal class PaneTab(val icon: String, val label: String, val on: Boolean, val badge: Int = 0, val onClick: () -> Unit)

/** The queue's tabs after [lead], the host's own, in one row. Each is its icon and name; where the row is short of
 *  room the tabs not open keep their icon alone. */
@Composable
internal fun QueueTabs(player: PlayerConnection, panel: QueuePanelState, modifier: Modifier = Modifier,
    /** Whether the queue is what the pane shows; a host's own tab may be open instead. */
    active: Boolean = true, lead: List<PaneTab> = emptyList(), onPick: (QueueTab) -> Unit = { panel.open(it) }) {
    val rooms = player.model.room
    val room = rooms.room
    val tabs = lead + QueueTab.entries.filter { it != QueueTab.CHAT || room != null }.map { tab ->
        PaneTab(tab.icon, tab.label, active && panel.tab == tab, if (tab == QueueTab.CHAT) rooms.unread else 0) { onPick(tab) }
    }
    val gap = 4.dp
    SubcomposeLayout(modifier) { constraints ->
        val loose = constraints.copy(minWidth = 0)
        fun measure(compact: Boolean) = subcompose(compact) {
            tabs.forEach { tab -> PaneTabButton(tab, compact && !tab.on) }
        }.map { it.measure(loose) }
        val spacing = gap.roundToPx()
        val named = measure(false)
        val shown = if (named.sumOf { it.width } + spacing * (named.size - 1) <= constraints.maxWidth) named else measure(true)
        val height = shown.maxOfOrNull { it.height } ?: 0
        layout(constraints.maxWidth, height) {
            var x = 0
            shown.forEach { it.place(x, (height - it.height) / 2); x += it.width + spacing }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PaneTabButton(tab: PaneTab, compact: Boolean) {
    val label = translate(tab.label)
    if (compact) TooltipBox(TooltipDefaults.rememberTooltipPositionProvider(TooltipAnchorPosition.Above),
        { PlainTooltip { Text(label) } }, rememberTooltipState()) { PaneTabSurface(tab, label, true) }
    else PaneTabSurface(tab, label, false)
}

@Composable
private fun PaneTabSurface(tab: PaneTab, label: String, compact: Boolean) {
    Surface(tab.onClick, Modifier.height(36.dp).focusRing(RoundedCornerShape(18.dp)).semantics { selected = tab.on },
        shape = RoundedCornerShape(18.dp),
        color = if (tab.on) MaterialTheme.colorScheme.onSurface.copy(alpha = .14f) else androidx.compose.ui.graphics.Color.Transparent,
        contentColor = if (tab.on) MaterialTheme.colorScheme.onSurface else MaterialTheme.colorScheme.onSurfaceVariant) {
        Row(Modifier.padding(horizontal = if (compact) 9.dp else 12.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            BadgedBox({ if (tab.badge > 0 && !tab.on) Badge { Text(tab.badge.toString()) } }) {
                RufinIcon(tab.icon, label.takeIf { compact }, Modifier.size(18.dp), glyph = true)
            }
            if (!compact) Text(label, maxLines = 1, style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
        }
    }
}

/** The queue panel, the same wherever it shows: its tabs; Up next's count and tools over its rows, the room's Chat, or
 *  the earlier Queues; and Up next's foot with its modes, or Select mode's bar. Under the player on phones ([sheet]),
 *  beside the library and in the player on wide screens. */
@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
internal fun PlayerQueue(player: PlayerConnection, modifier: Modifier = Modifier, panel: QueuePanelState = rememberQueuePanel(),
    sheet: Boolean = false,
    /** The panel draws its tabs; a pane with its own row draws them there. */
    tabs: Boolean = true,
    /** The panel draws its foot; the phone's sheet draws it over the sheet's end. */
    foot: Boolean = true,
    /** Room under Up next's last row for the foot drawn over the list's end. */
    footSpace: Dp = 0.dp,
    /** Takes the list's drags before and after it scrolls: the phone's sheet rises and falls with them. */
    listScroll: NestedScrollConnection? = null,
    /** The room's chat was picked: the phone's sheet rises for it. */
    onChat: () -> Unit = {},
    /** Whether the queue is in view. The phone's sheet stays composed while it is closed. */
    shown: Boolean = true,
    onAutoDjSettings: () -> Unit = {},
    onNavigate: (Route, String, String?) -> Unit = { route, title, _ -> player.model.browse.openRoute(route, title) },
) {
    val list = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val haptic = LocalHapticFeedback.current
    val reduceMotion = LocalReduceMotion.current
    val translation = LocalTranslationRevision.current
    val revision by remember(player) { derivedStateOf { player.playback?.queue?.revision } }
    val output by remember(player) { derivedStateOf { player.playback?.controls?.playbackOutput } }
    val currentIndex by remember(player) { derivedStateOf { player.playback?.queue?.currentIndex } }
    // The room this player follows: its name over the queue, who added each song and who can play it.
    val rooms = player.model.room
    val room = rooms.room
    var searchVisible by remember { mutableStateOf(false) }
    // The earlier queues are read as their tab opens: a sheet that closed opens on Up next again.
    LaunchedEffect(shown) { if (!shown && panel.tab == QueueTab.QUEUES) panel.open(QueueTab.UP_NEXT) }
    // Chat leaves with the room.
    LaunchedEffect(room == null) { if (room == null && panel.tab == QueueTab.CHAT) panel.open(QueueTab.UP_NEXT) }
    // Select: rows a tap picks, which then move up or down together, go into a playlist or leave; dragging still works.
    val selecting = panel.selecting
    val picked = panel.picked
    BackHandler(shown && selecting) { panel.leaveSelect() }
    var search by remember { mutableStateOf("") }
    var filter by remember { mutableStateOf("") }
    var pages by remember { mutableStateOf<Map<Int, PreparedQueuePage>>(emptyMap()) }
    var menu by remember { mutableStateOf<Pair<QueueRow, BrowseItem>?>(null) }
    var playlist by remember { mutableStateOf<BrowseItem?>(null) }
    var metadataEditor by remember { mutableStateOf<BrowseItem?>(null) }
    var create by remember { mutableStateOf(false) }
    var clear by remember { mutableStateOf(false) }
    var dragged by remember { mutableStateOf<ULong?>(null) }
    var dragIndex by remember { mutableIntStateOf(0) }
    var dragOrigin by remember { mutableIntStateOf(0) }
    var dragTop by remember { mutableFloatStateOf(0f) }
    var dragHeight by remember { mutableIntStateOf(0) }
    var dragDistance by remember { mutableFloatStateOf(0f) }
    var dragRow by remember { mutableStateOf<QueueRow?>(null) }
    // The dropped row settles into its place by its index: its position, the rows' key, changes with the move.
    var releasedIndex by remember { mutableStateOf<Int?>(null) }
    // From a drop until the moved queue is shown, rows take their new keys without sliding to them.
    var reordered by remember { mutableStateOf(false) }
    val releaseOffset = remember { Animatable(0f) }
    var dragScroll by remember { mutableFloatStateOf(0f) }
    var initialized by remember { mutableStateOf(false) }
    val first = pages[0]
    val count = (first?.total ?: 0UL).coerceAtMost(Int.MAX_VALUE.toULong()).toInt()
    fun originalIndex(index: Int): Int = when {
        dragRow != null && dragIndex > dragOrigin && index in dragOrigin until dragIndex -> index + 1
        dragRow != null && dragIndex < dragOrigin && index in dragIndex + 1..dragOrigin -> index - 1
        else -> index
    }
    fun rowAt(index: Int): QueueRow? {
        if (dragRow != null && index == dragIndex) return dragRow
        val original = originalIndex(index)
        return pages[original / 80 * 80]?.rows?.getOrNull(original % 80)
    }
    fun updateDrag() {
        val middle = dragTop + dragDistance + dragHeight / 2f
        val target = list.layoutInfo.visibleItemsInfo.firstOrNull {
            it.index != dragIndex && middle >= it.offset && middle <= it.offset + it.size
        }
        val targetRow = target?.let { rowAt(it.index) }
        if (target != null && targetRow != null) {
            if (dragIndex == list.firstVisibleItemIndex || target.index == list.firstVisibleItemIndex)
                list.requestScrollToItem(list.firstVisibleItemIndex, list.firstVisibleItemScrollOffset)
            dragIndex = target.index
            haptic.performHapticFeedback(HapticFeedbackType.SegmentFrequentTick)
        }
    }
    fun openMenu(row: QueueRow) {
        player.model.browse.library?.trackItem(row.track())?.let { menu = row to BrowseItem(it, 0UL, null) }
    }
    LaunchedEffect(search) { delay(200); filter = search }
    LaunchedEffect(player, player.bridge, revision, output, filter, dragged == null) {
        if (dragged != null) return@LaunchedEffect
        try {
            val page = player.queuePage(0UL, filter) ?: return@LaunchedEffect
            val replacement = mutableMapOf(0 to page)
            for (chunk in list.layoutInfo.visibleItemsInfo.map { it.index / 80 * 80 }.distinct()) {
                if (chunk == 0 || chunk.toULong() >= page.total) continue
                val loaded = player.queuePage(page.windowOffset + chunk.toULong(), filter) ?: continue
                if (loaded.revision != page.revision) return@LaunchedEffect
                replacement[chunk] = loaded
            }
            pages = replacement
            dragRow = null
            // Two frames: the first lays the rows out under their new keys.
            if (reordered) launch { withFrameNanos { }; withFrameNanos { }; reordered = false }
            if (!initialized && filter.isEmpty()) {
                val index = player.playback?.queue?.currentIndex?.let { (it - minOf(it, page.windowOffset)).coerceAtMost(Int.MAX_VALUE.toULong()).toInt() } ?: 0
                list.scrollToItem(index.coerceIn(0, (page.total.toInt() - 1).coerceAtLeast(0)))
                initialized = true
            } else if (filter.isNotEmpty()) list.scrollToItem(0)
        } catch (cancelled: CancellationException) { throw cancelled }
        catch (error: Exception) { player.reportError(error) }
    }
    LaunchedEffect(first?.revision, filter, dragged == null) {
        snapshotFlow { list.layoutInfo.visibleItemsInfo.map { originalIndex(it.index) / 80 * 80 }.distinct() }.collectLatest { chunks ->
            val base = pages[0] ?: return@collectLatest
            try {
                for (chunk in chunks) if (chunk !in pages && chunk < count) {
                    val page = player.queuePage(base.windowOffset + chunk.toULong(), filter) ?: continue
                    if (page.revision != base.revision) return@collectLatest
                    pages = (pages + (chunk to page)).filterKeys { key -> key == 0 || chunks.any { kotlin.math.abs(key - it) <= 80 } }
                }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (error: Exception) { player.reportError(error) }
        }
    }
    LaunchedEffect(dragged, dragScroll) {
        if (dragged == null || dragScroll == 0f) return@LaunchedEffect
        while (true) { list.scrollBy(dragScroll); updateDrag(); delay(16) }
    }
    fun startDrag(position: ULong, row: QueueRow) {
        val info = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == position.toLong() } ?: return
        dragged = position; dragIndex = info.index; dragOrigin = info.index
        dragTop = info.offset.toFloat(); dragHeight = info.size
        dragDistance = 0f; dragRow = row; releasedIndex = null
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
    }
    fun dragBy(amount: Float) {
        dragDistance += amount
        updateDrag()
        val middle = dragTop + dragDistance + dragHeight / 2f
        val layout = list.layoutInfo
        dragScroll = when {
            middle < layout.viewportStartOffset + dragHeight -> -12f
            middle > layout.viewportEndOffset - dragHeight -> 12f
            else -> 0f
        }
    }
    fun cancelDrag() { dragged = null; dragRow = null; dragScroll = 0f }
    fun finishDrag() {
        val id = dragged
        val after = dragIndex > dragOrigin
        val target = rowAt(dragIndex + if (after) -1 else 1)?.position()
        val top = list.layoutInfo.visibleItemsInfo.firstOrNull { it.key == id?.toLong() }?.offset ?: 0
        val offset = dragTop + dragDistance - top
        val moved = dragOrigin != dragIndex
        dragScroll = 0f
        if (id != null) scope.launch {
            val index = dragIndex
            releaseOffset.snapTo(offset)
            releasedIndex = index
            reordered = moved
            val settling = launch {
                releaseOffset.animateTo(0f, if (reduceMotion) tween(0)
                    else spring(stiffness = Spring.StiffnessMediumLow, visibilityThreshold = 1f))
            }
            try { if (moved) player.moveQueue(listOf(id), target, after) }
            catch (cancelled: CancellationException) { throw cancelled }
            catch (error: Exception) { player.reportError(error) }
            finally { dragged = null }
            settling.join()
            if (releasedIndex == index) releasedIndex = null
        }
    }
    // The playing row, brought into view; a search finds it among the rows it matched.
    fun scrollToCurrent() {
        val current = currentIndex ?: return
        val base = pages[0] ?: return
        val index = if (filter.isEmpty()) (current - minOf(current, base.windowOffset)).coerceAtMost(Int.MAX_VALUE.toULong()).toInt()
            else (0 until count).firstOrNull { rowAt(it)?.position() == current } ?: return
        scope.launch {
            val target = index.coerceIn(0, (count - 1).coerceAtLeast(0))
            if (reduceMotion) list.scrollToItem(target) else list.animateScrollToItem(target)
        }
    }
    // Chat asked for from the Rooms sheet or Actions.
    LaunchedEffect(rooms.chatAsked, room != null) {
        if (rooms.chatAsked && room != null) { panel.open(QueueTab.CHAT); onChat(); rooms.chatAsked = false }
    }
    // Select all picks every row of the queue, the rows not loaded yet included.
    fun selectAll() = scope.launch {
        val all = mutableSetOf<ULong>()
        var offset = 0UL
        try {
            while (true) {
                val page = player.queuePage(offset) ?: break
                if (page.rows.isEmpty()) break
                page.rows.forEach { all += it.position() }
                offset += page.rows.size.toULong()
                if (offset >= page.total) break
            }
        } catch (cancelled: CancellationException) { throw cancelled }
        catch (error: Exception) { player.reportError(error); return@launch }
        panel.picked = all
    }
    Column(modifier) {
    if (tabs) QueueTabs(player, panel, Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = if (sheet) 4.dp else 8.dp),
        onPick = { tab -> panel.open(tab); if (tab == QueueTab.CHAT) onChat() })
    val time = if (reduceMotion) 0 else 180
    AnimatedContent(panel.tab, Modifier.fillMaxWidth().weight(1f), transitionSpec = {
        androidx.compose.animation.fadeIn(tween(time)) togetherWith androidx.compose.animation.fadeOut(tween(time))
    }, label = "queueTab") { tab ->
    when (tab) {
    QueueTab.QUEUES -> QueuesTab(player, sheet, listScroll) { panel.open(QueueTab.UP_NEXT) }
    QueueTab.CHAT -> room?.let { joined ->
        val last = joined.feed.lastOrNull()?.serial ?: 0UL
        LaunchedEffect(last) { if (last > rooms.chatSeen) rooms.chatSeen = last }
        RoomChat(rooms, joined, Modifier.fillMaxSize(), listScroll)
    }
    QueueTab.UP_NEXT -> Column(Modifier.fillMaxSize()) {
        val filled = (player.playback?.queue?.total ?: 0UL) > 0UL
        // Only the host clears a room's queue.
        val clearable = filled && room?.hosting != false
        AnimatedContent(selecting, Modifier.fillMaxWidth().height(60.dp), transitionSpec = {
            androidx.compose.animation.fadeIn(tween(time)) togetherWith androidx.compose.animation.fadeOut(tween(time))
        }, label = "queueSelect") { choosing ->
        Row(Modifier.fillMaxSize().padding(start = if (choosing) 8.dp else 16.dp, end = 12.dp, top = 4.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            if (choosing) {
                ToolButton("rufin-window-close-symbolic", "Done") { panel.leaveSelect() }
                Text(translate("{count} selected").replace("{count}", picked.size.toString()), Modifier.weight(1f).padding(start = 6.dp),
                    maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
                FilledTonalButton({ selectAll() }, Modifier.height(36.dp), enabled = filled,
                    contentPadding = PaddingValues(horizontal = 14.dp), shape = RoundedCornerShape(10.dp),
                    colors = ButtonDefaults.filledTonalButtonColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                        contentColor = MaterialTheme.colorScheme.onSurface)) { Text(translate("Select all")) }
            } else if (searchVisible) {
                // Searching, the field takes the row; Search, still on, leaves it.
                OutlinedTextField(search, { search = it }, Modifier.weight(1f), singleLine = true,
                    placeholder = { Text(translate("Search")) }, shape = RoundedCornerShape(12.dp))
                ToolButton("rufin-search-symbolic", "Search", selected = true) { searchVisible = false; search = "" }
            } else {
                // The count, or the room's name over what you hold of its songs.
                Column(Modifier.weight(1f)) {
                    Text(if (room != null) room.name else remember(player.playback?.queue?.total, translation) {
                        player.playback?.queue?.total?.let(::trackCountText).orEmpty() },
                        maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
                    if (room != null) Text(translate("Match: {have}/{songs}").replace("{have}", room.have.toString())
                        .replace("{songs}", room.songs.toString()), maxLines = 1, overflow = TextOverflow.Ellipsis,
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                // What the listener just played in the room can be taken back while the room still can.
                if (room?.undo == true) ToolButton("rufin-edit-undo-symbolic", "Undo") { rooms.action(RoomAction.Undo) }
                ToolButton("rufin-user-trash-symbolic", "Clear queue", enabled = clearable) { clear = true }
                // More holds Select, Create a playlist from queue and Scroll to current item.
                Box {
                    var more by remember { mutableStateOf(false) }
                    ToolButton("rufin-view-more-symbolic", "More") { more = true }
                    DropdownMenu(more, { more = false }) {
                        DropdownMenuItem({ Text(translate("Select")) }, { more = false; panel.selecting = true }, enabled = filled,
                            leadingIcon = { RufinIcon("rufin-selection-mode-symbolic", null, Modifier.size(20.dp)) })
                        DropdownMenuItem({ Text(translate("Create a playlist from queue")) }, { more = false; create = true }, enabled = filled,
                            leadingIcon = { RufinIcon("rufin-playlists-symbolic", null, Modifier.size(20.dp)) })
                        DropdownMenuItem({ Text(translate("Scroll to current item")) }, { more = false; scrollToCurrent() },
                            enabled = currentIndex != null,
                            leadingIcon = { RufinIcon("rufin-find-location-symbolic", null, Modifier.size(20.dp)) })
                    }
                }
                // Search is last, where it stays, on, while its field takes the row.
                ToolButton("rufin-search-symbolic", "Search") { searchVisible = true }
            }
        }
        }
        LazyColumn(Modifier.fillMaxWidth().weight(1f).then(listScroll?.let { Modifier.nestedScroll(it) } ?: Modifier), state = list,
            contentPadding = PaddingValues(top = 4.dp, bottom = 8.dp + footSpace),
            verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (first == null) item { Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() } }
            else if (count == 0) item { Text(translate("Your queue is empty."), Modifier.padding(24.dp)) }
            items(count, key = { index -> rowAt(index)?.position()?.toLong() ?: "queue:$index" }) { index ->
                val row = rowAt(index)
                if (row == null) Spacer(Modifier.height(60.dp))
                else {
                    val position = remember(row) { row.position() }
                    val metadata = remember(row) { row.track().metadata }
                    // A room's song this library has no copy of: named, and nothing to play.
                    val lacking = remember(row) { row.track().mediaUri.startsWith("rufin-room:") }
                    // A video, or a track with a paired one.
                    val video = remember(row) { metadata.video || row.track().access.videoUri != null }
                    val isReleased = releasedIndex == index
                    val isDragging = dragged == position && !isReleased
                    val placement = if (reduceMotion || isDragging || isReleased || reordered) Modifier
                        else Modifier.animateItem(fadeInSpec = null, fadeOutSpec = null)
                    val dismiss = rememberSwipeToDismissBoxState()
                    val shape = RoundedCornerShape(topStart = if (index == 0) 16.dp else 4.dp,
                        topEnd = if (index == 0) 16.dp else 4.dp, bottomStart = if (index == count - 1) 16.dp else 4.dp,
                        bottomEnd = if (index == count - 1) 16.dp else 4.dp)
                    Box(Modifier.padding(horizontal = 12.dp).then(placement)
                        .zIndex(if (isDragging || isReleased) 1f else 0f).graphicsLayer {
                            translationY = if (isDragging) {
                                val top = list.layoutInfo.visibleItemsInfo.firstOrNull { it.index == index }?.offset ?: 0
                                dragTop + dragDistance - top
                            } else if (isReleased) releaseOffset.value else 0f
                        }) {
                        SwipeToDismissBox(state = dismiss, gesturesEnabled = dragged == null,
                            onDismiss = {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                scope.launch {
                                    dismiss.snapTo(SwipeToDismissBoxValue.Settled)
                                    player.removeQueue(position)
                                }
                            },
                            backgroundContent = {
                                Box(Modifier.fillMaxSize().clip(shape).background(MaterialTheme.colorScheme.errorContainer).padding(horizontal = 20.dp)) {
                                    RufinIcon("rufin-user-trash-symbolic", translate("Remove from Queue"), Modifier.size(24.dp)
                                        .align(if (dismiss.dismissDirection == SwipeToDismissBoxValue.StartToEnd) Alignment.CenterStart else Alignment.CenterEnd),
                                        MaterialTheme.colorScheme.onErrorContainer)
                                }
                            }) {
                            val current = position == currentIndex
                            val playing = current && player.playback?.transport?.desiredPlaying == true
                            val fill = MaterialTheme.colorScheme.surfaceContainer
                            Surface(shape = shape, shadowElevation = if (isDragging) 8.dp else 0.dp,
                                color = if (position in picked) MaterialTheme.colorScheme.secondaryContainer
                                    else if (current) MaterialTheme.colorScheme.onSurface.copy(alpha = .14f).compositeOver(fill) else fill) {
                                Row(Modifier.fillMaxWidth().heightIn(min = 60.dp).semantics { contentDescription = translate("Hold to reorder") }
                                    .pointerInput(row) {
                                        detectDragGesturesAfterLongPress(onDragStart = { startDrag(position, row) },
                                            onDrag = { change, amount -> change.consume(); dragBy(amount.y) }, onDragEnd = {
                                            // A hold that did not move opens the track's menu.
                                            if (dragOrigin == dragIndex && kotlin.math.abs(dragDistance) < 12f) {
                                                cancelDrag(); openMenu(row)
                                            } else finishDrag()
                                        }, onDragCancel = { cancelDrag() })
                                    }.clickable {
                                        if (selecting) panel.picked = if (position in picked) picked - position else picked + position
                                        else player.activateQueue(position)
                                    }.padding(start = 8.dp, end = 12.dp),
                                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                    if (selecting) app.rufin.rufin.browse.SelectionMark(position in picked)
                                    QueueSheetCover(row, player)
                                    // Nothing to hear of it.
                                    Column(Modifier.weight(1f).alpha(if (lacking) .5f else 1f),
                                        verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                            if (playing) PlayingIndicator()
                                            Text(metadata.title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge,
                                                color = if (playing) MaterialTheme.colorScheme.secondary else if (current) MaterialTheme.colorScheme.primary
                                                    else MaterialTheme.colorScheme.onSurface)
                                        }
                                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                            if (video && !lacking) app.rufin.rufin.ui.VideoMark()
                                            Text(if (lacking) translate("Not in your library")
                                                else listOf(metadata.artist, metadata.album).filter(String::isNotBlank).joinToString(" · "),
                                                maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                                        }
                                    }
                                    if (room != null) QueueRoomMarks(rooms, room, position)
                                    if (metadata.durationMillis > 0) Text(clockText(metadata.durationMillis.toULong()),
                                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    // The handle drags at once; a hold anywhere on the row does too.
                                    RufinIcon("rufin-list-drag-handle-symbolic", translate("Drag to reorder"), Modifier.size(20.dp)
                                        .pointerInput(row) {
                                            detectDragGestures(onDragStart = { startDrag(position, row) },
                                                onDrag = { change, amount -> change.consume(); dragBy(amount.y) },
                                                onDragEnd = { finishDrag() }, onDragCancel = { cancelDrag() })
                                        }, MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                            }
                        }
                    }
                }
            }
        }
        // Up next's foot belongs to its page, so a tab switch fades it with the rest.
        if (foot) QueueFoot(player, panel, Modifier.fillMaxWidth(), onAutoDjSettings = onAutoDjSettings)
    }
    }
    }
    }
    if (clear) {
        var includeCurrent by remember { mutableStateOf(false) }
        AlertDialog(onDismissRequest = { clear = false }, title = { Text(translate("Clear queue")) },
            text = { Row(verticalAlignment = Alignment.CenterVertically) {
                Text(translate("Clearing queue also clears the current song"), Modifier.weight(1f)); Switch(includeCurrent, { includeCurrent = it })
            } }, confirmButton = { TextButton({ player.clearQueue(includeCurrent); clear = false }) { Text(translate("Clear")) } },
            dismissButton = { TextButton({ clear = false }) { Text(translate("Cancel")) } })
    }
    if (create) {
        PlaylistCreateSheet(player.model, { create = false }) { name, sourceId, public ->
            player.createQueuePlaylist(name, sourceId, public)
            create = false
        }
    }
    menu?.let { (row, item) ->
        BrowseMenuSheet(player.model, player.model.browse, item, player, { menu = null },
            { playlist = item; menu = null }, { metadataEditor = item; menu = null },
            onRemove = { player.removeQueue(row.position()); menu = null },
            onRemoveFromPlaylist = remember(row) { app.rufin.rufin.browse.queuedPlaylistRemoval(player.model, row) }
                ?.let { (label, remove) -> label to { remove(); menu = null } },
            onNavigate = onNavigate,
            onPlayNow = { shuffled -> player.model.runAction {
                if (shuffled) withContext(Dispatchers.IO) { player.service?.setShuffle(true) }
                player.activateQueue(row.position())
            } })
    }
    playlist?.let { item -> PlaylistPickerSheet(player.model, player.model.browse, item, player) { playlist = null } }
    metadataEditor?.row?.metadataItem?.let { item -> MetadataEditorScreen(player.model, item) { metadataEditor = null } }
}

/** A room's chat: what its members say and what happens in it, the newest last, over a line to say something. */
@Composable
private fun RoomChat(rooms: app.rufin.rufin.room.RoomConnection, room: app.rufin.rufin.shared.rufin_core.RoomView, modifier: Modifier,
    listScroll: NestedScrollConnection?) {
    var text by rememberSaveable { mutableStateOf("") }
    val send = { text.trim().takeIf(String::isNotEmpty)?.let { rooms.action(RoomAction.Say(it)); text = "" } }
    val caption = MaterialTheme.colorScheme.onSurfaceVariant
    // Its field is the panel's last line, over the keyboard while it is open.
    Column(modifier.windowInsetsPadding(WindowInsets.ime)) {
        LazyColumn(Modifier.fillMaxWidth().weight(1f).then(listScroll?.let { Modifier.nestedScroll(it) } ?: Modifier),
            reverseLayout = true, contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.Bottom)) {
            items(room.feed.asReversed(), key = { it.serial.toLong() }) { line ->
                if (line.activity) Text(line.text, Modifier.fillMaxWidth(), textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                    style = MaterialTheme.typography.bodySmall, color = caption)
                else Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, if (line.you) Alignment.End else Alignment.Start)) {
                    if (!line.you) app.rufin.rufin.room.RoomAvatar(rooms, line.name, line.avatar, 28.dp)
                    Column(horizontalAlignment = if (line.you) Alignment.End else Alignment.Start) {
                        // Others' messages under who said them and when; the listener's own under when.
                        val heading = if (line.you) line.time else listOf(line.name, line.time).filter { it.isNotEmpty() }.joinToString(" · ")
                        if (heading.isNotEmpty()) Text(heading, Modifier.padding(horizontal = 12.dp, vertical = 2.dp),
                            style = MaterialTheme.typography.labelMedium, color = caption)
                        if (line.large) Text(line.text, fontSize = 44.sp, lineHeight = 52.sp)
                        else Surface(Modifier.widthIn(max = 300.dp), shape = RoundedCornerShape(18.dp),
                            color = if (line.you) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerHigh) {
                            Text(linked(line.text, MaterialTheme.colorScheme.primary), Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
                                style = MaterialTheme.typography.bodyLarge)
                        }
                    }
                }
            }
        }
        Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TextField(text, { text = it }, Modifier.weight(1f), placeholder = { Text(translate("Message")) }, maxLines = 4,
                shape = RoundedCornerShape(28.dp),
                keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(imeAction = androidx.compose.ui.text.input.ImeAction.Send),
                keyboardActions = androidx.compose.foundation.text.KeyboardActions(onSend = { send() }),
                colors = TextFieldDefaults.colors(focusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
                    unfocusedIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
                    disabledIndicatorColor = androidx.compose.ui.graphics.Color.Transparent,
                    focusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh,
                    unfocusedContainerColor = MaterialTheme.colorScheme.surfaceContainerHigh))
            Button({ send() }, enabled = text.isNotBlank() && rooms.ready) { Text(translate("Send")) }
        }
    }
}

/** A message whose http and https addresses are links that open in the browser; the rest is text. */
private fun linked(text: String, color: androidx.compose.ui.graphics.Color) = androidx.compose.ui.text.buildAnnotatedString {
    var rest = 0
    for (found in Regex("https?://\\S+").findAll(text)) {
        // Punctuation that closes a sentence is not part of the address.
        val address = found.value.trimEnd('.', ',', '!', '?', ';', ':', ')', '\'', '"')
        append(text.substring(rest, found.range.first))
        withLink(androidx.compose.ui.text.LinkAnnotation.Url(address,
            androidx.compose.ui.text.TextLinkStyles(androidx.compose.ui.text.SpanStyle(color = color,
                textDecoration = androidx.compose.ui.text.style.TextDecoration.Underline)))) { append(address) }
        rest = found.range.first + address.length
    }
    append(text.substring(rest))
}

/** A room's marks on a queue row: how many listeners can play the song, where not all can, and who added it. */
@Composable
private fun QueueRoomMarks(rooms: app.rufin.rufin.room.RoomConnection, room: app.rufin.rufin.shared.rufin_core.RoomView, position: ULong) {
    val index = position.coerceAtMost(Int.MAX_VALUE.toULong()).toInt()
    val listeners = room.members.size
    val count = room.counts.getOrNull(index)?.toInt() ?: listeners
    val by = room.addedBy.getOrNull(index).orEmpty()
    if (count < listeners) {
        val label = translate("{count} of {members} can play this").replace("{count}", count.toString()).replace("{members}", listeners.toString())
        Text("$count/$listeners", Modifier.clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .padding(horizontal = 6.dp, vertical = 2.dp).semantics { contentDescription = label },
            style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    if (by.isNotEmpty()) {
        val label = translate("Added by {name}").replace("{name}", by)
        app.rufin.rufin.room.RoomAvatar(rooms, by, room.addedByAvatar.getOrNull(index).orEmpty(), 22.dp,
            Modifier.semantics { contentDescription = label })
    }
}

@Composable
private fun QueueSheetCover(row: QueueRow, player: PlayerConnection) {
    val pixels = with(LocalDensity.current) { 44.dp.roundToPx() }
    val identity = remember(row) { row.track().artworkBinding }
    val artwork = rememberArtwork(identity, player, pixels)
    Artwork(artwork, Modifier.size(44.dp))
}
