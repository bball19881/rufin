package app.rufin.rufin.player

import android.app.Activity
import android.app.PictureInPictureParams
import android.content.Context
import android.content.ContextWrapper
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.BitmapFactory
import android.graphics.Rect
import android.graphics.SurfaceTexture
import android.media.AudioManager
import android.os.Build
import android.os.SystemClock
import android.util.Rational
import android.view.Surface
import android.view.TextureView
import android.view.ViewGroup
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.Image
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.material3.SheetValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.foundation.layout.offset
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.graphics.toAndroidRect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.roundToIntRect
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.rufin.rufin.NativeHost
import app.rufin.rufin.core.translate
import app.rufin.rufin.settings.LocalReduceMotion
import app.rufin.rufin.settings.SettingsSwitch
import app.rufin.rufin.settings.SettingsGroup
import app.rufin.rufin.settings.SettingsLeads
import app.rufin.rufin.settings.SettingsPage
import app.rufin.rufin.settings.SettingsRow
import app.rufin.rufin.shared.playback.PlaybackOutput
import app.rufin.rufin.shared.playback.MediaTrack
import app.rufin.rufin.shared.playback.PictureSize
import app.rufin.rufin.shared.library.QueueRepeatMode
import app.rufin.rufin.shared.rufin_core.chapterTitle
import app.rufin.rufin.shared.rufin_core.videoCaption
import app.rufin.rufin.shared.playback.TransportStatus
import app.rufin.rufin.ui.Cover
import app.rufin.rufin.ui.Artwork
import app.rufin.rufin.ui.RufinIcon
import app.rufin.rufin.ui.RufinSheet
import app.rufin.rufin.ui.clockText
import java.lang.ref.WeakReference
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** Where a video's picture plays. With several on screen the last of these plays it. */
internal enum class PicturePlace { MINI, PLAYER, FULLSCREEN }

/**
 * The surface a video's picture draws into, for as long as the process lives. One view shows
 * it at a time: a view that comes while another shows it takes it over once that one is gone.
 * A view takes the surface as its own becomes available, before it has drawn its own: its
 * layer shows only the first surface it drew.
 */
private object PictureSurface {
    private var texture: SurfaceTexture? = null
    private var surface: Surface? = null
    /** The view that shows the surface, and the view that waits for it. Neither is kept alive from here. */
    private var holder = WeakReference<TextureView>(null)
    private var next = WeakReference<TextureView>(null)
    private val again = Runnable { NativeHost.redrawPicture() }
    /**
     * The frame the view that shows the surface has now. A view that comes to take the surface
     * over shows it until it has drawn a frame of its own, so the picture does not blink.
     */
    fun frame(): ImageBitmap? = holder.get()?.takeIf { it.isAvailable }?.bitmap?.asImageBitmap()
    /** A view shows the picture now: one that comes takes it over, and starts from no cover. */
    val shown get() = holder.get()?.isAvailable == true

    /**
     * A paused picture draws no frame of its own. The surface takes a view's size with the view's
     * next frame and hands it on with the buffer after that, so the picture is drawn until it has it.
     */
    private fun redraw(view: TextureView) {
        view.removeCallbacks(again)
        NativeHost.redrawPicture()
        for (later in 1..3) view.postDelayed(again, later * 100L)
    }

    private fun take(view: TextureView) {
        val kept = texture
        if (kept == null) view.surfaceTexture?.let { texture = it; surface = Surface(it).also(NativeHost::setPictureSurface) }
        else if (view.surfaceTexture !== kept) view.setSurfaceTexture(kept)
        holder = WeakReference(view)
        redraw(view)
    }

    /** Gives a view that waited a new layer, by taking it out of its parent and putting it back: it takes the surface as that layer's own becomes available. */
    private fun renew(view: TextureView) {
        val parent = view.parent as? ViewGroup ?: return
        val at = parent.indexOfChild(view)
        parent.removeView(view)
        parent.addView(view, at)
    }

    /** [drawn] hears of the first frame the view draws once the surface is its own. */
    fun show(view: TextureView, drawn: () -> Unit) {
        view.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
            override fun onSurfaceTextureAvailable(offered: SurfaceTexture, width: Int, height: Int) {
                if (holder.get() == null) take(view) else next = WeakReference(view)
            }
            override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) {
                if (holder.get() === view) redraw(view)
            }
            override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
                if (next.get() === view) next.clear()
                // A view that never showed the surface lets its own go.
                if (holder.get() !== view) return true
                holder.clear()
                val waiting = next.get()
                next.clear()
                // Not from inside this view's own leaving.
                waiting?.post { if (holder.get() == null) renew(waiting) }
                // The picture's surface outlives the view.
                return false
            }
            override fun onSurfaceTextureUpdated(texture: SurfaceTexture) {
                if (holder.get() === view) drawn()
            }
        }
    }
}

/** Whether leaving the app during a video keeps its picture in a window, and what changes that. */
internal class PictureInPictureSetting(val on: Boolean, val change: (Boolean) -> Unit)
internal val LocalPictureInPictureSetting = staticCompositionLocalOf { PictureInPictureSetting(true) {} }

