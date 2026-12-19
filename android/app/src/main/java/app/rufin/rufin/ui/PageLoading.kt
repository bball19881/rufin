package app.rufin.rufin.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import app.rufin.rufin.browse.FieldHeader
import app.rufin.rufin.core.AndroidSortField
import app.rufin.rufin.core.translate
import app.rufin.rufin.settings.LocalReduceMotion
import app.rufin.rufin.shared.rufin_core.DisplaySize
import app.rufin.rufin.shared.library.LibraryField
import kotlinx.coroutines.delay

/** How long a read runs before the shapes standing in for its page show: a quicker page draws once, with its content. */
private const val PLACEHOLDER_DELAY = 120L

/** How a list lays out, for the shapes that hold its rows' places: its grid's cards or its rows, at its size, with
 *  the room its letter index takes, so the rows arrive where their shapes stood. */
internal data class Listing(
    val grid: Boolean = false,
    val size: DisplaySize = DisplaySize.DEFAULT,
    /** Its display size's scale of a cover, a card and a row. */
    val scale: Float = 1f,
    /** The gap between a grid's cards side by side, and between its lines of cards. */
    val gap: Dp = 12.dp,
    val lineGap: Dp = gap + 4.dp,
    /** Where a grid's first line of cards starts. */
    val top: Dp = 12.dp,
    /** The fields its rows show; a grid's cards show one line for each under the title. */
    val fields: List<AndroidSortField> = emptyList(),
    /** Whether the fields' header shows over its rows. */
    val header: Boolean = false,
    /** The width its letter index takes at its end. */
    val rail: Dp = 0.dp,
    /** The list beside a page, whose rows show a cover and the names alone. */
    val pane: Boolean = false,
    /** A screen too small for more than one card a line. */
    val tiny: Boolean = false,
)

/** What a page lists, for the shapes that stand in for it while it reads. */
internal sealed interface PageShape {
    /** Lines of text: a settings page, a report. */
    data object Lines : PageShape
    /** Home's shelves of cards. */
    data object Home : PageShape
    /** A list laid out as [listing] says. */
    data class List(val listing: Listing) : PageShape
    /** Under a detail page's header: its facts when [facts], its buttons, then its list. */
    data class Detail(val facts: Boolean, val listing: Listing) : PageShape
}

/** How a page's content arrives over the shapes that held its place. The shapes show once the read is slow enough to
 *  notice; content that comes before then shows at once. Content that comes after fades in as they fade out, so,
 *  standing where its shapes stood, it fills them in. */
@Stable
internal class Arrival(private val shown: Animatable<Float, *>) {
    /** Whether the shapes have shown during this wait, which the content then fades in over. */
    var appeared by mutableStateOf(false)
        internal set
    private val settled by derivedStateOf { shown.value >= 1f }
    /** Whether the shapes are composed: while the page waits and while they fade out. */
    var waiting by mutableStateOf(false)
        internal set
    val showing get() = waiting || !settled
    /** The content's alpha, for a graphics layer: whole unless it fades in over shapes that showed. */
    fun content(): Float = if (appeared) shown.value else 1f
    /** The shapes' alpha, for a graphics layer. */
    fun placeholders(): Float = if (appeared) 1f - shown.value else 0f
}

/** The arrival of content that comes when [waiting] ends. [immediate] shapes show at once, as a page a swipe brings in
 *  does, where no read has started yet. */
@Composable
internal fun rememberArrival(waiting: Boolean, immediate: Boolean = false): Arrival {
    val reduceMotion = LocalReduceMotion.current
    val shown = remember { Animatable(if (waiting) 0f else 1f) }
    val arrival = remember { Arrival(shown) }
    arrival.waiting = waiting
    LaunchedEffect(waiting) {
        if (waiting) {
            shown.snapTo(0f)
            if (!immediate) { arrival.appeared = false; delay(PLACEHOLDER_DELAY) }
            arrival.appeared = true
        } else if (shown.value < 1f) {
            if (!arrival.appeared || reduceMotion) shown.snapTo(1f) else shown.animateTo(1f, tween(220))
            arrival.appeared = false
        }
    }
    return arrival
}

/** [content] once [waiting] ends, arriving over [placeholder] as [Arrival] says. */
@Composable
internal fun Arriving(waiting: Boolean, modifier: Modifier = Modifier.fillMaxSize(), immediate: Boolean = false,
    placeholder: @Composable (Arrival) -> Unit, content: @Composable () -> Unit,
) {
    val arrival = rememberArrival(waiting, immediate)
    Box(modifier) {
        if (!waiting) Box(Modifier.fillMaxSize().graphicsLayer { alpha = arrival.content() }) { content() }
        if (arrival.showing) placeholder(arrival)
    }
}

