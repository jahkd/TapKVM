package org.tapkvm.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Add
import androidx.compose.material.icons.outlined.AdminPanelSettings
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.automirrored.outlined.Login
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.Public
import androidx.compose.material.icons.outlined.QrCodeScanner
import androidx.compose.material.icons.outlined.RocketLaunch
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material.icons.outlined.Wifi
import androidx.compose.material.icons.outlined.WifiOff
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ElevatedCard
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** The narrowest a card gets: one column on a phone held upright, two on a small tablet, more on wider windows. */
private val CARD_MIN = 270.dp

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BoxesScreen(m: AppModel, snack: @Composable () -> Unit) {
    val bar = TopAppBarDefaults.pinnedScrollBehavior()
    val empty = m.boxes.isEmpty() && m.nearby.isEmpty()
    Scaffold(
        modifier = Modifier.nestedScroll(bar.nestedScrollConnection),
        topBar = {
            TopBar(
                "TapKVM",
                scroll = bar,
                actions = {
                    IconButton(onClick = m::scan) { Icon(Icons.Outlined.QrCodeScanner, "Scan pairing code") }
                    IconButton(onClick = m::settings) { Icon(Icons.Outlined.Settings, "Settings") }
                },
            )
        },
        floatingActionButton = {
            // The empty page has *Type address* for this, and with large text the button would cover it.
            if (!empty) {
                ExtendedFloatingActionButton(
                    onClick = { m.open(Sheet.Add) },
                    icon = { Icon(Icons.Outlined.Add, null) },
                    text = { Text("Add box") },
                    modifier = Modifier.testTag("add-box"),
                )
            }
        },
        snackbarHost = snack,
    ) { pad ->
        PullToRefreshBox(isRefreshing = m.refreshing, onRefresh = m::refresh, modifier = Modifier.padding(pad).fillMaxSize()) {
            LazyVerticalGrid(
                columns = GridCells.Adaptive(CARD_MIN),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 96.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
                modifier = Modifier.fillMaxSize().testTag("box-list"),
            ) {
                val full: (androidx.compose.foundation.lazy.grid.LazyGridItemSpanScope.() -> GridItemSpan) = { GridItemSpan(maxLineSpan) }
                if (m.localNetwork != LocalNetwork.Allowed) {
                    item(span = full) { LocalNetworkOff(m) }
                }
                if (empty) {
                    item(span = full) { Empty(m) }
                }
                if (m.boxes.isNotEmpty()) {
                    item(span = full) { Heading("Your boxes") }
                    items(m.boxes, key = { it.address }) { b -> BoxCard(m, b) }
                }
                if (m.nearby.isNotEmpty()) {
                    item(span = full) { Heading("On this network") }
                    items(m.nearby, key = { "near-" + it.address }) { f -> NearbyCard(f) { m.add(f.address) } }
                }
            }
        }
    }
}

/** Android 17 blocks this network until Nearby devices is allowed: say so, with the way to allow it. */
@Composable
private fun LocalNetworkOff(m: AppModel) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer, contentColor = MaterialTheme.colorScheme.onErrorContainer),
        modifier = Modifier.fillMaxWidth().testTag("local-network-off"),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Icon(Icons.Outlined.WifiOff, null)
                Text("Nearby devices is off", style = MaterialTheme.typography.titleMedium)
            }
            Text(
                "Android blocks the boxes on this network until you allow Nearby devices for TapKVM. If Android shows no question, allow it in the settings page that opens. Boxes with internet access still work.",
                style = MaterialTheme.typography.bodyMedium,
            )
            FilledTonalButton(onClick = { m.askLocalNetwork() }, modifier = Modifier.align(Alignment.End)) {
                Text("Allow")
            }
        }
    }
}

@Composable
fun Heading(t: String) {
    Text(
        t,
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(top = 12.dp, start = 4.dp),
    )
}