/** The setting's row, as the Playback page and the player's settings show it. */
@Composable
internal fun PictureInPictureSwitch() {
    val setting = LocalPictureInPictureSetting.current
    SettingsSwitch(translate("Picture-in-picture"), setting.on,
        summary = translate("Leaving the app during a video keeps its picture in a small window"), change = setting.change)
}

/** What leaving the app does with the video that plays: its shape, for a picture-in-picture window. */
internal object PictureInPicture {
    /** A picture plays on screen: leaving the app moves it into a window of its own. */
    var playing = false
    /** The activity is the picture-in-picture window: it shows the picture alone. */
    var shown by mutableStateOf(false)
    /** Where the picture is in the app's window, which its move into its own window starts from. */
    var bounds by mutableStateOf<Rect?>(null)
}

/** The places that show the picture of what plays, and the view over the whole screen. */
internal class VideoPictures {
    // Each view that shows pictures, by its place: one that takes another's place over enters
    // before the other has left.
    private var places by mutableStateOf(emptyList<PicturePlace>())
    /** The picture has the whole screen. */
    var fullscreen by mutableStateOf(false)
    /** The player is over the mini player, which then plays no picture. */
    var covered by mutableStateOf(false)
    /** The place that plays the picture. */
    val place by derivedStateOf { places.maxOrNull() }

    fun enter(place: PicturePlace) { places = places + place }
    fun leave(place: PicturePlace) { places = places - place }
}

/**
 * Tells the player whether the app shows itself, on screen or as its picture-in-picture window:
 * a video's picture is decoded while it does. Which view draws the picture, and whether one
 * does at the moment, changes nothing of that: a list that scrolls restarts no stream.
 */
@Composable
internal fun PictureShownState(player: PlayerConnection) {
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle, player.bridge) {
        val bridge = player.bridge ?: return@DisposableEffect onDispose {}
        // A picture-in-picture window is started and not resumed.
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_START) bridge.setPictureShown(true)
            else if (event == Lifecycle.Event.ON_STOP) bridge.setPictureShown(false)
        }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer) }
    }
}

/**
 * The size of the picture this place plays now; null while another place plays it and until it
 * has a size.
 */
@Composable
internal fun rememberPicture(player: PlayerConnection, place: PicturePlace, visible: Boolean = true): PictureSize? {
    val pictures = player.pictures
    DisposableEffect(pictures, place, visible) {
        if (!visible) return@DisposableEffect onDispose {}
        pictures.enter(place)
        onDispose { pictures.leave(place) }
    }
    return player.picture.takeIf { pictures.place == place }
}

/** What stands where a track's cover stands: its video's picture in a shape, or a cover. */
internal sealed interface CoverSlot {
    data class Picture(val shape: Float) : CoverSlot
    data class Art(val cover: Cover) : CoverSlot
}

/** A cover slot's content, and the cover it showed last: a picture that comes stands on it until it has drawn. */
internal class CoverShown(val slot: CoverSlot, val before: Cover?)

/**
 * What a cover slot shows of what plays. A video that starts keeps what the slot showed
 * before, the cover or the picture of the track before it, until its own picture arrives: its
 * cover is not shown in between, unless [keep] is off, as for a track whose cover a swipe brought
 * in. A video that plays, is paused or failed without a picture shows its cover, as a track does.
 */
@Composable
internal fun rememberCoverSlot(player: PlayerConnection, picture: PictureSize?, cover: Cover, keep: Boolean = true): CoverShown {
    val id = player.currentId
    // Derived: this returns into its caller's scope, which a read of the whole playback update would recompose with
    // each position.
    val state by remember(player) { derivedStateOf { player.playback?.transport?.state } }
    // What the slot showed once this track or the one before it had settled, and for which.
    var settled by remember { mutableStateOf<Pair<Any?, CoverSlot>?>(null) }
    var before by remember { mutableStateOf<Cover?>(null) }
    // A video that follows another without a stop plays before its picture is known.
    val changed = remember(id) { SystemClock.elapsedRealtime() }
    var late by remember(id) { mutableStateOf(false) }
    LaunchedEffect(id) { delay(START_GRACE); late = true }
    val starting = keep && picture == null && player.videoToggle == true && settled?.first != id && settled != null &&
        (state == TransportStatus.RESOLVING || state == TransportStatus.BUFFERING ||
            state == TransportStatus.PLAYING && !late && SystemClock.elapsedRealtime() - changed < START_GRACE)
    val slot = when {
        picture != null -> CoverSlot.Picture(picture.width.toFloat() / picture.height.toFloat())
        starting -> settled?.second ?: CoverSlot.Art(cover)
        else -> CoverSlot.Art(cover)
    }
    SideEffect {
        if (!starting) settled = id to slot
        if (slot is CoverSlot.Art) before = slot.cover
    }
    return CoverShown(slot, before)
}

/** How long a video that plays on from the one before may take to show its picture before its cover shows. */
private const val START_GRACE = 1_500L