/** A page's place while it reads: the shapes of what it will show, shimmering. Alone, they show once the read is slow
 *  enough to notice; in an [Arrival] they show and leave as it says. A list's header, which is known before its rows
 *  are, shows at once, as it will over them. */
@Composable
internal fun PageLoading(modifier: Modifier = Modifier.fillMaxSize(), shape: PageShape = PageShape.Lines, arrival: Arrival? = null) {
    val own = rememberArrival(true)
    val shapes = arrival ?: own
    val listing = (shape as? PageShape.List)?.listing ?: (shape as? PageShape.Detail)?.listing
    val loading = translate("Loading...")
    Column(modifier.semantics { contentDescription = loading }) {
        if (shape is PageShape.Detail) Shapes(Modifier.fillMaxWidth().height(if (shape.facts) 118.dp else 76.dp), shapes) { draw ->
            detailButtons(shape.facts, draw)
        }
        if (listing == null) Shapes(Modifier.fillMaxSize(), shapes) { draw -> placeholders(shape, draw) }
        else Column(Modifier.fillMaxSize().padding(end = listing.rail)) {
            if (listing.header && !listing.grid && !listing.pane && listing.fields.isNotEmpty()) FieldHeader(listing.fields, listing.size)
            val type = MaterialTheme.typography
            val text = Lines(type.bodyLarge.lineHeight, type.bodyMedium.lineHeight, type.bodySmall.lineHeight, type.titleSmall.lineHeight)
            Shapes(Modifier.fillMaxSize(), shapes) { draw -> list(listing, text, draw) }
        }
    }
}

/** The line heights of the text the shapes stand for: a row's title, a field's, a subtitle's and a card's title. */
private data class Lines(val title: TextUnit, val field: TextUnit, val small: TextUnit, val card: TextUnit)

private typealias Draw = (left: Float, top: Float, width: Float, height: Float, radius: Float) -> Unit

/** Shapes drawn by [shapes], in [arrival]'s alpha, under one light that passes over them all, left to right. */
@Composable
private fun Shapes(modifier: Modifier, arrival: Arrival, shapes: DrawScope.(Draw) -> Unit) {
    val reduceMotion = LocalReduceMotion.current
    val sweep = if (reduceMotion || !arrival.appeared) null else rememberInfiniteTransition(label = "placeholderShimmer")
        .animateFloat(0f, 1f, infiniteRepeatable(tween(1300, easing = LinearEasing)), label = "placeholderShimmer")
    val base = MaterialTheme.colorScheme.onSurface.copy(alpha = .08f)
    val light = MaterialTheme.colorScheme.onSurface.copy(alpha = .17f)
    // The layer fades the shapes in after the delay and out as the content arrives; the shimmer only redraws.
    val shown = remember(arrival, reduceMotion) { Animatable(0f) }
    LaunchedEffect(arrival.appeared) {
        if (arrival.appeared) shown.animateTo(1f, tween(if (reduceMotion) 0 else 160))
    }
    Canvas(modifier.graphicsLayer { alpha = minOf(shown.value, arrival.placeholders()) }) {
        val brush = sweep?.value?.let { at -> shimmer(at, base, light) } ?: SolidColor(base)
        shapes { left, top, width, height, radius -> drawRoundRect(brush, Offset(left, top), Size(width, height), CornerRadius(radius)) }
    }
}

private fun DrawScope.shimmer(at: Float, base: Color, light: Color): Brush {
    val centre = (at * 2f - .5f) * size.width
    return Brush.horizontalGradient(0f to base, .5f to light, 1f to base, startX = centre - size.width / 2f, endX = centre + size.width / 2f)
}

private val WIDTHS = floatArrayOf(.62f, .46f, .7f, .4f, .56f, .5f)

/** A text line's bar: [line] px tall, drawn as much of it as its letters take, at [top]. */
private fun DrawScope.bar(left: Float, top: Float, width: Float, line: Float, draw: Draw) {
    val height = line * .6f
    draw(left, top + (line - height) / 2f, width, height, height / 2f)
}

