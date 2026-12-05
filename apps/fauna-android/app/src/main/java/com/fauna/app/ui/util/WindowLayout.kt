package com.fauna.app.ui.util

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.unit.dp
import com.fauna.ffi.layoutClassFromScaledWidth
import com.fauna.ffi.layoutClassName
import com.fauna.ffi.layoutIsShort
import com.fauna.ffi.layoutMetrics
import uniffi.fauna_core.LayoutClass

// android's ONE observer of its window's width (`docs/goal/ui/README.md`
// § Navigation model → *Where the class is decided: once, in shared Rust*).
// The window's width in dp, divided by the person's font scale, goes to the
// shared `LayoutClass::from_scaled_width` over UniFFI; nothing on android
// carries a breakpoint of its own. Material's `WindowSizeClass` breaks at the
// same 600 and 840 dp at font scale 1.0, which `WindowLayoutTest` pins — but
// it ignores the font scale, so the shared function, not it, decides.

/** What the window measured at its last composition. */
data class WindowLayoutReading(val layoutClass: LayoutClass, val short: Boolean)

/** The class of a window [widthDp] wide at font scale [fontScale]. */
fun layoutClassOf(widthDp: Float, fontScale: Float): LayoutClass =
    layoutClassFromScaledWidth(widthDp.toDouble(), fontScale.toDouble())

/** Whether a window [heightDp] tall at [fontScale] is *short* (§ Floors). */
fun isShortWindow(heightDp: Float, fontScale: Float): Boolean =
    layoutIsShort(heightDp.toDouble(), fontScale.toDouble())

/**
 * The class the app last painted at, for the readers outside composition —
 * the presentation seam's production source and the test agent's
 * `layout_class`. Snapshot state, so a page whose answer reads it recomposes
 * when the class changes. Compact until the first measure, which runs before
 * the first frame paints.
 */
object WindowLayout {
    var current: LayoutClass by mutableStateOf(LayoutClass.COMPACT)
        internal set

    /** The class as every app publishes it — the shared spelling (`compact`, `medium`, …). */
    fun published(layoutClass: LayoutClass = current): String = layoutClassName(layoutClass)
}

val LocalWindowLayout = compositionLocalOf { WindowLayoutReading(LayoutClass.COMPACT, short = false) }

/**
 * Measure the window and provide its reading to [content]. Mounted once, at
 * the root of the app, under the activity's configuration (which a resize, a
 * rotation, a fold or a font-scale change all move).
 */
@Composable
fun ProvideWindowLayout(content: @Composable () -> Unit) {
    val configuration = LocalConfiguration.current
    val width = configuration.screenWidthDp.toFloat()
    val height = configuration.screenHeightDp.toFloat()
    val scale = configuration.fontScale
    val reading = remember(width, height, scale) {
        WindowLayoutReading(layoutClassOf(width, scale), isShortWindow(height, scale))
    }
    SideEffect { WindowLayout.current = reading.layoutClass }
    CompositionLocalProvider(LocalWindowLayout provides reading, content = content)
}

/** The reading cap in dp at [fontScale]: 720 scaled units (§ Page shape). */
fun readingMaxDp(fontScale: Float): Float = layoutMetrics().readingMaxUnits.toFloat() * fontScale

/**
 * Running text never paints a line wider than the reading cap, at every
 * class: [content] gets at most the cap, centred, and the rest of a wide pane
 * is margin.
 */
@Composable
fun ReadingWidth(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val scale = LocalConfiguration.current.fontScale
    val cap = remember(scale) { readingMaxDp(scale) }
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.TopCenter) {
        Box(Modifier.widthIn(max = cap.dp).fillMaxWidth()) { content() }
    }
}