/** Tells the activity which picture plays on screen, so leaving the app keeps it in a window. */
@Composable
internal fun PictureInPictureState(player: PlayerConnection) {
    val wanted = LocalPictureInPictureSetting.current.on
    val playing = player.picture.takeIf { wanted && player.pictures.place != null && player.playback?.transport?.desiredPlaying == true }
    val activity = LocalContext.current.activity()
    val bounds = PictureInPicture.bounds
    // The window closes once what plays has no picture to show, and playback goes on behind the app as when it
    // is left without one. Between two videos the next one's picture is only awaited.
    val state = player.playback?.transport?.state
    val ended = PictureInPicture.shown && (player.videoToggle != true || state == null || state == TransportStatus.STOPPED)
    LaunchedEffect(ended, activity) {
        if (!ended || activity == null) return@LaunchedEffect
        delay(500)
        activity.moveTaskToBack(true)
    }
    DisposableEffect(playing, bounds) {
        PictureInPicture.playing = playing != null
        if (activity != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
            activity.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) {
            val window = PictureInPictureParams.Builder().setSourceRectHint(bounds)
            // The system takes shapes between 2.39:1 and 1:2.39.
            playing?.let {
                val shape = (it.width.toFloat() / it.height.toFloat()).coerceIn(1f / 2.39f, 2.39f)
                window.setAspectRatio(Rational((shape * 1000).toInt(), 1000))
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) window.setAutoEnterEnabled(playing != null)
            activity.setPictureInPictureParams(window.build())
        }
        onDispose { PictureInPicture.playing = false }
    }
}

/** The picture of what plays. Its caller gives it the picture's shape. */
@Composable
internal fun VideoPicture(modifier: Modifier = Modifier,
    /** The cover that stood here before the picture: it stays, over the picture, until the picture's first frame is drawn. */
    before: Cover? = null, onDrawn: () -> Unit = {},
    /** The picture's size once it shows, where the box is the cover's until then: the picture is drawn at it from the start. */
    full: DpSize? = null) {
    var drawn by remember { mutableStateOf(false) }
    // The frame of the view the picture comes from.
    var still by remember { mutableStateOf<ImageBitmap?>(null) }
    Box(modifier.onGloballyPositioned { PictureInPicture.bounds = it.boundsInWindow().roundToIntRect().toAndroidRect() }) {
        AndroidView({ context ->
            still = PictureSurface.frame()
            TextureView(context).also { PictureSurface.show(it) { drawn = true; still = null; onDrawn() } }
        },
            if (full == null) Modifier.fillMaxSize() else Modifier.wrapContentSize(unbounded = true).requiredSize(full))
        // Until the picture draws: the frame it comes from, or the cover before it.
        if (!drawn) still?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.FillBounds) }
            ?: before?.let { Artwork(it, Modifier.fillMaxSize(), shape = null) }
    }
}

/**
 * The cover a new picture's box keeps, in the cover's own shape, until the picture has drawn
 * its first frame, and what hears of that frame. A picture that draws none is not waited for.
 */
@Composable
internal fun rememberCoverUntilDrawn(before: Cover?): Pair<Cover?, () -> Unit> {
    // A picture taken over from another view is no new picture: its frame comes with it.
    var drawn by remember { mutableStateOf(PictureSurface.shown) }
    LaunchedEffect(Unit) { delay(1_000); drawn = true }
    return before.takeIf { !drawn } to { drawn = true }
}

internal tailrec fun Context.activity(): Activity? = this as? Activity ?: (this as? ContextWrapper)?.baseContext?.activity()

/** How long the title and controls stay once the screen is left alone. */
private const val CONTROLS_REST = 3000L

/** Which of the fullscreen video's sheets is open. */
private enum class VideoSheet { TRACKS, SETTINGS, CHAPTERS, QUEUE }

/**
 * A video's picture over the whole screen: the title, the position and the transport show on a
 * tap and leave after a rest. A double tap at a side seeks ten seconds, and a drag up or down at
 * the left sets the screen's brightness and at the right the volume. [onMore] opens the track's menu.
 */