/** An icon in a round tonal place, at the start of a card or an empty page. */
@Composable
fun Badge(icon: ImageVector, size: Int = 44, tint: Color = MaterialTheme.colorScheme.onPrimaryContainer, back: Color = MaterialTheme.colorScheme.primaryContainer) {
    Surface(shape = CircleShape, color = back, modifier = Modifier.size(size.dp)) {
        Box(contentAlignment = Alignment.Center) { Icon(icon, null, tint = tint, modifier = Modifier.size((size * 0.5).dp)) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Empty(m: AppModel) {
    Column(
        Modifier.fillMaxWidth().padding(top = 48.dp, start = 24.dp, end = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Badge(Icons.Outlined.Dns, size = 88)
        Text("No boxes yet", style = MaterialTheme.typography.headlineSmall)
        Text(
            "On the box's admin page, open Clients & users and add a client. Then scan the pairing code that the page shows.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            modifier = Modifier.widthIn(max = 420.dp),
        )
        // With large text the second button goes to the next row.
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)) {
            FilledTonalButton(onClick = m::scan) {
                Icon(Icons.Outlined.QrCodeScanner, null, Modifier.size(18.dp))
                Spacer(Modifier.size(8.dp))
                Text("Scan code")
            }
            OutlinedButton(onClick = { m.open(Sheet.Add) }) { Text("Type address") }
        }
    }
}

@Composable
private fun BoxCard(m: AppModel, b: SavedBox) {
    var menu by remember { mutableStateOf(false) }
    ElevatedCard(onClick = { m.open(b) }, modifier = Modifier.fillMaxWidth().testTag("box-" + b.name)) {
        Row(Modifier.padding(start = 16.dp, top = 12.dp, bottom = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Badge(Icons.Outlined.Dns)
            Column(Modifier.weight(1f).padding(horizontal = 16.dp)) {
                Text(b.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(4.dp))
                StatusLine(b, m.defaultBox == b)
            }
            Box {
                IconButton(onClick = { menu = true }, modifier = Modifier.testTag("menu-" + b.name)) { Icon(Icons.Outlined.MoreVert, "Options for ${b.name}") }
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(text = { Text(signInLabel(b)) }, leadingIcon = { Icon(Icons.AutoMirrored.Outlined.Login, null) }, onClick = { menu = false; m.signInLater(b.address, b.name) })
                    if (b.signedIn) DropdownMenuItem(text = { Text("Admin page") }, leadingIcon = { Icon(Icons.Outlined.AdminPanelSettings, null) }, onClick = { menu = false; m.pageOptions(b) })
                    val default = m.defaultBox == b
                    DropdownMenuItem(
                        text = { Text(if (default) "Do not open at start" else "Open at start") },
                        leadingIcon = { Icon(Icons.Outlined.RocketLaunch, null) },
                        onClick = { menu = false; m.chooseDefault(if (default) null else b) },
                    )
                    DropdownMenuItem(text = { Text("Edit") }, leadingIcon = { Icon(Icons.Outlined.Edit, null) }, onClick = { menu = false; m.edit(b) })
                    DropdownMenuItem(text = { Text("Remove") }, leadingIcon = { Icon(Icons.Outlined.Delete, null) }, onClick = { menu = false; m.askRemove(b) })
                }
            }
        }
    }
}

/** The dot and the words for how the box answers, and how to reach it. */
@Composable
private fun StatusLine(b: SavedBox, opensAtStart: Boolean) {
    val dark = MaterialTheme.colorScheme.background == Palette.dark.background
    val dot = when (b.status) {
        Status.Online -> if (dark) Palette.successDark else Palette.successLight
        Status.Offline, Status.OtherBox -> MaterialTheme.colorScheme.error
        Status.Unknown -> MaterialTheme.colorScheme.outline
    }
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Surface(shape = CircleShape, color = dot, modifier = Modifier.size(8.dp)) {}
        val more = buildList {
            add(b.status.label)
            if (!b.signedIn) add("Not signed in")
            if (opensAtStart) add("Opens at start")
        }.joinToString(" · ")
        // The icon keeps its place: a long text wraps beside it.
        Text(more, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.weight(1f, fill = false))
        if (b.tunnel) Icon(Icons.Outlined.Public, "Internet access", Modifier.size(14.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun NearbyCard(f: Found, add: () -> Unit) {
    OutlinedCard(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Badge(Icons.Outlined.Wifi, back = MaterialTheme.colorScheme.secondaryContainer, tint = MaterialTheme.colorScheme.onSecondaryContainer)
            Column(Modifier.weight(1f).padding(horizontal = 16.dp)) {
                Text(f.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(f.address, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            FilledTonalButton(onClick = add) { Text("Add") }
        }
    }
}

/** A colour that reads on the picture's black whatever the theme. */
val OnPicture = Color(0xFFE6EDF3)