/** Calls [draw] with each of [shape]'s shapes that fits: left, top, width, height and corner radius. */
private fun DrawScope.placeholders(shape: PageShape, draw: Draw) {
    val edge = 16.dp.toPx()
    val bar = 12.dp.toPx()
    val thin = 10.dp.toPx()
    val round = 6.dp.toPx()
    val cover = 8.dp.toPx()
    val room = size.width - edge * 2
    when (shape) {
        PageShape.Lines -> {
            val step = 56.dp.toPx()
            var top = 12.dp.toPx()
            var index = 0
            while (top + step <= size.height) {
                draw(edge, top + 12.dp.toPx(), room * WIDTHS[index % WIDTHS.size], bar, round)
                draw(edge, top + 32.dp.toPx(), room * WIDTHS[(index + 3) % WIDTHS.size] * .8f, thin, round)
                top += step
                index++
            }
        }
        PageShape.Home -> {
            val side = 128.dp.toPx()
            val gap = 12.dp.toPx()
            val columns = ((size.width - edge) / (side + gap)).toInt() + 1
            var top = 72.dp.toPx()
            repeat(2) {
                if (top + side > size.height) return@repeat
                draw(edge, top, 148.dp.toPx(), 16.dp.toPx(), round)
                top += 34.dp.toPx()
                repeat(columns) { column ->
                    val x = edge + column * (side + gap)
                    draw(x, top, side, side, cover)
                    draw(x, top + side + 10.dp.toPx(), side * .8f, bar, round)
                    draw(x, top + side + 30.dp.toPx(), side * .5f, thin, round)
                }
                top += side + 56.dp.toPx()
            }
            val step = 64.dp.toPx()
            val row = 48.dp.toPx()
            var index = 0
            while (top + row <= size.height) {
                val text = edge + row + 14.dp.toPx()
                draw(edge, top + (step - row) / 2f, row, row, cover)
                draw(text, top + 18.dp.toPx(), (room - row) * WIDTHS[index % WIDTHS.size], bar, round)
                draw(text, top + 38.dp.toPx(), (room - row) * WIDTHS[(index + 2) % WIDTHS.size] * .7f, thin, round)
                top += step
                index++
            }
        }
        is PageShape.List, is PageShape.Detail -> Unit
    }
}

/** A detail page's facts and buttons, where its header shows them. */
private fun DrawScope.detailButtons(facts: Boolean, draw: Draw) {
    val edge = 16.dp.toPx()
    if (facts) {
        val pill = 13.dp.toPx()
        draw(edge, 14.dp.toPx(), 52.dp.toPx(), 26.dp.toPx(), pill)
        draw(edge + 58.dp.toPx(), 14.dp.toPx(), 78.dp.toPx(), 26.dp.toPx(), pill)
    }
    val top = if (facts) 54.dp.toPx() else 12.dp.toPx()
    val tall = 44.dp.toPx()
    draw(edge, top, 116.dp.toPx(), tall, tall / 2f)
    draw(edge + 124.dp.toPx(), top, 100.dp.toPx(), tall, tall / 2f)
    draw(edge + 232.dp.toPx(), top, tall, tall, tall / 2f)
}

/** [listing]'s cards or rows, each where the list places its own: the same padding, columns, sizes and gaps. */
private fun DrawScope.list(listing: Listing, text: Lines, draw: Draw) {
    val title = text.title.toPx()
    val field = text.field.toPx()
    val small = text.small.toPx()
    val radius = 8.dp.toPx()
    when {
        listing.grid -> {
            // A grid's cells as an adaptive grid splits its width, inside its 16 dp edges.
            val gap = listing.gap.toPx()
            val room = size.width - 32.dp.toPx()
            val least = 128.dp.toPx() * listing.scale
            val columns = if (listing.tiny) 1 else ((room + gap) / (least + gap)).toInt().coerceAtLeast(1)
            val side = (room - gap * (columns - 1)) / columns
            val card = text.card.toPx()
            val lines = listing.fields.size
            val step = side + 6.dp.toPx() + card + small * lines + listing.lineGap.toPx()
            var top = listing.top.toPx()
            var index = 0
            while (top < size.height) {
                repeat(columns) { column ->
                    val x = 16.dp.toPx() + column * (side + gap)
                    draw(x, top, side, side, radius)
                    bar(x, top + side + 6.dp.toPx(), side * WIDTHS[(index + column) % WIDTHS.size], card, draw)
                    repeat(lines) { line ->
                        bar(x, top + side + 6.dp.toPx() + card + small * line, side * WIDTHS[(index + column + line + 3) % WIDTHS.size] * .7f, small, draw)
                    }
                }
                top += step
                index++
            }
        }
        listing.pane -> {
            // The list beside a page: 52 dp rows, a 40 dp cover 16 dp in.
            val step = 52.dp.toPx()
            val side = 40.dp.toPx()
            val left = 16.dp.toPx()
            val names = left + side + 12.dp.toPx()
            val room = size.width - names - 16.dp.toPx()
            var top = 0f
            var index = 0
            while (top < size.height) {
                draw(left, top + (step - side) / 2f, side, side, radius)
                val lines = top + (step - field - small) / 2f
                bar(names, lines, room * WIDTHS[index % WIDTHS.size], field, draw)
                bar(names, lines + field, room * WIDTHS[(index + 2) % WIDTHS.size] * .6f, small, draw)
                top += step
                index++
            }
        }
        listing.fields.isNotEmpty() -> fieldRows(listing, field, small, radius, draw)
        else -> {
            // A row of a list without fields: its cover, its title and its subtitle.
            val side = 50.dp.toPx() * listing.scale
            val padding = 6.dp.toPx() * listing.scale
            val step = maxOf(64.dp.toPx() * listing.scale, 48.dp.toPx(), side + padding * 2, title + small + 2.dp.toPx() + padding * 2)
            val left = 16.dp.toPx()
            val names = left + side + 12.dp.toPx()
            val room = size.width - names - 8.dp.toPx()
            var top = 0f
            var index = 0
            while (top < size.height) {
                draw(left, top + (step - side) / 2f, side, side, radius)
                val lines = top + (step - title - small - 2.dp.toPx()) / 2f
                bar(names, lines, room * WIDTHS[index % WIDTHS.size], title, draw)
                bar(names, lines + title + 2.dp.toPx(), room * WIDTHS[(index + 2) % WIDTHS.size] * .7f, small, draw)
                top += step
                index++
            }
        }
    }
}