@Composable
internal fun VideoFullscreen(player: PlayerConnection, onMore: () -> Unit) {
    val pictures = player.pictures
    val picture = rememberPicture(player, PicturePlace.FULLSCREEN)
    val alone = PictureInPicture.shown
    val leave = { pictures.fullscreen = false }
    // The view leaves once what plays has no video: a video that follows another has none for a moment.
    LaunchedEffect(player.currentId, player.videoToggle) { if (player.videoToggle != true) { delay(500); leave() } }
    BackHandler(onBack = leave)
    val activity = LocalContext.current.activity()
    // The picture's shape, kept while the next video's picture is awaited: the screen turns and
    // the picture changes shape only once the new one is known.
    val held = remember { floatArrayOf(0f) }
    if (picture != null) held[0] = picture.width.toFloat() / picture.height.toFloat()
    // A picture-in-picture window keeps the last frame until it closes.
    val shape = held[0].takeIf { it > 0f && (picture != null || player.videoToggle == true || alone) }
    val wide = shape?.let { it >= 1f }
    // The phone turns to the picture, and back when the view leaves; the bars leave the screen to it.
    DisposableEffect(activity, alone) {
        if (activity == null || alone) return@DisposableEffect onDispose {}
        val turned = activity.requestedOrientation
        onDispose { activity.requestedOrientation = turned }
    }
    // Locked, the screen keeps the rotation it had then; unlocked, it turns to the picture again.
    var locked by remember { mutableStateOf<Int?>(null) }
    LaunchedEffect(activity, wide, alone, locked) {
        if (activity != null && !alone) activity.requestedOrientation = when {
            locked != null -> locked!!
            wide == null -> activity.requestedOrientation
            wide -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            else -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        }
    }
    // Fill crops the picture to the screen's shape; fit shows all of it.
    var fill by remember { mutableStateOf(false) }
    DisposableEffect(activity, alone) {
        val window = activity?.window?.takeIf { !alone } ?: return@DisposableEffect onDispose {}
        val bars = WindowCompat.getInsetsController(window, window.decorView)
        val behavior = bars.systemBarsBehavior
        val brightness = window.attributes.screenBrightness
        bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        bars.hide(WindowInsetsCompat.Type.systemBars())
        onDispose {
            bars.show(WindowInsetsCompat.Type.systemBars())
            bars.systemBarsBehavior = behavior
            window.attributes = window.attributes.also { it.screenBrightness = brightness }
        }
    }
    var controls by remember { mutableStateOf(true) }
    var touched by remember { mutableIntStateOf(0) }
    var sheet by remember { mutableStateOf<VideoSheet?>(null) }
    // How tall the bottom controls stand, from the seek bar down.
    var bar by remember { mutableIntStateOf(0) }
    val choosing = sheet != null
    // What a drag set, shown while it is set: "Volume 60%".
    var level by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(controls, touched, choosing) { if (controls && !choosing) { delay(CONTROLS_REST); controls = false } }
    LaunchedEffect(level) { if (level != null) { delay(900); level = null } }
    val audio = remember(activity) { activity?.getSystemService(Context.AUDIO_SERVICE) as? AudioManager }
    Box(Modifier.fillMaxSize().background(Color.Black).clipToBounds()
        .pointerInput(alone) {
            if (alone) return@pointerInput
            detectTapGestures(onTap = { controls = !controls; touched++ }, onDoubleTap = { at ->
                when {
                    // A room's host keeps the position.
                    at.x < size.width / 3f -> if (!player.held) { player.seekBy(-10_000); level = "−10 s" }
                    at.x > size.width * 2f / 3f -> if (!player.held) { player.seekBy(10_000); level = "+10 s" }
                    else -> player.togglePlayback()
                }
            })
        }
        .pointerInput(alone, audio) {
            if (alone) return@pointerInput
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                val left = down.position.x < size.width / 2f
                val window = activity?.window
                val loudest = audio?.getStreamMaxVolume(AudioManager.STREAM_MUSIC) ?: 0
                var volume = (audio?.getStreamVolume(AudioManager.STREAM_MUSIC) ?: 0).toFloat()
                var brightness = window?.attributes?.screenBrightness?.takeIf { it >= 0f } ?: .5f
                var dragged = 0f
                var sideways = 0f
                while (true) {
                    val event = awaitPointerEvent()
                    if (event.changes.none { it.pressed }) break
                    // Two fingers are no drag.
                    if (event.changes.size > 1) continue
                    val change = event.changes.first()
                    val moved = change.positionChange()
                    dragged += moved.y
                    sideways += moved.x
                    // A drag up or down, not the start of a swipe or a tap that slipped.
                    if (abs(dragged) < viewConfiguration.touchSlop || abs(sideways) > abs(dragged)) continue
                    change.consume()
                    val step = -moved.y / size.height
                    if (left && window != null) {
                        brightness = (brightness + step).coerceIn(.01f, 1f)
                        window.attributes = window.attributes.also { it.screenBrightness = brightness }
                        level = translate("Brightness {}").replace("{}", "${(brightness * 100).toInt()}%")
                    } else if (!left && audio != null && loudest > 0) {
                        volume = (volume + step * loudest).coerceIn(0f, loudest.toFloat())
                        audio.setStreamVolume(AudioManager.STREAM_MUSIC, volume.toInt(), 0)
                        level = translate("Volume {}").replace("{}", "${(volume / loudest * 100).toInt()}%")
                    }
                }
            }
        }, contentAlignment = Alignment.Center) {
        if (shape != null) BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            val ratio = shape
            val width = if (fill) maxOf(maxWidth, maxHeight * ratio) else minOf(maxWidth, maxHeight * ratio)
            // Filled, the picture is larger than the screen, which clips it.
            VideoPicture(Modifier.wrapContentSize(unbounded = true).requiredSize(width, width / ratio))
        }
        val fade = if (LocalReduceMotion.current) 0 else 200
        // The sung line stands just above the seek bar, and lower once the controls have left.
        val under by animateDpAsState(if (controls) with(LocalDensity.current) { bar.toDp() } + 8.dp else 28.dp,
            androidx.compose.animation.core.tween(fade, delayMillis = if (controls) 0 else fade), label = "pictureLyricsLine")
        AnimatedVisibility(controls && !alone, Modifier.fillMaxSize(), enter = fadeIn(androidx.compose.animation.core.tween(fade)),
            exit = fadeOut(androidx.compose.animation.core.tween(fade))) {
            // White over the picture in either theme: the seek bar and its times take the scheme's on-surface colors.
            val scheme = MaterialTheme.colorScheme.copy(onSurface = Color.White, onSurfaceVariant = Color.White.copy(alpha = .78f))
            MaterialTheme(scheme, MaterialTheme.shapes, MaterialTheme.typography) {
            CompositionLocalProvider(LocalContentColor provides Color.White) {
                // One dim over the whole picture, under every control, as video players do.
                Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = .45f))) {
                    VideoHeading(player) { touched++; onMore() }
                    VideoTransport(player) { touched++ }
                    val narrow = LocalWindowInfo.current.containerDpSize.width < 600.dp
                    Column(Modifier.align(Alignment.BottomStart).fillMaxWidth().onSizeChanged { bar = it.height }.navigationBarsPadding()
                        .padding(start = 16.dp, end = 16.dp, bottom = 4.dp)) {
                        // Upright there is no room beside the buttons: the caption takes the line above the seek bar.
                        if (narrow) VideoCaptionText(player, Modifier.padding(start = 4.dp, bottom = 4.dp))
                        PlayerProgress(player, chapters = true) { touched++ }
                        val playback = player.playback
                        // Upright, the row spreads across the screen, and narrows its buttons to fit a chapters button.
                        val button = if (!narrow) 44.dp else if (player.tracks?.chapters.orEmpty().isNotEmpty()) 32.dp else 36.dp
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = if (narrow) Arrangement.SpaceBetween else Arrangement.Start) {
                            val repeat = playback?.controls?.repeatMode ?: QueueRepeatMode.OFF
                            PlayerIconButton("rufin-shuffle-symbolic", "Shuffle", { touched++; player.shuffle() }, Modifier.size(button),
                                selected = playback?.controls?.shuffleEnabled == true, iconSize = 22.dp, glyph = true)
                            PlayerIconButton(if (repeat == QueueRepeatMode.ONE) "rufin-repeat-one-symbolic" else "rufin-repeat-symbolic",
                                when (repeat) { QueueRepeatMode.ONE -> "Repeat one"; QueueRepeatMode.ALL -> "Repeat all"; else -> "Repeat off" },
                                { touched++; player.repeat() }, Modifier.size(button), selected = repeat != QueueRepeatMode.OFF,
                                iconSize = 22.dp, glyph = true)
                            if (!narrow) VideoCaptionText(player, Modifier.weight(1f).padding(start = 8.dp))
                            VideoTools(player, activity, button, locked != null, fill, { sheet = it },
                                { locked = if (locked == null) activity?.let(::screenOrientation) else null; touched++ },
                                { touched++; fill = !fill })
                            // Leave fullscreen ends the row, where video players keep it.
                            PlayerIconButton("rufin-view-restore-symbolic", "Leave fullscreen", leave, Modifier.size(button),
                                iconSize = 22.dp, glyph = true)
                        }
                    }
                }
            }
            }
        }
        // Over the controls' dim, so the line reads the same whether they show or not.
        if (!alone) PictureLyricsLine(player, Modifier.align(Alignment.BottomCenter).navigationBarsPadding()
            .padding(start = 32.dp, end = 32.dp, bottom = under), MaterialTheme.typography.titleLarge)
        // A brightness or volume swipe's level, over the controls and above their middle row.
        level?.let {
            Surface(Modifier.align(Alignment.Center).offset(y = (-88).dp), shape = RoundedCornerShape(18.dp),
                color = Color.Black.copy(alpha = .6f), contentColor = Color.White) {
                Text(it, Modifier.padding(horizontal = 16.dp, vertical = 8.dp), style = MaterialTheme.typography.titleMedium)
            }
        }
    }
    if (!alone) when (sheet) {
        VideoSheet.TRACKS -> VideoTracksSheet(player) { sheet = null }
        VideoSheet.SETTINGS -> VideoSettingsSheet(player) { sheet = null }
        VideoSheet.CHAPTERS -> VideoChaptersSheet(player) { sheet = null }
        VideoSheet.QUEUE -> VideoQueueSheet(player) { sheet = null }
        null -> {}
    }
}

