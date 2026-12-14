package app.rufin.rufin.browse

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.rufin.rufin.app.RufinConnection
import app.rufin.rufin.core.translate
import app.rufin.rufin.player.PlayerConnection
import app.rufin.rufin.player.PlayerIconButton
import app.rufin.rufin.settings.SettingsGroup
import app.rufin.rufin.settings.SettingsRow
import app.rufin.rufin.settings.SettingsSwitch
import app.rufin.rufin.settings.settingsTextFieldColors
import app.rufin.rufin.shared.library.MemberSelection
import app.rufin.rufin.shared.library.PlaylistFolderMember
import app.rufin.rufin.shared.rufin_core.addToPlaylistFolder
import app.rufin.rufin.shared.rufin_core.createPlaylist
import app.rufin.rufin.shared.rufin_core.updatePlaylist
import app.rufin.rufin.shared.sources.*
import app.rufin.rufin.ui.RufinIcon
import app.rufin.rufin.ui.RufinSheet

/** What a server's smart playlist editor edits: a playlist of the server, or a new one made on it. */
internal sealed interface ServerSmartTarget {
    val name: String
    /** Public as the server has it, or none where it has no such choice. */
    val public: Boolean?
    data class Edit(val playlist: Long, override val name: String, override val public: Boolean?) : ServerSmartTarget
    data class Create(val sourceId: String, override val name: String, override val public: Boolean?, val folder: Long?) : ServerSmartTarget
}

/** The editor to open: what it edits and the server's rules and vocabulary. */
internal class ServerSmartOpening(val target: ServerSmartTarget, val smart: ServerSmartPlaylist)

/** A rule or a group of the list being edited, with an id that keys its card. */
private sealed interface ServerPart { val id: Int }
private data class ServerRulePart(override val id: Int, val rule: ServerRule) : ServerPart
private data class ServerGroupPart(override val id: Int, val any: Boolean, val members: List<ServerPart>) : ServerPart

private fun ServerPart.node(): ServerRuleNode = when (this) {
    is ServerRulePart -> ServerRuleNode.Rule(rule)
    is ServerGroupPart -> ServerRuleNode.Group(ServerRuleGroup(any, members.map { it.node() }))
}

/** The value a rule of `kind` starts with, as the server's model starts it. */
private fun firstValue(kind: RuleValueKind): RuleValue = when (kind) {
    RuleValueKind.NONE -> RuleValue.None
    RuleValueKind.TEXT -> RuleValue.Text("")
    RuleValueKind.NUMBER -> RuleValue.Number(0.0)
    RuleValueKind.NUMBER_RANGE -> RuleValue.NumberRange(0.0, 0.0)
    RuleValueKind.DATE -> RuleValue.Date("")
    RuleValueKind.DATE_RANGE -> RuleValue.DateRange("", "")
    RuleValueKind.BOOL -> RuleValue.Bool(true)
    RuleValueKind.DAYS -> RuleValue.Number(30.0)
    RuleValueKind.PERIOD -> RuleValue.Period(30u, PeriodUnit.DAYS)
    RuleValueKind.CHOICE -> RuleValue.Choice("")
}

private fun periodTitle(unit: PeriodUnit) = translate(when (unit) {
    PeriodUnit.DAYS -> "days"
    PeriodUnit.WEEKS -> "weeks"
    PeriodUnit.MONTHS -> "months"
    PeriodUnit.YEARS -> "years"
})

