package app.rufin.rufin.ui

import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.BottomSheetDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.SheetState
import androidx.compose.material3.contentColorFor
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.window.DialogWindowProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import app.rufin.rufin.player.activity
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color

/** Every sheet, kept below the status bar: Material pads a sheet under it by the sheet's own offset, and that
 *  padding moves the sheet's expanded anchor, so a sheet taller than the screen chases its own top. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RufinSheet(
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    sheetState: SheetState = rememberBottomSheetState(SheetValue.Hidden),
    containerColor: Color = BottomSheetDefaults.ContainerColor,
    contentColor: Color = contentColorFor(containerColor),
    scrimColor: Color = BottomSheetDefaults.ScrimColor,
    dragHandle: @Composable (() -> Unit)? = { BottomSheetDefaults.DragHandle() },
    contentWindowInsets: @Composable () -> WindowInsets = { BottomSheetDefaults.modalWindowInsets },
    properties: ModalBottomSheetProperties = ModalBottomSheetProperties(),
    content: @Composable ColumnScope.() -> Unit,
) = ModalBottomSheet(onDismissRequest, Modifier.windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Top)).then(modifier),
    sheetState = sheetState, containerColor = containerColor, contentColor = contentColor, scrimColor = scrimColor,
    dragHandle = dragHandle, contentWindowInsets = contentWindowInsets, properties = properties) {
    KeepBarsHidden()
    content()
}

/** A sheet is a window of its own, which shows the system bars when it opens: over a screen that hides them, such
 *  as a fullscreen video (the one screen that lets a swipe bring them back), it hides them too, so its anchors stay. */
@Composable
private fun KeepBarsHidden() {
    val view = LocalView.current
    val context = LocalContext.current
    DisposableEffect(view) {
        // What the screen asked for, not what shows now: the bars come back the moment this window takes focus.
        val hidden = context.activity()?.window?.let { WindowCompat.getInsetsController(it, it.decorView).systemBarsBehavior } ==
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        val sheet = generateSequence(view.parent) { it.parent }.filterIsInstance<DialogWindowProvider>().firstOrNull()?.window
        if (hidden && sheet != null) WindowCompat.getInsetsController(sheet, sheet.decorView).run {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
        onDispose {}
    }
}