/** Playback settings, as GTK's video has them: where it plays, the equalizer, then the player's own playback rows. */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
private fun VideoSettingsSheet(player: PlayerConnection, onDismiss: () -> Unit) {
    var output by remember { mutableStateOf(false) }
    var equalizer by remember { mutableStateOf(false) }
    if (output) {
        PlayerOutputSheet(player) { output = false }
        return
    }
    RufinSheet(onDismissRequest = onDismiss, sheetState = videoSheetState()) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(bottom = 16.dp)) {
            SettingsPage(embedded = true) {
                if (equalizer) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        IconButton({ equalizer = false }) { RufinIcon("rufin-go-previous-symbolic", translate("Back")) }
                        Text(translate("Equalizer"), Modifier.padding(start = 8.dp), style = MaterialTheme.typography.titleMedium)
                    }
                    EqualizerSettings(player, true)
                } else {
                    val remote = (player.playback?.controls?.playbackOutput as? PlaybackOutput.Remote)?.v1
                    val routes = player.service?.outputs?.routes?.collectAsState()?.value.orEmpty()
                    val view = remember(player.playbackOwner) { player.playbackOwner?.equalizerView("") }
                    SettingsGroup {
                        SettingsRow(translate("Audio output"), Modifier.clickable { output = true },
                            summary = remote?.name ?: routes.firstOrNull { it.selected }?.name ?: translate("This device"),
                            trailing = { SettingsLeads() })
                        SettingsRow(translate("Equalizer"), Modifier.clickable { equalizer = true },
                            summary = when {
                                view == null || !view.enabled -> translate("Off")
                                view.presetBuiltin || view.presetId == null && view.saveTarget == null -> translate(view.name)
                                else -> view.name
                            }, trailing = { SettingsLeads() })
                    }
                    PlayerPlaybackSettings(player)
                }
            }
        }
    }
}

