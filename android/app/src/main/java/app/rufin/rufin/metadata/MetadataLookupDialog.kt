package app.rufin.rufin.metadata

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import kotlinx.coroutines.launch
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.rufin.rufin.ui.RufinIcon
import app.rufin.rufin.ui.RufinSheet
import app.rufin.rufin.core.translate
import app.rufin.rufin.shared.metadata_lookup.MetadataMatchKind

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun MetadataLookupDialog(connection: MetadataConnection) {
    var query by remember(connection.lookupIndex) { mutableStateOf("") }
    val scope = rememberCoroutineScope()
    val drawer = rememberDrawerState(DrawerValue.Closed)
    val review = connection.lookupReview
    val item = connection.lookupItem
    val progress = connection.lookupProgress
    val stage = progress?.stage.orEmpty()
    val progressText = if (stage.isEmpty()) {
        translate("{completed} of {total} ({cached} cached)")
    } else {
        translate("{stage} ({completed} of {total}, {cached} cached)").replace("{stage}", stage)
    }.replace("{completed}", (progress?.completed ?: 0UL).toString())
        .replace("{total}", (progress?.total ?: 1UL).toString())
        .replace("{cached}", (progress?.cached ?: 0UL).toString())
    val editable = !connection.lookupBusy
    Dialog(onDismissRequest = { if (!connection.lookupAccepting) connection.cancelLookup() },
        properties = DialogProperties(usePlatformDefaultWidth = false, dismissOnClickOutside = false,
            dismissOnBackPress = !connection.lookupAccepting)) {
        Surface(Modifier.fillMaxSize()) {
            ModalNavigationDrawer(drawerState = drawer, gesturesEnabled = (progress?.total ?: 0UL) > 1UL, drawerContent = {
                review?.takeIf { (progress?.total ?: 0UL) > 1UL }?.let { review -> ModalDrawerSheet {
                    MetadataTracks(review, progress!!.total, review.scopeTitle(), false, false,
                        setOf(connection.lookupIndex), if (progress.finished) ULong.MAX_VALUE else progress.completed / 64UL,
                        load = { offset, limit -> connection.lookupTracks(offset, limit) }, onScope = null, onAll = null,
                        onTrack = { index, _ -> connection.selectLookupTrack(index); scope.launch { drawer.close() } })
                } }
            }) {
            Column(Modifier.fillMaxSize().padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(Modifier.fillMaxWidth()) {
                    Text(translate("Lookup"), Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
                    if ((progress?.total ?: 0UL) > 1UL) TextButton({ scope.launch { drawer.open() } }) { Text(translate("Tracks")) }
                }
                Text(progressText, style = MaterialTheme.typography.labelMedium)
                item?.let { Text(it.title, style = MaterialTheme.typography.titleMedium) }
                if (progress?.finished == false) LinearProgressIndicator(
                    progress = { progress.completed.toFloat() / progress.total.toFloat() }, modifier = Modifier.fillMaxWidth())
                val failure = connection.lookupFailure?.let(::metadataFailureText) ?: progress?.failure ?: item?.failure
                failure?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    val canSearch = !connection.lookupAccepting && (item?.ready == true || progress?.finished == true)
                    OutlinedTextField(query, { query = it; connection.searchLookup(it, delayed = true) }, Modifier.weight(1f), singleLine = true,
                        label = { Text(translate("Search MusicBrainz")) }, enabled = canSearch,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { connection.searchLookup(query) }))
                    IconButton({ connection.refreshLookup(query) }, enabled = canSearch) {
                        RufinIcon("rufin-view-refresh-symbolic", translate("Refresh"))
                    }
                }
                // As GTK: the matches beside the comparison where both fit; on a phone the picked one
                // stands above the comparison and the matches open from it.
                BoxWithConstraints(Modifier.weight(1f)) {
                    if (maxWidth >= 600.dp) Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        LookupMatches(connection, editable, Modifier.width(300.dp).fillMaxHeight())
                        VerticalDivider()
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(12.dp)) { LookupComparison(connection, editable) }
                    } else Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        var picking by remember { mutableStateOf(false) }
                        val candidates = item?.candidates.orEmpty()
                        val position = candidates.indexOfFirst { it.id == item?.selected } + 1
                        val picked = candidates.getOrNull(position - 1)
                        Surface({ picking = true }, Modifier.fillMaxWidth(), enabled = editable && item?.ready == true,
                            shape = MaterialTheme.shapes.medium, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                            Row(Modifier.padding(start = 16.dp, end = 12.dp, top = 10.dp, bottom = 10.dp),
                                horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                                Column(Modifier.weight(1f)) {
                                    Text(picked?.title ?: translate("Original"), maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    picked?.let { Text(it.detail, maxLines = 1, overflow = TextOverflow.Ellipsis,
                                        style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                                }
                                Text(translate("{position} of {total}").replace("{position}", (position + 1).toString())
                                    .replace("{total}", (candidates.size + 1).toString()),
                                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                RufinIcon("rufin-pan-down-symbolic", null)
                            }
                        }
                        LookupComparison(connection, editable)
                        if (picking) RufinSheet(onDismissRequest = { picking = false }) {
                            LookupMatches(connection, editable, Modifier.padding(bottom = 16.dp)) { picking = false }
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Spacer(Modifier.weight(1f))
                    if (progress?.finished == false) TextButton(connection::stopLookup) { Text(translate("Stop")) }
                    TextButton(connection::cancelLookup, enabled = !connection.lookupAccepting) { Text(translate("Cancel")) }
                    Button(connection::acceptLookup, enabled = editable) { Text(translate("Done")) }
                }
            }
        }
        }
    }
}

/** The matches for the track on show: Original first, then MusicBrainz's, the picked one filled. */
@Composable
private fun LookupMatches(connection: MetadataConnection, editable: Boolean, modifier: Modifier = Modifier, onPicked: () -> Unit = {}) {
    val item = connection.lookupItem
    LazyColumn(modifier) {
        item {
            ListItem(colors = ListItemDefaults.colors(containerColor = if (item?.selected == null)
                    MaterialTheme.colorScheme.secondaryContainer else Color.Transparent),
                modifier = Modifier.clickable(enabled = editable && item?.ready == true) { connection.chooseLookup(null); onPicked() },
            ) { Text(translate("Original")) }
        }
        items(item?.candidates.orEmpty(), key = { it.id }) { candidate ->
            ListItem(supportingContent = { Text(candidate.detail) },
                trailingContent = { Text(when (candidate.kind) {
                    MetadataMatchKind.RECORDING -> translate("Recording")
                    MetadataMatchKind.RELEASE -> translate("Release")
                    MetadataMatchKind.RELEASE_GROUP -> translate("Release group")
                    MetadataMatchKind.ARTIST -> translate("Artist")
                }, style = MaterialTheme.typography.labelSmall) },
                colors = ListItemDefaults.colors(containerColor = if (item?.selected == candidate.id)
                    MaterialTheme.colorScheme.secondaryContainer else Color.Transparent),
                modifier = Modifier.clickable(enabled = editable) { connection.chooseLookup(candidate); onPicked() },
            ) { Text(candidate.title) }
        }
    }
}

/** What the picked match changes: Only fill missing information over each field's Original and Suggested. */
@Composable
private fun ColumnScope.LookupComparison(connection: MetadataConnection, editable: Boolean) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Checkbox(connection.lookupFillMissing, connection::updateLookupFillMissing, enabled = editable)
        Text(translate("Only fill missing information"))
    }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(translate("Original"), Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
        Text(translate("Suggested"), Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
    }
    LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        items(connection.lookupItem?.fields.orEmpty().filter { it.original.isNotEmpty() || it.suggested.isNotEmpty() }, key = { it.label }) { field ->
            Column {
                Text(field.label, style = MaterialTheme.typography.labelMedium)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(field.original, Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
                    Text(field.suggested, Modifier.weight(1f), color = if (field.changed)
                        MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface)
                }
            }
        }
    }
}