/** The editor of a server's smart playlist: Rufin's smart playlist sheet, showing the rules in the server's own
 *  fields, groups, sorts and limit. Save writes them to the server with the name, Public and the picture, as the
 *  playlist's other edits are; the server picks the tracks. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ServerSmartPlaylistEditor(model: RufinConnection, browse: BrowseConnection, player: PlayerConnection,
    opening: ServerSmartOpening, onDismiss: () -> Unit) {
    val library = browse.library ?: return
    val catalog = opening.smart.catalog
    val target = opening.target
    val saved = opening.smart.rules
    val editable = opening.smart.editable
    var name by remember { mutableStateOf(target.name) }
    var public by remember { mutableStateOf(target.public) }
    var nextId by remember { mutableIntStateOf(0) }
    fun partOf(node: ServerRuleNode): ServerPart = when (node) {
        is ServerRuleNode.Rule -> ServerRulePart(nextId++, node.v1)
        is ServerRuleNode.Group -> ServerGroupPart(nextId++, node.v1.any, node.v1.members.map(::partOf))
    }
    var any by remember { mutableStateOf(saved.root.any) }
    var parts by remember { mutableStateOf(saved.root.members.map(::partOf)) }
    var sorts by remember { mutableStateOf(saved.sort) }
    var limit by remember { mutableStateOf(when (val limit = saved.limit) {
        is ServerLimit.Tracks -> limit.v1.toString()
        is ServerLimit.Percent -> limit.v1.toString()
        null -> ""
    }) }
    var percent by remember { mutableStateOf(saved.limit is ServerLimit.Percent) }
    val limitValue: ServerLimit? = limit.trim().toUIntOrNull()?.takeIf { it > 0u }?.let { count ->
        if (percent && catalog.limitsByPercent) count.takeIf { it <= 100u }?.let { ServerLimit.Percent(it.toUByte()) }
        else ServerLimit.Tracks(count)
    }
    val validLimit = limit.isBlank() || limitValue != null
    val edited = ServerSmartRules(ServerRuleGroup(any, parts.map { it.node() }), sorts, limitValue, saved.server)
    val picture = remember { PictureEdit() }
    var busy by remember { mutableStateOf(false) }
    fun act(work: suspend () -> Unit) = model.runAction { busy = true; try { work() } finally { busy = false } }
    val chooseImage = rememberPictureChooser(library, picture, ::act)
    val edit = target as? ServerSmartTarget.Edit
    LaunchedEffect(edit?.playlist) { edit?.let { picture.editing = library.playlistArtworkEditing(it.playlist) } }
    DisposableEffect(Unit) { onDispose { picture.clear() } }
    fun newRule(): ServerRulePart {
        val field = catalog.fields.first()
        val operator = field.operators.first()
        return ServerRulePart(nextId++, ServerRule(field.key, operator.key, firstValue(operator.value)))
    }
    fun save() = act {
        val source = model.sourceOwner ?: error(translate("The connection no longer exists"))
        when (target) {
            is ServerSmartTarget.Edit -> updatePlaylist(source, target.playlist, name.trim().takeIf { it != target.name },
                public?.takeIf { it != target.public }, picture.change, edited.takeIf { it != saved })
            is ServerSmartTarget.Create -> MemberSelection.fromUris(emptyList()).use { selection ->
                createPlaylist(source, target.sourceId, name.trim(), selection, public, edited)?.let { created ->
                    target.folder?.let { folder -> created.playlistKey?.let { key ->
                        addToPlaylistFolder(source, listOf(PlaylistFolderMember.Playlist(key)), folder)
                    } }
                    created.settingsError?.let { error(it) }
                }
            }
        }
        onDismiss()
    }

    RufinSheet(onDismissRequest = onDismiss, sheetState = rememberBottomSheetState(SheetValue.Hidden, setOf(SheetValue.Hidden, SheetValue.Expanded))) {
        Row(Modifier.fillMaxWidth().padding(start = 24.dp, end = 16.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Column(Modifier.weight(1f)) {
                Text(translate(if (edit == null) "New Smart Playlist" else "Edit Smart Playlist"), style = MaterialTheme.typography.titleLarge)
                Text(if (editable) when (opening.smart.server) {
                    SmartServer.NAVIDROME -> "Navidrome"
                    SmartServer.PLEX -> "Plex"
                } else translate("The server reads these rules from a file"),
                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Button(::save, enabled = name.isNotBlank() && validLimit && !busy && model.pendingActions == 0) {
                Text(translate(if (edit == null) "Create" else "Save"))
            }
        }
        Column(Modifier.fillMaxWidth().imePadding().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)) {
            if (edit != null) PictureEditor(picture, !busy, chooseImage, cover = { BindingCover(it, player, 220.dp) }) {
                FilledTonalButton({ act { library.regeneratePlaylistArtwork(edit.playlist)?.let { picture.set(it) } } }, enabled = !busy) {
                    Text(translate("Regenerate"))
                }
                FilledTonalButton(picture::remove, enabled = !busy && picture.hasImage) { Text(translate("Remove")) }
            }
            OutlinedTextField(name, { name = it }, label = { Text(translate("Playlist name")) }, modifier = Modifier.fillMaxWidth(), singleLine = true)
            Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(translate("Match"))
                    ServerMatchChoice(any, capitalized = false, editable) { any = it }
                    Text(translate("of these rules"))
                }
                ServerParts(parts, catalog, editable, ::newRule, { nextId++ }) { parts = it }
                if (editable) Row(Modifier.offset(x = (-8).dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    ServerAddButton("Add rule") { parts = parts + newRule() }
                    ServerAddButton("Add group") { parts = parts + ServerGroupPart(nextId++, false, listOf(newRule())) }
                }
            }
            SettingsGroup(translate("Order")) {
                sorts.forEachIndexed { index, sort ->
                    ServerSortRow(index, sort, catalog, editable, { changed -> sorts = sorts.toMutableList().also { it[index] = changed } }) {
                        sorts = sorts.filterIndexed { at, _ -> at != index }
                    }
                }
                if (editable) ServerAddButton("Add sort") { sorts = sorts + ServerSort(catalog.sorts.first().key, false) }
            }
            // The limit and Public are a list of their own, under the sorts, so Add sort ends what it adds to.
            SettingsGroup {
                SettingsRow(translate("Limit"), trailing = {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(limit, { limit = it }, Modifier.width(112.dp), singleLine = true, isError = !validLimit, enabled = editable,
                            placeholder = { Text(translate("No limit")) }, colors = settingsTextFieldColors(),
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
                        if (catalog.limitsByPercent) ServerMenuButton(translate(if (percent) "percent" else "tracks"), editable) { close ->
                            listOf(false to "tracks", true to "percent").forEach { (choice, title) ->
                                DropdownMenuItem(text = { Text(translate(title)) }, onClick = { percent = choice; close() })
                            }
                        }
                    }
                })
                public?.let { visible -> SettingsSwitch(translate("Public"), visible) { public = it } }
            }
        }
    }
}

/** The rules and groups of a list, each changed or removed in place. */
@Composable
private fun ServerParts(parts: List<ServerPart>, catalog: ServerSmartCatalog, editable: Boolean, newRule: () -> ServerRulePart,
    nextId: () -> Int, change: (List<ServerPart>) -> Unit) {
    parts.forEach { part -> key(part.id) {
        fun replace(changed: ServerPart?) = change(parts.mapNotNull { if (it.id == part.id) changed else it })
        when (part) {
            is ServerRulePart -> ServerRuleCard(part.rule, catalog, editable, { replace(part.copy(rule = it)) }) { replace(null) }
            is ServerGroupPart -> Surface(color = MaterialTheme.colorScheme.surfaceContainerHigh, shape = RoundedCornerShape(16.dp)) {
                Column(Modifier.fillMaxWidth().padding(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(Modifier.padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        ServerMatchChoice(part.any, capitalized = true, editable) { replace(part.copy(any = it)) }
                        Text(translate("of these"), Modifier.weight(1f))
                        if (editable) PlayerIconButton("rufin-user-trash-symbolic", "Remove", { replace(null) })
                    }
                    ServerParts(part.members, catalog, editable, newRule, nextId) { replace(part.copy(members = it)) }
                    if (editable) Row(Modifier.offset(x = (-8).dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        ServerAddButton("Add rule") { replace(part.copy(members = part.members + newRule())) }
                        ServerAddButton("Add group") {
                            replace(part.copy(members = part.members + ServerGroupPart(nextId(), false, listOf(newRule()))))
                        }
                    }
                }
            }
        }
    } }
}

@Composable
private fun ServerAddButton(label: String, add: () -> Unit) {
    TextButton(add) {
        RufinIcon("rufin-list-add-symbolic", null, Modifier.size(18.dp))
        Spacer(Modifier.width(8.dp))
        Text(translate(label))
    }
}

@Composable
private fun ServerMatchChoice(any: Boolean, capitalized: Boolean, enabled: Boolean, choose: (Boolean) -> Unit) {
    // A group's header starts with the choice, so it has its own capitalized strings, as on GTK.
    fun title(option: Boolean) = translate(when {
        !capitalized -> if (option) "any" else "all"
        option -> "Any"
        else -> "All"
    })
    var open by remember { mutableStateOf(false) }
    Box {
        FilledTonalButton({ open = true }, Modifier.height(32.dp), enabled = enabled, contentPadding = PaddingValues(start = 12.dp, end = 8.dp)) {
            Text(title(any))
            RufinIcon("rufin-pan-down-symbolic", null, Modifier.padding(start = 4.dp).size(14.dp))
        }
        DropdownMenu(open, { open = false }) {
            listOf(false, true).forEach { option -> DropdownMenuItem(text = { Text(title(option)) }, onClick = { choose(option); open = false }) }
        }
    }
}

/** Sort by, or Then by after the first: the field, its direction and remove. */
@Composable
private fun ServerSortRow(index: Int, sort: ServerSort, catalog: ServerSmartCatalog, enabled: Boolean, change: (ServerSort) -> Unit, remove: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    @Composable
    fun Item(title: String, selected: Boolean, pick: () -> Unit) = DropdownMenuItem(text = { Text(title) },
        leadingIcon = { if (selected) RufinIcon("rufin-object-select-symbolic", null, Modifier.size(18.dp)) else Spacer(Modifier.size(18.dp)) },
        onClick = { pick(); open = false })
    val random = sort.field == "random"
    val title = catalog.sorts.firstOrNull { it.key == sort.field }?.title ?: sort.field
    Box {
        SettingsRow(translate(if (index == 0) "Sort by" else "Then by"),
            summary = title + if (random) "" else ", " + translate(if (sort.descending) "Descending" else "Ascending"),
            trailing = { if (enabled) PlayerIconButton("rufin-user-trash-symbolic", "Remove sort", remove) },
            modifier = Modifier.clickable(enabled = enabled) { open = true })
        DropdownMenu(open, { open = false }) {
            if (!random) {
                Item(translate("Ascending"), !sort.descending) { change(sort.copy(descending = false)) }
                Item(translate("Descending"), sort.descending) { change(sort.copy(descending = true)) }
                HorizontalDivider()
            }
            catalog.sorts.forEach { option -> Item(option.title, option.key == sort.field) { change(sort.copy(field = option.key)) } }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ServerRuleCard(rule: ServerRule, catalog: ServerSmartCatalog, editable: Boolean, change: (ServerRule) -> Unit, remove: () -> Unit) {
    val field = catalog.fields.firstOrNull { it.key == rule.field }
    val operator = field?.operators?.firstOrNull { it.key == rule.operator }
    OutlinedCard(Modifier.fillMaxWidth(), colors = CardDefaults.outlinedCardColors(containerColor = Color.Transparent)) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ServerFieldMenu(field?.title ?: rule.field, catalog, editable, Modifier.weight(1f)) { chosen ->
                    val first = chosen.operators.first()
                    change(ServerRule(chosen.key, first.key, firstValue(first.value)))
                }
                ServerMenuField(translate("Condition"), operator?.title ?: rule.operator, editable, Modifier.weight(1f)) { close ->
                    field?.operators?.forEach { option ->
                        DropdownMenuItem(text = { Text(option.title) }, onClick = {
                            close()
                            val kept = operator?.value == option.value
                            change(rule.copy(operator = option.key, value = if (kept) rule.value else firstValue(option.value)))
                        })
                    }
                }
                if (editable) PlayerIconButton("rufin-user-trash-symbolic", "Remove", remove)
            }
            key(rule.field, rule.operator) { ServerRuleValue(rule, field, operator?.value ?: RuleValueKind.NONE, editable, change) }
        }
    }
}

@Composable
private fun ServerRuleValue(rule: ServerRule, field: RuleField?, kind: RuleValueKind, enabled: Boolean, change: (ServerRule) -> Unit) {
    val title = field?.title ?: rule.field
    fun set(value: RuleValue) = change(rule.copy(value = value))
    val units = field?.starUnits?.toInt()
    // A rating is picked as stars, as everywhere a rating is; `units` of the server's are one star.
    @Composable
    fun Stars(value: Double, store: (Double) -> Unit) = MenuRating((value * 2 / units!!).toInt().coerceIn(0, 10).toUByte(), units >= 2, enabled,
        Modifier.fillMaxWidth()) { store((it?.toInt() ?: 0) * units / 2.0) }
    @Composable
    fun Field(text: String, label: String, store: (String) -> Unit, placeholder: String? = null) =
        OutlinedTextField(text, store, label = { Text(label) }, placeholder = placeholder?.let { { Text(it) } }, singleLine = true,
            enabled = enabled, modifier = Modifier.fillMaxWidth())
    when (val value = rule.value) {
        is RuleValue.Text -> Field(value.v1, title, { set(RuleValue.Text(it)) })
        is RuleValue.Number -> if (units != null) Stars(value.v1) { set(RuleValue.Number(it)) }
            else ServerNumber(if (kind == RuleValueKind.DAYS) translate("days") else title, value.v1, enabled) { set(RuleValue.Number(it)) }
        is RuleValue.NumberRange -> if (units != null) {
            Stars(value.min) { set(value.copy(min = it)) }
            Text(translate("to"))
            Stars(value.max) { set(value.copy(max = it)) }
        } else {
            ServerNumber(translate("Minimum"), value.min, enabled) { set(value.copy(min = it)) }
            ServerNumber(translate("Maximum"), value.max, enabled) { set(value.copy(max = it)) }
        }
        is RuleValue.Date -> Field(value.v1, translate("Date"), { set(RuleValue.Date(it)) }, "YYYY-MM-DD")
        is RuleValue.DateRange -> {
            Field(value.start, translate("Date"), { set(value.copy(start = it)) }, "YYYY-MM-DD")
            Text(translate("to"))
            Field(value.end, translate("Date"), { set(value.copy(end = it)) }, "YYYY-MM-DD")
        }
        is RuleValue.Bool -> Row(Modifier.fillMaxWidth().padding(start = 2.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(title, Modifier.weight(1f))
            Switch(value.v1, { set(RuleValue.Bool(it)) }, enabled = enabled)
        }
        is RuleValue.Period -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.weight(1f)) {
                ServerNumber(title, value.count.toDouble(), enabled) { set(value.copy(count = it.toLong().coerceAtLeast(1).toUInt())) }
            }
            ServerMenuField(translate("Unit"), periodTitle(value.unit), enabled, Modifier.weight(1f)) { close ->
                PeriodUnit.entries.forEach { unit ->
                    DropdownMenuItem(text = { Text(periodTitle(unit)) }, onClick = { close(); set(value.copy(unit = unit)) })
                }
            }
        }
        is RuleValue.Choice -> {
            val choices = field?.choices.orEmpty()
            // A rule with none yet takes the first; a saved one the server no longer lists shows its key.
            LaunchedEffect(Unit) { if (value.v1.isEmpty()) choices.firstOrNull()?.let { set(RuleValue.Choice(it.key)) } }
            ServerMenuField(title, choices.firstOrNull { it.key == value.v1 }?.title ?: value.v1, enabled, Modifier.fillMaxWidth()) { close ->
                choices.forEach { choice -> DropdownMenuItem(text = { Text(choice.title) }, onClick = { close(); set(RuleValue.Choice(choice.key)) }) }
            }
        }
        RuleValue.None -> Unit
    }
}

@Composable
private fun ServerNumber(label: String, value: Double, enabled: Boolean, change: (Double) -> Unit) {
    var text by remember { mutableStateOf(value.toBigDecimal().stripTrailingZeros().toPlainString()) }
    OutlinedTextField(text, {
        text = it
        it.trim().toDoubleOrNull()?.let(change)
    }, label = { Text(label) }, isError = text.trim().toDoubleOrNull() == null, singleLine = true, enabled = enabled,
        modifier = Modifier.fillMaxWidth(), keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal))
}