/** The orientation that keeps the screen as it is turned now, reversed or not. A tablet's natural turn is
 *  landscape, where a quarter turn one way is the upright portrait and the other way is reversed. */
private fun screenOrientation(activity: Activity): Int {
    val rotation = androidx.core.content.ContextCompat.getDisplayOrDefault(activity).rotation
    val landscape = activity.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
    val natural = landscape == (rotation == Surface.ROTATION_0 || rotation == Surface.ROTATION_180)
    val reversed = when {
        !natural -> rotation == Surface.ROTATION_180 || rotation == Surface.ROTATION_270
        landscape -> rotation == Surface.ROTATION_180
        else -> rotation == Surface.ROTATION_90
    }
    return when {
        landscape && reversed -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE
        landscape -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
        reversed -> ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT
        else -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
    }
}

/** The title with the track's menu on its line and the artist under it. */
@Composable
private fun BoxScope.VideoHeading(player: PlayerConnection, onMore: () -> Unit) {
    Row(Modifier.align(Alignment.TopStart).fillMaxWidth().statusBarsPadding()
        .padding(start = 20.dp, end = 16.dp, top = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            // More reaches into the space above and below the title, so the artist stays close.
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(player.currentItem?.metadata?.title.orEmpty(), Modifier.weight(1f, fill = false), maxLines = 1,
                    overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
                PlayerIconButton("rufin-player-more-symbolic", "More actions", onMore, Modifier.padding(start = 4.dp).height(28.dp)
                    .wrapContentHeight(unbounded = true).requiredSize(44.dp), iconSize = 14.dp, glyph = true)
            }
            player.currentItem?.metadata?.artist?.takeIf(String::isNotEmpty)?.let {
                Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodySmall, color = Color.White.copy(alpha = .75f))
            }
        }
    }
}

/** The bottom row after shuffle, repeat and the caption: speed, the video's sheets, rotation, picture-in-picture and fill. */
@Composable
private fun VideoTools(player: PlayerConnection, activity: Activity?, button: Dp, locked: Boolean, fill: Boolean,
    open: (VideoSheet) -> Unit, lock: () -> Unit, toggleFill: () -> Unit) {
    // GTK's order: Subtitles and audio, Playback settings, Up next, Chapters, Fill the screen, then Android's own.
    PlayerIconButton("rufin-media-view-subtitles-symbolic", "Subtitles and audio", { open(VideoSheet.TRACKS) },
        Modifier.size(button), iconSize = 22.dp, glyph = true)
    PlayerIconButton("rufin-mixer-sliders-symbolic", "Playback settings", { open(VideoSheet.SETTINGS) },
        Modifier.size(button), iconSize = 22.dp, glyph = true)
    PlayerIconButton("rufin-queue-symbolic", "Up next", { open(VideoSheet.QUEUE) }, Modifier.size(button), iconSize = 22.dp, glyph = true)
    if (player.tracks?.chapters.orEmpty().isNotEmpty())
        PlayerIconButton("rufin-view-list-ordered-symbolic", "Chapters", { open(VideoSheet.CHAPTERS) }, Modifier.size(button), iconSize = 22.dp, glyph = true)
    PlayerIconButton("rufin-zoom-fit-best-symbolic", "Fill the screen", toggleFill,
        Modifier.size(button).semantics { selected = fill }, selected = fill, iconSize = 22.dp, glyph = true)
    PlayerIconButton(if (locked) "rufin-rotation-locked-symbolic" else "rufin-rotation-allowed-symbolic",
        app.rufin.rufin.core.msgid("Lock rotation"), lock, Modifier.size(button).semantics { selected = locked }, selected = locked,
        iconSize = 22.dp, glyph = true)
    // The picture has told the activity its shape and bounds, which these parameters join.
    if (activity != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
        activity.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE))
        PlayerIconButton("rufin-picture-in-picture-symbolic", "Picture-in-picture",
            { activity.enterPictureInPictureMode(PictureInPictureParams.Builder().build()) },
            Modifier.size(button), iconSize = 22.dp, glyph = true)
}

