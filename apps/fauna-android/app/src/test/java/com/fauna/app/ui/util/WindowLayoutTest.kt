package com.fauna.app.ui.util

import androidx.compose.material3.windowsizeclass.ExperimentalMaterial3WindowSizeClassApi
import androidx.compose.material3.windowsizeclass.WindowSizeClass
import androidx.compose.material3.windowsizeclass.WindowWidthSizeClass
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import com.fauna.app.testing.FaunaRobolectricTestRunner
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import uniffi.fauna_core.LayoutClass

/**
 * android's one observer of its window's width (`docs/goal/ui/README.md`
 * § Navigation model → *Where the class is decided*): the class comes from
 * the shared `layout_class_from_scaled_width`, and Material's
 * `WindowSizeClass` is pinned equal to it at font scale 1.0 — the scale at
 * which a dp is a scaled unit. Above it the shared function alone decides,
 * since `WindowSizeClass` never reads the font scale.
 */
@RunWith(FaunaRobolectricTestRunner::class)
@Config(sdk = [34])
class WindowLayoutTest {

    @get:Rule
    val composeTestRule = createComposeRule()

    private fun material(layoutClass: LayoutClass): WindowWidthSizeClass = when (layoutClass) {
        LayoutClass.COMPACT -> WindowWidthSizeClass.Compact
        LayoutClass.MEDIUM -> WindowWidthSizeClass.Medium
        // Material has no class above Expanded: large is expanded's, wider.
        LayoutClass.EXPANDED, LayoutClass.LARGE -> WindowWidthSizeClass.Expanded
    }

    @OptIn(ExperimentalMaterial3WindowSizeClassApi::class)
    @Test
    fun `the shared class matches WindowSizeClass at every width at font scale 1`() {
        for (width in 0..1600) {
            val shared = layoutClassOf(width.toFloat(), 1.0f)
            val windowSizeClass = WindowSizeClass.calculateFromSize(DpSize(width.dp, 900.dp)).widthSizeClass
            assertEquals("at $width dp", windowSizeClass, material(shared))
        }
        assertEquals(LayoutClass.EXPANDED, layoutClassOf(1199f, 1.0f))
        assertEquals(LayoutClass.LARGE, layoutClassOf(1200f, 1.0f))
    }

    @Test
    fun `a larger font scale moves a window into a narrower class`() {
        // The README's own example: a 700-unit window at text scale 1.3 measures 538.
        assertEquals(LayoutClass.MEDIUM, layoutClassOf(700f, 1.0f))
        assertEquals(LayoutClass.COMPACT, layoutClassOf(700f, 1.3f))
    }

    @Test
    fun `a window under 480 scaled units of height is short`() {
        assertTrue(isShortWindow(400f, 1.0f))
        assertFalse(isShortWindow(480f, 1.0f))
        assertTrue(isShortWindow(560f, 1.3f))
    }

    @Test
    fun `the reading cap is 720 scaled units`() {
        assertEquals(720f, readingMaxDp(1.0f), 0.001f)
        assertEquals(936f, readingMaxDp(1.3f), 0.001f)
    }

    private fun observed(): WindowLayoutReading {
        var reading: WindowLayoutReading? = null
        composeTestRule.setContent {
            ProvideWindowLayout {
                val current = LocalWindowLayout.current
                SideEffect { reading = current }
            }
        }
        composeTestRule.waitForIdle()
        return reading!!
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp")
    fun `a phone window is compact and the published class says so`() {
        assertEquals(WindowLayoutReading(LayoutClass.COMPACT, short = false), observed())
        assertEquals("compact", WindowLayout.published())
    }

    @Test
    @Config(qualifiers = "w700dp-h1000dp")
    fun `a small tablet window is medium`() {
        assertEquals(LayoutClass.MEDIUM, observed().layoutClass)
        assertEquals("medium", WindowLayout.published())
    }

    @Test
    @Config(qualifiers = "w1280dp-h800dp")
    fun `a large tablet window is large`() {
        assertEquals(LayoutClass.LARGE, observed().layoutClass)
        assertEquals("large", WindowLayout.published())
    }

    @Test
    @Config(qualifiers = "w891dp-h411dp")
    fun `a phone in landscape is short and expanded`() {
        assertEquals(WindowLayoutReading(LayoutClass.EXPANDED, short = true), observed())
    }
}
