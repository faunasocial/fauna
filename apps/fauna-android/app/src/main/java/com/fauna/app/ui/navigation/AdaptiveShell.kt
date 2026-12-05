package com.fauna.app.ui.navigation

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.DisableSelection
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DrawerState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.NavigationDrawerItemDefaults
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.PermanentDrawerSheet
import androidx.compose.material3.PermanentNavigationDrawer
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.VerticalDivider
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import uniffi.fauna_core.LayoutClass

// The navigation shape and the page shape per layout class
// (`docs/goal/ui/README.md` § Navigation model → *Navigation shape per
// class*, *Page shape per class*). The class comes from the one observer
// (`ui/util/WindowLayout.kt`); these composables only read it, so a test
// drives each shape by handing them a class.

/** One primary destination as the shell paints it: its route (the `{route}-tab` id), label and icon. */
class NavEntry(val route: String, val label: String, val icon: ImageVector)

/**
 * The primary navigation for [layoutClass] around [content]:
 *
 *  * `compact` — the navigation drawer, android's declared overflow hub (no
 *    More hub, no bottom bar); [content] gets `true` and paints the menu
 *    button that opens [drawerState];
 *  * `medium` — a narrow icon rail, each label a tooltip on hover or a long
 *    press (and the icon's content description for a screen reader);
 *  * `expanded` and `large` — a persistent sidebar of labelled destinations.
 *
 * Every shape tags each destination `{route}-tab` (ui.yaml's convention), so
 * a test and a person cross the same edge at every class. A rail or sidebar
 * takes no height and stays in a short window.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AdaptiveShell(
    layoutClass: LayoutClass,
    entries: List<NavEntry>,
    selectedRoute: String?,
    onSelect: (String) -> Unit,
    drawerState: DrawerState,
    onDrawerSelect: () -> Unit,
    title: String = "Fauna",
    content: @Composable (showsMenuButton: Boolean) -> Unit,
) {
    fun selected(route: String) = selectedRoute?.startsWith(route) == true
    when (layoutClass) {
        LayoutClass.COMPACT -> ModalNavigationDrawer(
            drawerState = drawerState,
            drawerContent = {
                ModalDrawerSheet(modifier = Modifier.width(280.dp)) {
                    DrawerHeader(title)
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        entries.forEach { entry ->
                            DrawerEntry(entry, selected(entry.route)) {
                                onSelect(entry.route)
                                onDrawerSelect()
                            }
                        }
                    }
                }
            },
        ) { content(true) }

        LayoutClass.MEDIUM -> Row(Modifier.fillMaxSize()) {
            NavigationRail(Modifier.fillMaxHeight()) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    entries.forEach { entry ->
                        TooltipBox(
                            positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
                            tooltip = { PlainTooltip { Text(entry.label) } },
                            state = rememberTooltipState(),
                        ) {
                            NavigationRailItem(
                                selected = selected(entry.route),
                                onClick = { onSelect(entry.route) },
                                icon = { Icon(entry.icon, contentDescription = entry.label) },
                                modifier = Modifier.testTag("${entry.route}-tab"),
                            )
                        }
                    }
                }
            }
            VerticalDivider()
            Box(Modifier.weight(1f).fillMaxHeight()) { content(false) }
        }

        LayoutClass.EXPANDED, LayoutClass.LARGE -> PermanentNavigationDrawer(
            drawerContent = {
                PermanentDrawerSheet(Modifier.width(240.dp)) {
                    DrawerHeader(title)
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        entries.forEach { entry ->
                            DrawerEntry(entry, selected(entry.route)) { onSelect(entry.route) }
                        }
                    }
                }
            },
        ) { content(false) }
    }
}

@Composable
private fun DrawerHeader(title: String) {
    Text(
        title,
        style = MaterialTheme.typography.titleLarge,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(24.dp),
    )
    HorizontalDivider()
}

@Composable
private fun DrawerEntry(entry: NavEntry, selected: Boolean, onClick: () -> Unit) {
    NavigationDrawerItem(
        icon = { Icon(entry.icon, contentDescription = entry.label) },
        label = { DisableSelection { Text(entry.label) } },
        selected = selected,
        onClick = onClick,
        modifier = Modifier
            .padding(NavigationDrawerItemDefaults.ItemPadding)
            .testTag("${entry.route}-tab"),
    )
}

/**
 * True inside the list pane of a two-pane page that shows a detail beside it
 * and whose detail paints the page's `error-message` stack — the list then
 * leaves its own floor of that stack to the detail, so the page carries one
 * `error-message` (e2e convention 1), never two.
 */
val LocalListBesideDetail = compositionLocalOf { false }

/**
 * A list/detail page in the shape its class gives it (§ Page shape per class):
 * `compact` paints [detail] alone over the push stack (or [list] alone when
 * nothing is selected); `medium` and wider paint the list and the detail side
 * by side. The selection is the route, so it survives a class change by
 * construction: widening a compact window that shows a detail gives list +
 * that detail, narrowing one with a selection gives the detail with back.
 *
 * [detail] is null when the page's list is showing with nothing selected; the
 * second pane is then empty margin. [detailOwnsErrors] says the detail
 * paints the page's whole `error-message` stack, its list's floor included.
 * android's pages have no third pane, so `large` is `expanded`'s shape.
 */
@Composable
fun ListDetailPanes(
    layoutClass: LayoutClass,
    list: @Composable () -> Unit,
    detail: (@Composable () -> Unit)?,
    detailOwnsErrors: Boolean = false,
) {
    if (layoutClass == LayoutClass.COMPACT) {
        (detail ?: list)()
        return
    }
    Row(Modifier.fillMaxSize()) {
        Box(Modifier.weight(0.4f).fillMaxHeight()) {
            CompositionLocalProvider(LocalListBesideDetail provides (detail != null && detailOwnsErrors)) {
                list()
            }
        }
        VerticalDivider()
        Box(Modifier.weight(0.6f).fillMaxHeight()) { detail?.invoke() }
    }
}