/** The transport in the middle of the picture: Previous, back 10 seconds, Play, forward 10 seconds and Next. */
@Composable
private fun BoxScope.VideoTransport(player: PlayerConnection, onTouch: () -> Unit) {
    val playback = player.playback ?: return
    val playing = playback.transport.desiredPlaying
    val canPrevious = playback.transport.current != null && !player.live && !player.held
    val seekable = playback.transport.canSeek && !player.held
    @Composable
    fun Side(icon: String, label: String, enabled: Boolean = true, act: () -> Unit) =
        PlayerIconButton(icon, label, { onTouch(); act() }, Modifier.size(56.dp), enabled = enabled, iconSize = 28.dp, glyph = true)
    val gap = if (LocalWindowInfo.current.containerDpSize.width < 600.dp) 12.dp else 24.dp
    Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(gap)) {
        Side("rufin-media-skip-backward-symbolic", "Previous Track", enabled = canPrevious, act = player::previous)
        Side("rufin-media-seek-backward-symbolic", "Back 10 seconds", enabled = seekable) { player.seekBy(-10_000) }
        PlayerIconButton(if (playing) "rufin-media-playback-pause-symbolic" else "rufin-media-playback-start-symbolic",
            if (playing) "Pause" else "Play", { onTouch(); player.togglePlayback() }, Modifier.size(72.dp), iconSize = 44.dp, glyph = true)
        Side("rufin-media-seek-forward-symbolic", "Forward 10 seconds", enabled = seekable) { player.seekBy(10_000) }
        PlayerNextButton(player, playback.queue.canNext, Modifier.size(56.dp), iconSize = 28.dp, glyph = true) { onTouch(); player.next() }
    }
}

/** The chapter that plays, and when the video ends. */
@Composable
private fun VideoCaptionText(player: PlayerConnection, modifier: Modifier) {
    val transport = player.playback?.transport ?: return
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) { while (true) { delay(1_000); now = System.currentTimeMillis() } }
    val rate = player.settings?.playback?.playbackRate ?: 1.0
    val caption = remember(player.tracks?.chapters, transport.positionMillis / 1_000u, transport.durationMillis, rate, now / 1_000, player.live) {
        videoCaption(player.tracks?.chapters.orEmpty(), player.positionNow(), if (player.live) 0UL else transport.durationMillis, rate, now)
    }
    Text(listOfNotNull(caption.chapter, caption.endsAt).joinToString(" · "), modifier, maxLines = 1, overflow = TextOverflow.Ellipsis,
        style = MaterialTheme.typography.bodySmall, color = Color.White.copy(alpha = .78f))
}

/** Rows that belong together, in one filled group with room on every side. */
@Composable
private fun VideoSheetList(title: String, content: @Composable ColumnScope.() -> Unit) {
    Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 16.dp)) {
        Text(title, Modifier.padding(horizontal = 24.dp, vertical = 8.dp), style = MaterialTheme.typography.titleMedium)
        Surface(Modifier.padding(horizontal = 16.dp).fillMaxWidth(), shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainerHigh) { Column(content = content) }
    }
}

/** A row of a video's sheet: the one that plays is named in the accent. */
@Composable
private fun VideoSheetRow(title: String, detail: String, current: Boolean, leading: @Composable () -> Unit, choose: () -> Unit) {
    ListItem(supportingContent = { Text(detail, maxLines = 1, overflow = TextOverflow.Ellipsis) }, leadingContent = leading,
        colors = ListItemDefaults.colors(containerColor = Color.Transparent), modifier = Modifier.clickable(onClick = choose)) {
        Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, color = if (current) MaterialTheme.colorScheme.primary else Color.Unspecified)
    }
}

/** The file's chapters, each with its picture and where it starts: one seeks there. */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
private fun VideoChaptersSheet(player: PlayerConnection, onDismiss: () -> Unit) {
    val chapters = player.tracks?.chapters.orEmpty()
    val position = player.positionNow()
    val playing = chapters.indexOfLast { it.startMillis <= position }
    RufinSheet(onDismissRequest = onDismiss, sheetState = videoSheetState()) {
        VideoSheetList(translate("Chapters")) {
            chapters.forEachIndexed { index, chapter ->
                VideoSheetRow(chapterTitle(chapter, index.toUInt()), clockText(chapter.startMillis), index == playing,
                    { ChapterPicture(player, chapter.startMillis) }) { player.seek(chapter.startMillis); onDismiss() }
            }
        }
    }
}

/** The playing video's picture where a chapter starts, at a cover's height. */
@Composable
private fun ChapterPicture(player: PlayerConnection, millis: ULong) {
    val file = player.bridge?.videoPreview(millis)
    var picture by remember(file) { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(file) { file?.let { withContext(Dispatchers.IO) { BitmapFactory.decodeFile(it) } }?.let { picture = it.asImageBitmap() } }
    Box(Modifier.size(71.dp, 40.dp).clip(RoundedCornerShape(6.dp)).background(Color.Black)) {
        picture?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
    }
}

/** The queue from the row that plays on: one plays from there. */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
private fun VideoQueueSheet(player: PlayerConnection, onDismiss: () -> Unit) {
    val current = player.playback?.queue?.currentIndex
    var rows by remember { mutableStateOf<List<app.rufin.rufin.shared.library.QueueRow>>(emptyList()) }
    LaunchedEffect(player, current) { rows = player.queuePage(current ?: 0UL)?.rows.orEmpty() }
    RufinSheet(onDismissRequest = onDismiss, sheetState = videoSheetState()) {
        VideoSheetList(translate("Up next")) {
            rows.forEach { row ->
                val track = remember(row) { row.track() }
                val position = remember(row) { row.position() }
                val length = clockText(track.metadata.durationMillis.coerceAtLeast(0).toULong())
                VideoSheetRow(track.metadata.title, listOf(track.metadata.artist, length).filter(String::isNotEmpty).joinToString(" · "), position == current,
                    { QueueCover(player, track.artworkBinding) }) { player.activateQueue(position); onDismiss() }
            }
        }
    }
}

/** A sheet over the video opens to its whole height: a short screen's half-way stop shows two rows,
 *  and a list that loads after the sheet opens would settle there. */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
private fun videoSheetState() = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))