/** Rows of fields in the columns a field row gives them: a fixed width for the short ones, the rest shared. */
private fun DrawScope.fieldRows(listing: Listing, field: Float, small: Float, radius: Float, draw: Draw) {
    val fields = listing.fields.map { it.id }
    val merged = LibraryField.TITLE_MERGED in fields
    val image = 48.dp.toPx() * listing.scale
    val step = maxOf((if (merged) 64.dp else 56.dp).toPx() * listing.scale, 48.dp.toPx()) * fontScale.coerceAtLeast(1f)
    val start = 8.dp.toPx()
    val gap = 8.dp.toPx()
    fun fixed(id: LibraryField): Float? = when (id) {
        LibraryField.ROW_INDEX -> 34.dp.toPx()
        LibraryField.DURATION -> 44.dp.toPx()
        LibraryField.YEAR -> 40.dp.toPx()
        LibraryField.IMAGE -> image
        LibraryField.TOOLS, LibraryField.FAVORITE -> 36.dp.toPx()
        else -> null
    }
    fun weight(id: LibraryField) = if (id == LibraryField.TITLE || id == LibraryField.TITLE_MERGED) 1f else .65f
    val shared = size.width - start - 4.dp.toPx() - gap * (fields.size - 1) - fields.sumOf { (fixed(it) ?: 0f).toDouble() }.toFloat()
    val weights = fields.filter { fixed(it) == null }.sumOf { weight(it).toDouble() }.toFloat().coerceAtLeast(1f)
    var top = 0f
    var index = 0
    while (top < size.height) {
        var x = start
        fields.forEachIndexed { column, id ->
            val width = fixed(id) ?: (shared * weight(id) / weights)
            val varied = WIDTHS[(index + column) % WIDTHS.size]
            when (id) {
                LibraryField.IMAGE -> draw(x, top + (step - image) / 2f, image, image, radius)
                LibraryField.TITLE_MERGED -> {
                    draw(x, top + (step - image) / 2f, image, image, radius)
                    val text = x + image + gap
                    val room = width - image - gap
                    val lines = top + (step - field - small) / 2f
                    bar(text, lines, room * varied, field, draw)
                    bar(text, lines + field, room * WIDTHS[(index + column + 2) % WIDTHS.size] * .6f, small, draw)
                }
                LibraryField.TITLE -> bar(x, top + (step - field) / 2f, width * varied, field, draw)
                LibraryField.ROW_INDEX -> bar(x + width / 2f - 7.dp.toPx(), top + (step - small) / 2f, 14.dp.toPx(), small, draw)
                LibraryField.TOOLS, LibraryField.FAVORITE -> Unit
                LibraryField.DURATION, LibraryField.YEAR -> bar(x, top + (step - small) / 2f, width * .75f, small, draw)
                else -> bar(x, top + (step - small) / 2f, width * varied, small, draw)
            }
            x += width + gap
        }
        top += step
        index++
    }
}