/** A read-only field that opens a menu of choices. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ServerMenuField(label: String, value: String, enabled: Boolean, modifier: Modifier,
    content: @Composable ColumnScope.(close: () -> Unit) -> Unit) {
    var expanded by remember { mutableStateOf(false) }
    ExposedDropdownMenuBox(expanded, { expanded = it && enabled }, modifier) {
        OutlinedTextField(value, {}, Modifier.menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable).fillMaxWidth(),
            readOnly = true, singleLine = true, enabled = enabled, label = { Text(label) }, textStyle = MaterialTheme.typography.bodyMedium,
            trailingIcon = { RufinIcon("rufin-pan-down-symbolic", null, Modifier.size(16.dp)) })
        ExposedDropdownMenu(expanded, { expanded = false }, matchAnchorWidth = false) { content { expanded = false } }
    }
}

/** The server's fields under their sections, found by typing as on GTK: the server may offer many. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ServerFieldMenu(value: String, catalog: ServerSmartCatalog, enabled: Boolean, modifier: Modifier, choose: (RuleField) -> Unit) {
    ServerMenuField(translate("Field"), value, enabled, modifier) { close ->
        var search by remember { mutableStateOf("") }
        OutlinedTextField(search, { search = it }, Modifier.padding(horizontal = 12.dp).width(240.dp), singleLine = true,
            placeholder = { Text(translate("Search")) }, colors = settingsTextFieldColors())
        catalog.fields.filter { it.title.contains(search.trim(), ignoreCase = true) }.groupBy { it.section }.forEach { (section, fields) ->
            if (section.isNotEmpty()) Text(section, Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
            fields.forEach { field -> DropdownMenuItem(text = { Text(field.title) }, onClick = { close(); choose(field) }) }
        }
    }
}

/** A button that opens a menu, as the limit's unit. */
@Composable
private fun ServerMenuButton(label: String, enabled: Boolean, content: @Composable ColumnScope.(close: () -> Unit) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        TextButton({ open = true }, enabled = enabled) {
            Text(label)
            RufinIcon("rufin-pan-down-symbolic", null, Modifier.padding(start = 4.dp).size(14.dp))
        }
        DropdownMenu(open, { open = false }) { content { open = false } }
    }
}