@Composable
private fun QueueCover(player: PlayerConnection, binding: ByteArray?) {
    val pixels = with(androidx.compose.ui.platform.LocalDensity.current) { 40.dp.roundToPx() }
    Artwork(app.rufin.rufin.ui.rememberArtwork(binding, player, pixels), Modifier.size(40.dp))
}

/**
 * Subtitles and audio: the playing video's subtitles are off, the lyrics' own lines, one of its
 * subtitles or one of the file's subtitle tracks, and a file with several audio tracks plays one of them.
 */
@Composable
@OptIn(ExperimentalMaterial3Api::class)
private fun VideoTracksSheet(player: PlayerConnection, onDismiss: () -> Unit) {
    val tracks = player.tracks
    fun named(index: Int, track: MediaTrack) =
        track.title ?: track.language ?: translate("Track {number}").replace("{number}", (index + 1).toString())
    @Composable
    fun Choice(label: String, chosen: Boolean, choose: () -> Unit) {
        ListItem(leadingContent = { RadioButton(chosen, null) }, colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier.selectable(chosen, role = Role.RadioButton) { choose(); onDismiss() }) { Text(label) }
    }
    RufinSheet(onDismissRequest = onDismiss, sheetState = videoSheetState()) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(bottom = 16.dp)) {
            Text(translate("Subtitles"), Modifier.padding(horizontal = 24.dp, vertical = 8.dp), style = MaterialTheme.typography.titleMedium)
            player.videoSubtitles().forEach { choice ->
                Choice(choice.title, choice.active) { player.showVideoSubtitle(choice.subtitle) }
            }
            if ((tracks?.audio?.size ?: 0) > 1) {
                Text(translate("Audio"), Modifier.padding(start = 24.dp, end = 24.dp, top = 16.dp, bottom = 8.dp),
                    style = MaterialTheme.typography.titleMedium)
                tracks?.audio?.forEachIndexed { index, track ->
                    Choice(named(index, track), tracks.audioPlaying == track.id) { player.bridge?.setAudioTrack(track.id) }
                }
            }
        }
    }
}

/**
 * The small picture of the playing video at the place a seek bar's drag is on, [fraction] of
 * the way along the bar and above it, with that place's time. Nothing for what has no such
 * pictures.
 */
@Composable
internal fun SeekPreview(player: PlayerConnection, millis: ULong, fraction: Float) {
    val file = player.bridge?.videoPreview(millis) ?: return
    // The chapter the place is in is named with its time.
    val chapter = player.tracks?.chapters?.lastOrNull { it.startMillis <= millis }?.title
    // The picture before stays until the next one is read.
    var picture by remember { mutableStateOf<ImageBitmap?>(null) }
    LaunchedEffect(file) {
        withContext(Dispatchers.IO) { BitmapFactory.decodeFile(file) }?.let { picture = it.asImageBitmap() }
    }
    val shown = picture ?: return
    val gap = with(androidx.compose.ui.platform.LocalDensity.current) { 12.dp.roundToPx() }
    Popup(remember(fraction, gap) {
        object : PopupPositionProvider {
            override fun calculatePosition(anchorBounds: IntRect, windowSize: IntSize, layoutDirection: LayoutDirection, popupContentSize: IntSize): IntOffset {
                val along = if (layoutDirection == LayoutDirection.Rtl) 1f - fraction else fraction
                val x = (anchorBounds.left + anchorBounds.width * along - popupContentSize.width / 2f).roundToInt()
                return IntOffset(x.coerceIn(0, (windowSize.width - popupContentSize.width).coerceAtLeast(0)),
                    anchorBounds.top - popupContentSize.height - gap)
            }
        }
    }) {
        Box(Modifier.width(168.dp).aspectRatio(shown.width.toFloat() / shown.height.toFloat()).clip(RoundedCornerShape(10.dp))
            .background(Color.Black), contentAlignment = Alignment.BottomCenter) {
            Image(shown, null, Modifier.fillMaxSize())
            Text(listOfNotNull(clockText(millis), chapter).joinToString(" · "), Modifier.padding(bottom = 4.dp).background(Color.Black.copy(alpha = .6f), RoundedCornerShape(6.dp))
                .padding(horizontal = 6.dp, vertical = 1.dp), color = Color.White, style = MaterialTheme.typography.labelMedium,
                maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}
