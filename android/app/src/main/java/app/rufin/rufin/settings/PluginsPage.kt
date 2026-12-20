package app.rufin.rufin.settings

import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Process
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.viewModelScope
import app.rufin.rufin.app.RufinConnection
import app.rufin.rufin.core.AndroidPlugins
import app.rufin.rufin.core.translate
import app.rufin.rufin.shared.rufin_core.ProviderRow
import app.rufin.rufin.shared.rufin_core.PluginAnswer
import app.rufin.rufin.shared.rufin_core.PluginChoice
import app.rufin.rufin.shared.rufin_core.PluginField
import app.rufin.rufin.shared.rufin_core.PluginFieldKind
import app.rufin.rufin.shared.rufin_core.PluginFormValue
import app.rufin.rufin.shared.rufin_core.PluginJob
import app.rufin.rufin.shared.rufin_core.PluginListEntry
import app.rufin.rufin.shared.rufin_core.PluginOfferRow
import app.rufin.rufin.shared.rufin_core.PluginSubmission
import app.rufin.rufin.shared.rufin_core.PluginTag
import app.rufin.rufin.shared.rufin_core.PluginPair
import app.rufin.rufin.shared.rufin_core.PluginScrobblerRow
import app.rufin.rufin.shared.rufin_core.PluginRow
import app.rufin.rufin.shared.rufin_core.PluginSignIn
import app.rufin.rufin.shared.rufin_core.PluginSignInStep
import app.rufin.rufin.shared.rufin_core.PluginSourceRow
import app.rufin.rufin.shared.rufin_core.PluginValue
import app.rufin.rufin.shared.rufin_core.allowPluginsText
import app.rufin.rufin.sources.SourceTextField
import app.rufin.rufin.ui.ChoiceChip
import app.rufin.rufin.ui.ErrorNotice
import app.rufin.rufin.ui.PageLoading
import app.rufin.rufin.ui.RufinIcon
import app.rufin.rufin.ui.SearchField
import app.rufin.rufin.ui.clockText
import app.rufin.rufin.ui.userMessage
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.roundToLong

/** A plugin's sign-in as its dialog shows it. */
internal class PluginSigning(val id: String, val name: String, val session: PluginSignIn) {
    /** What its script asks for now. */
    var step by mutableStateOf<PluginSignInStep>(PluginSignInStep.Working)
    /** What the person changed in the form that shows, by the field's key. */
    val values = mutableStateMapOf<String, PluginValue>()
}

/** Plugins as Settings shows them: core's page, what the sources offer, and the actions on both. It outlives the
 *  pages, so what one of them starts shows on the others. */
internal class PluginsConnection(private val connection: RufinConnection) {
    /** Core's plugins while the runtime is up. */
    var bridge by mutableStateOf<AndroidPlugins?>(null)
        private set
    /** The Plugins page as it was last read; a page that shows plugins keeps it current with [FollowPlugins]. */
    var page by mutableStateOf<app.rufin.rufin.shared.rufin_core.PluginsPage?>(null)
        private set
    private var reads by mutableIntStateOf(0)
    /** Whether the sources are being read. */
    val reading get() = reads > 0
    /** The plugin being installed, updated or removed. */
    var working by mutableStateOf<String?>(null)
        private set
    /** The sign-in the person follows in its dialog. Its session is live for as long as it is here. */
    var signing by mutableStateOf<PluginSigning?>(null)
        private set

    /** Takes core's plugins once the runtime is up, and gives them back, with what was read, once it is down. A
     *  sign-in that shows stops with them. */
    fun attach(plugins: AndroidPlugins?) {
        bridge = plugins
        if (plugins == null) {
            page = null
            stopSignIn()
        }
    }

    /** Reads the pages, and again whenever plugins change without the person's doing, until cancelled. */
    suspend fun follow() {
        val plugins = bridge ?: return
        try {
            // The revision is taken before the read, so a change during it is read again.
            var seen = plugins.revision()
            while (true) {
                read()
                seen = withContext(Dispatchers.Default) { plugins.changed(seen) }
            }
        } catch (cancelled: CancellationException) { throw cancelled }
        catch (error: Exception) { connection.showFeedback(error) }
    }

    private suspend fun read() {
        val plugins = bridge ?: return
        page = withContext(Dispatchers.IO) { plugins.page() }
    }

    /** A provider order's providers, as `rows` reads them: Rufin's own, then the ones plugins that are on add. */
    fun providers(rows: AndroidPlugins.() -> List<ProviderRow>): List<ProviderRow> = bridge?.rows().orEmpty()

    /** The scrobblers plugins add, as Integrations lists them under Scrobbling. */
    fun scrobblers(): List<PluginScrobblerRow> = bridge?.scrobblerRows().orEmpty()

    /** The Plugins page as it is now, for what reads it once, such as Settings' search. */
    fun pageNow() = bridge?.page()

    /** Runs `action`, on the plugin `id` where it is one's, and reads the pages again. A failure is the caller's
     *  to show. */
    suspend fun run(id: String? = null, action: suspend AndroidPlugins.() -> Unit) {
        val plugins = checkNotNull(bridge)
        if (id != null) working = id
        try { withContext(Dispatchers.IO) { plugins.action() } }
        finally {
            if (id != null) working = null
            read()
        }
    }

    /** Runs `action` as [run] does, then `then`. A failure shows as the app's other failed actions do, and
     *  leaves `then` out. */
    fun act(id: String? = null, then: () -> Unit = {}, action: suspend AndroidPlugins.() -> Unit) = connection.runAction {
        run(id, action)
        then()
    }

    /** Presses a button of the plugin `id`'s settings. What it answers, and a failure, show as the app's toast. */
    fun press(id: String, key: String) = connection.runAction {
        var answer: PluginAnswer? = null
        run(id) { answer = press(id, key) }
        answer?.let { connection.showAnswer(it) }
    }

    /** Reads the sources, which also updates what is kept current. */
    suspend fun readSources() {
        reads++
        try { run { refresh() } } finally { reads-- }
    }

    /** Starts `plugin`'s sign-in, in place of one that shows, and follows it to its end: each step its script asks
     *  for shows in the dialog, a browser step opens its address once, and what it failed with shows as the app's
     *  toast. One the person stopped is followed to its end too, and shows nothing more but that. */
    fun signIn(plugin: PluginRow) {
        val plugins = checkNotNull(bridge)
        stopSignIn()
        connection.viewModelScope.launch {
            try {
                val session = plugins.signIn(plugin.id)
                val started = PluginSigning(plugin.id, plugin.name, session)
                signing = started
                try {
                    var opened: String? = null
                    while (true) {
                        val step = withContext(Dispatchers.Default) { session.next() }
                        if (step is PluginSignInStep.Done) {
                            step.error?.let { connection.showFeedback(it) }
                            break
                        }
                        if (signing !== started) continue
                        if (step is PluginSignInStep.Form) started.values.clear()
                        started.step = step
                        if (step is PluginSignInStep.Browser && step.url != opened) {
                            opened = step.url
                            open(step.url)
                        }
                    }
                } finally {
                    if (signing === started) signing = null
                    session.destroy()
                }
            } catch (cancelled: CancellationException) { throw cancelled }
            catch (error: Exception) { connection.showFeedback(error) }
        }
    }

    /** Sends the form that shows with what the person changed in it; core keeps the fields left alone as the form
     *  showed them. The dialog waits for what the script asks next. */
    fun answerSignIn() {
        val shown = signing ?: return
        val values = shown.values.map { (key, value) -> PluginFormValue(key, value) }
        shown.step = PluginSignInStep.Working
        shown.session.answer(values)
    }

    /** Stops the sign-in that shows: its dialog closes, and its script learns of it where it waits. */
    fun stopSignIn() {
        signing?.session?.cancel()
        signing = null
    }

    /** Opens an address a sign-in gives, as the one a plugin's action answers is opened. */
    fun open(url: String) = connection.showAnswer(PluginAnswer(notice = null, open = url, copy = null))

    /** Copies the code a sign-in shows, as the text a plugin's action answers is copied. */
    fun copy(code: String) = connection.showAnswer(PluginAnswer(notice = null, open = null, copy = code))

    /** Reads what Submit shows for the plugin `id`, from a folder source, and hands it to `show`. A failure shows as
     *  the app's other failed actions do. */
    fun submit(id: String, show: (PluginSubmission) -> Unit) = connection.runAction {
        show(withContext(Dispatchers.IO) { checkNotNull(bridge).submission(id) })
    }
}

/** Keeps what `plugins` shows current while the caller is on screen: read as it opens, and again with every
 *  change. */
@Composable
internal fun FollowPlugins(plugins: PluginsConnection) {
    LaunchedEffect(plugins, plugins.bridge) { plugins.follow() }
}

/** What needs plugins allowed on this device waits for that: the returned function runs it at once while they
 *  are, and otherwise asks first, where Allow allows them before it runs. Cancel leaves them off and it unrun. */
@Composable
private fun allowedFirst(plugins: PluginsConnection): (() -> Unit) -> Unit {
    var waiting by remember { mutableStateOf<(() -> Unit)?>(null) }
    waiting?.let { then ->
        val texts = remember { allowPluginsText() }
        var understood by remember { mutableStateOf(false) }
        AlertDialog(onDismissRequest = { waiting = null }, title = { Text(texts.heading) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    texts.paragraphs.forEach { Text(it) }
                    SettingsRow(texts.understood, leading = { Checkbox(understood, null) },
                        modifier = Modifier.toggleable(understood, role = Role.Checkbox) { understood = it })
                }
            },
            confirmButton = {
                TextButton({ waiting = null; plugins.act(then = then) { setAllowed(true) } }, enabled = understood) { Text(translate("Allow")) }
            },
            dismissButton = { TextButton({ waiting = null }) { Text(translate("Cancel")) } })
    }
    return { then -> if (plugins.page?.allowed == true) then() else waiting = then }
}

/** A small tag beside a name: the source a plugin came from. */
@Composable
private fun PluginTag(text: String) {
    val colors = MaterialTheme.colorScheme
    Text(text, Modifier.widthIn(max = 160.dp).clip(RoundedCornerShape(6.dp)).background(colors.surfaceContainerHighest)
        .padding(horizontal = 6.dp, vertical = 2.dp),
        color = colors.onSurfaceVariant, style = MaterialTheme.typography.labelSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
}

/** What follows a plugin's name: the tag core gives it, then its version, once that is known. */
@Composable
private fun PluginTags(tag: String?, version: String) {
    tag?.let { PluginTag(it) }
    if (version.isNotEmpty()) Text(version, style = MaterialTheme.typography.labelMedium.copy(fontFeatureSettings = "tnum"),
        color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** What a plugin is tagged with, as chips that lead nowhere. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PluginTagChips(tags: List<PluginTag>) {
    if (tags.isEmpty()) return
    val colors = MaterialTheme.colorScheme
    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        tags.forEach { tag ->
            Text(tag.name, Modifier.clip(RoundedCornerShape(50)).background(colors.surfaceContainerHighest)
                .padding(horizontal = 11.dp, vertical = 4.dp),
                color = colors.onSurface, style = MaterialTheme.typography.labelMedium, maxLines = 1)
        }
    }
}

/** Whether a plugin's row shows for what was typed and the chip chosen: its name, its summary or one of its
 *  tags' names holds what was typed. */
private fun pluginShows(query: String, chosen: String?, name: String, summary: String, tags: List<PluginTag>): Boolean =
    (chosen == null || tags.any { it.id == chosen }) &&
        settingsSearchMatches("$name $summary ${tags.joinToString(" ") { it.name }}".lowercase(), query)

/** A notice on a Plugins page: what it says, the lines under that, and the button that answers it, where
 *  something does. One that tells of a `failure` is filled as an error. */
@Composable
private fun PluginNotice(heading: String, action: String? = null, lines: List<String> = emptyList(), failure: Boolean = false,
    enabled: Boolean = true, act: () -> Unit = {}) {
    val colors = MaterialTheme.colorScheme
    Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp),
        color = if (failure) colors.errorContainer else colors.surfaceContainerHigh,
        contentColor = if (failure) colors.onErrorContainer else colors.onSurface) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(heading, style = MaterialTheme.typography.titleMedium)
            lines.forEach { Text(it, style = MaterialTheme.typography.bodyMedium) }
            action?.let { Button(act, Modifier.padding(top = 4.dp), enabled = enabled) { Text(it) } }
        }
    }
}

/** Lines a plugin's manifest gives, as a list. */
@Composable
private fun PluginLines(lines: List<String>) {
    lines.forEach { line ->
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("•")
            Text(line)
        }
    }
}

/** Plugins: the sources they come from, the ones Rufin has, and the way to get more. */
@Composable
internal fun PluginsPage(model: RufinConnection, preferences: PreferencesConnection, open: (String) -> Unit) {
    val plugins = preferences.plugins
    FollowPlugins(plugins)
    // What the sources offer is listed here, also before plugins are allowed: they are read each time the page
    // opens, and again once plugins are allowed.
    val known = plugins.page != null
    val allowed = plugins.page?.allowed == true
    LaunchedEffect(known, allowed) { if (known) model.runAction { plugins.readSources() } }
    val page = plugins.page
    if (page == null) { PageLoading(); return }
    val allowedFirst = allowedFirst(plugins)
    val search = rememberTextFieldState()
    var adding by remember { mutableStateOf(false) }
    var opened by remember { mutableStateOf<PluginOfferRow?>(null) }
    // The tag whose chip is chosen: the list shows the plugins it tags.
    var chosenTag by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    SettingsPage {
        if (page.waiting > 0u && !page.allowed) PluginNotice(translate("Plugins are off on this device"), translate("Allow Plugins..."),
            listOf(translate("No plugin is downloaded or run here until you allow plugins."))) { allowedFirst { } }
        SettingsGroup(translate("Sources"), action = {
            if (plugins.reading) Box(Modifier.size(48.dp), contentAlignment = Alignment.Center) {
                CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
            } else IconButton({ model.runAction { plugins.readSources() } }) {
                RufinIcon("rufin-view-refresh-symbolic", translate("Check for updates"))
            }
        }) {
            page.sources.forEach { source -> key(source.id) { SourceRow(source, plugins) } }
            SettingsSwitch(translate("Update automatically"), page.updateAutomatically,
                summary = translate("Keeps installed plugins current from the sources that are on")) { on -> plugins.act { setUpdateAutomatically(on) } }
            SettingsRow(translate("Add Source"), titleColor = MaterialTheme.colorScheme.primary,
                leading = { RufinIcon("rufin-list-add-symbolic", null, Modifier.size(24.dp), MaterialTheme.colorScheme.primary) },
                modifier = Modifier.clickable { allowedFirst { adding = true } })
        }
        // The installed plugins, the ones that are on first, then what the sources offer. Until plugins are allowed
        // here every row shows as off, and switching one on asks first.
        SettingsGroup(translate("Plugins")) {
            SearchField(search, Modifier.fillMaxWidth().padding(vertical = 8.dp), translate("Search plugins"))
            if (page.tags.none { it.id == chosenTag }) chosenTag = null
            if (page.tags.isNotEmpty()) TagChips(page.tags, chosenTag) { chosenTag = if (chosenTag == it) null else it }
            val query = search.text.toString()
            val shown = page.plugins.filter { pluginShows(query, chosenTag, it.name, it.summary, it.tags) }
            val offered = page.offered.filter { pluginShows(query, chosenTag, it.name, it.summary, it.tags) }
            if (shown.isEmpty() && offered.isEmpty())
                SettingsRow(translate(if (query.isBlank() && chosenTag == null) "No plugins offered" else "No results"))
            shown.forEach { row -> key(row.id) { PluginListRow(row, plugins, open, allowedFirst) } }
            offered.forEach { offer -> key(offer.source, offer.id) {
                // Switched on, it opens to be installed, once plugins are allowed here. One for a newer Rufin cannot be.
                val opens = { allowedFirst { opened = offer } }
                SettingsRow(offer.name, summary = (offer.needs ?: offer.summary).ifEmpty { null },
                    tags = { PluginTags(offer.tag, offer.version) },
                    trailing = {
                        if (plugins.working == offer.id) CircularProgressIndicator(Modifier.padding(horizontal = 12.dp).size(20.dp), strokeWidth = 2.dp)
                        else Switch(false, { opens() }, Modifier.semantics { contentDescription = offer.name }, enabled = offer.needs == null)
                    },
                    modifier = Modifier.alpha(if (page.allowed) 1f else .38f).clickable { opens() })
            } }
        }
    }
    opened?.let { offer -> OfferDialog(offer, preferences, { opened = null }) {
        opened = null
        allowedFirst { plugins.act(offer.id) { install(offer.source, offer.id) } }
    } }
    if (adding) {
        var address by remember { mutableStateOf("") }
        var busy by remember { mutableStateOf(false) }
        var failure by remember { mutableStateOf<Throwable?>(null) }
        // The dialog stays, with what was typed, until the source is read and added: a failure shows in it,
        // where the keyboard does not cover it.
        AlertDialog(onDismissRequest = { if (!busy) adding = false }, title = { Text(translate("Add Source")) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    Text(translate("A source lists plugins."))
                    SourceTextField("Catalog address", address, { address = it }, enabled = !busy)
                    if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                    failure?.let { ErrorNotice(it) }
                }
            },
            confirmButton = {
                TextButton({
                    scope.launch {
                        busy = true
                        failure = null
                        try {
                            plugins.run { addSource(address.trim()) }
                            adding = false
                        } catch (cancelled: CancellationException) { throw cancelled }
                        catch (error: Exception) { failure = error }
                        finally { busy = false }
                    }
                }, enabled = address.isNotBlank() && !busy) { Text(translate("Add")) }
            },
            dismissButton = { TextButton({ adding = false }, enabled = !busy) { Text(translate("Cancel")) } })
    }
}

/** A source: its name, how it stands or why it could not be read, the way to remove one the person added, and
 *  its switch. */
@Composable
private fun SourceRow(source: PluginSourceRow, plugins: PluginsConnection) {
    SettingsRow(source.name, summary = source.failure ?: source.subtitle,
        summaryColor = if (source.failure != null) MaterialTheme.colorScheme.error else Color.Unspecified,
        // Rufin's plugin repository has no switch: it is in use once plugins are allowed.
        trailing = if (!source.added) null else ({
            Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton({ plugins.act { removeSource(source.id) } }) {
                    RufinIcon("rufin-user-trash-symbolic", translate("Remove Source"))
                }
                Switch(source.on, null)
            }
        }),
        modifier = if (!source.added) Modifier else Modifier.toggleable(source.on, role = Role.Switch) { on ->
            plugins.act { setSourceOn(source.id, on) }
        })
}

/** The chips of the tags the listed plugins have; the chosen one keeps the list to its plugins. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TagChips(tags: List<PluginTag>, chosen: String?, choose: (String) -> Unit) {
    FlowRow(Modifier.fillMaxWidth().padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        tags.forEach { tag -> ChoiceChip(tag.id == chosen, { choose(tag.id) }, label = { Text(tag.name) }) }
    }
}

/** A plugin in the list: its name, where it is from, what it is or needs, and its switch. The row opens its page.
 *  Switched on before plugins are allowed here, it asks first. */
@Composable
private fun PluginListRow(row: PluginRow, plugins: PluginsConnection, open: (String) -> Unit, allowedFirst: (() -> Unit) -> Unit) {
    SettingsRow(row.name, summary = row.attention ?: row.notice ?: row.summary.ifEmpty { null },
        summaryColor = when {
            row.attention == null -> Color.Unspecified
            row.stopped != null -> MaterialTheme.colorScheme.error
            else -> warningColor()
        },
        tags = { PluginTags(row.tag, row.version) },
        trailing = {
            Switch(row.on, { on -> if (on && !row.allowed) allowedFirst { plugins.act { setOn(row.id, true) } } else plugins.act { setOn(row.id, on) } },
                Modifier.semantics { contentDescription = row.name })
        },
        // Off, or not allowed here, it is set but not in use.
        modifier = Modifier.alpha(if (row.on && row.allowed) 1f else .38f).clickable { open(row.id) })
}

/** One field of a plugin's settings or of its sign-in's form, as the app's own setting of its kind. Its words are
 *  the plugin's. [set] gets each value the person gives it; a form, which is sent whole, gets what is typed in it
 *  `asTyped`, where a setting waits for the field to be left. */
@Composable
private fun PluginFieldRow(preferences: PreferencesConnection, plugin: PluginRow, field: PluginField, idle: Boolean,
    asTyped: Boolean = false, set: (PluginValue) -> Unit) {
    val plugins = preferences.plugins
    val description = field.description.ifEmpty { null }
    when (val kind = field.kind) {
        is PluginFieldKind.Toggle -> SettingsSwitch(field.label, kind.on, description) { set(PluginValue.Toggle(it)) }
        is PluginFieldKind.Choice -> PreferenceChoice(field.label, kind.chosen, kind.choices.map { it.value to it.label },
            summary = description, segments = kind.segments) { set(PluginValue.Text(it)) }
        is PluginFieldKind.Text -> SettingsText(field.label, kind.text, kind.text.ifBlank { translate("Not set") },
            description = description, placeholder = kind.placeholder.ifEmpty { null }, lines = kind.lines) { set(PluginValue.Text(it)) }
        // A secret is never shown back: its row tells only whether one is kept, and an empty one forgets it.
        is PluginFieldKind.Secret -> SettingsText(field.label, "", translate(if (kind.set) "Set" else "Not set"), secret = true,
            description = description) { set(PluginValue.Text(it)) }
        is PluginFieldKind.Number -> if (kind.slider) SettingsSliderNumber(field.label, kind.value, kind.min..kind.max, kind.step,
            summary = description) { set(PluginValue.Number(it)) }
            // A number that counts in whole steps from a whole one takes no fraction.
            else SettingsNumber(field.label, kind.value, kind.min..kind.max, integer = kind.step % 1.0 == 0.0 && kind.min % 1.0 == 0.0,
                summary = description) { set(PluginValue.Number((it as Number).toDouble())) }
        is PluginFieldKind.Several -> PluginSeveral(field.label, description, kind.choices, kind.chosen) { set(PluginValue.Several(it)) }
        is PluginFieldKind.Duration -> PluginDuration(field.label, description, kind.seconds, kind.max) { set(PluginValue.Number(it)) }
        is PluginFieldKind.Time -> PluginTime(field.label, description, kind.time) { set(PluginValue.Text(it)) }
        is PluginFieldKind.ServerAddress -> SettingsText(field.label, kind.address, kind.address.ifBlank { translate("Not set") },
            description = description, keyboard = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri)) {
            set(PluginValue.Text(it))
        }
        is PluginFieldKind.Folder -> {
            val context = LocalContext.current
            // The folder stays the app's to read and write after a restart.
            val choose = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
                if (uri != null) plugins.act(then = { set(PluginValue.Text(uri.toString())) }) {
                    context.contentResolver.takePersistableUriPermission(uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
                }
            }
            SettingsRow(field.label, summary = kind.shown.ifEmpty { description ?: translate("Not set") },
                modifier = Modifier.clickable { choose.launch(kind.location.takeIf { it.isNotEmpty() }?.let(Uri::parse)) })
        }
        is PluginFieldKind.File -> {
            val context = LocalContext.current
            // The file stays the app's to read after a restart, and to write where its provider lets it.
            val choose = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
                if (uri != null) plugins.act(then = { set(PluginValue.Text(uri.toString())) }) {
                    val resolver = context.contentResolver
                    if (context.checkUriPermission(uri, Process.myPid(), Process.myUid(), Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
                        == PackageManager.PERMISSION_GRANTED) resolver.takePersistableUriPermission(uri,
                        Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
                    else resolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
            }
            SettingsRow(field.label, summary = kind.shown.ifEmpty { description ?: translate("Not set") },
                modifier = Modifier.clickable { choose.launch(arrayOf("*/*")) })
        }
        is PluginFieldKind.Ordered -> {
            // Every change sends the list as it stands then.
            fun send(entries: List<PluginListEntry>) = set(PluginValue.Ordered(entries))
            SettingsRow(field.label, summary = description)
            SettingsReorderRows(kind.entries.map { SettingsReorderItem(it.value, it.label, it.on) }, switches = kind.switches,
                onReorder = { order, _, _, _ -> send(order.mapNotNull { moved -> kind.entries.find { it.value == moved } }) },
                onToggle = { value, on -> send(kind.entries.map { if (it.value == value) it.copy(on = on) else it }) })
        }
        is PluginFieldKind.Pairs -> PluginPairs(field.label, description, kind, asTyped) { set(PluginValue.Pairs(it)) }
        // Words to read: under the label, or at the row's end where the label has its own words under it.
        is PluginFieldKind.Label -> if (description == null) SettingsRow(field.label, summary = kind.value.ifEmpty { null })
            else SettingsRow(field.label, summary = description, trailing = {
                Text(kind.value, Modifier.widthIn(max = 160.dp), style = MaterialTheme.typography.bodyMedium, textAlign = TextAlign.End)
            })
        is PluginFieldKind.Job -> kind.jobs.forEach { job ->
            key(job.id) { PluginJobRow(job) { plugins.act { cancelJob(plugin.id, job.id) } } }
        }
        is PluginFieldKind.Button -> SettingsRow(field.label, summary = description, titleColor = MaterialTheme.colorScheme.primary,
            modifier = Modifier.clickable(enabled = idle) { plugins.press(plugin.id, field.key) })
        is PluginFieldKind.Link -> LinkRow(preferences, field.label, description, kind.url)
    }
}

/** A setting that takes any of `choices`: its row names the chosen ones, under its title or at its end where
 *  `description` says what the setting does, and opens a dialog with a check for each, as a list's genre filter
 *  does. Every check sends the chosen ones, in the choices' order. */
@Composable
private fun PluginSeveral(title: String, description: String?, choices: List<PluginChoice>, chosen: List<String>,
    send: (List<String>) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val names = choices.filter { it.value in chosen }.joinToString { it.label }.ifEmpty { null }
    SettingsRow(title, summary = description ?: names,
        trailing = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (description != null && names != null) Text(names, Modifier.widthIn(max = 120.dp),
                    style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                RufinIcon("rufin-go-next-symbolic", null, Modifier.size(20.dp))
            }
        },
        modifier = Modifier.clickable { open = true })
    if (!open) return
    // The checks are the dialog's own while it is open: one made before the last was kept is not lost.
    var picked by remember { mutableStateOf(chosen.toSet()) }
    AlertDialog(onDismissRequest = { open = false }, title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                choices.forEach { choice ->
                    val on = choice.value in picked
                    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).toggleable(on, role = Role.Checkbox) { checked ->
                        picked = if (checked) picked + choice.value else picked - choice.value
                        send(choices.map { it.value }.filter { it in picked })
                    }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        Checkbox(on, null)
                        Text(choice.label)
                    }
                }
            }
        },
        confirmButton = { TextButton({ open = false }) { Text(translate("Done")) } })
}

/** A length of time: the row shows it as a clock reads it, and opens a dialog that takes its hours, minutes and
 *  seconds, hours only where it may reach one. [save] gets the seconds they add up to. */
@Composable
private fun PluginDuration(title: String, description: String?, seconds: Double, max: Double, save: (Double) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val whole = seconds.roundToLong().coerceAtLeast(0)
    SettingsRow(title, summary = clockText(whole.toULong() * 1000UL), modifier = Modifier.clickable { open = true })
    if (!open) return
    val units = remember {
        listOf(3600L to translate("h"), 60L to translate("min"), 1L to translate("s")).filter { it.first != 3600L || max >= 3600 }
    }
    val parts = remember {
        var left = whole
        units.map { (size, _) -> mutableStateOf((left / size).toString()).also { left %= size } }
    }
    // An empty part counts nothing.
    val counts = parts.map { part -> if (part.value.isBlank()) 0L else part.value.toLongOrNull()?.takeIf { it >= 0 } }
    AlertDialog(onDismissRequest = { open = false }, title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                description?.let { Text(it) }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    units.forEachIndexed { at, (_, unit) ->
                        val name = "$title ($unit)"
                        OutlinedTextField(parts[at].value, { parts[at].value = it }, Modifier.weight(1f).semantics { contentDescription = name },
                            singleLine = true, suffix = { Text(unit) }, isError = counts[at] == null, colors = settingsTextFieldColors(),
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number))
                    }
                }
            }
        },
        confirmButton = {
            TextButton({
                save(counts.indices.sumOf { counts[it]!!.toDouble() * units[it].first })
                open = false
            }, enabled = counts.all { it != null }) { Text(translate("Save")) }
        },
        dismissButton = { TextButton({ open = false }) { Text(translate("Cancel")) } })
}

/** A time of day on a 24-hour clock: the row shows it at its end, as a number's row does, and opens Material's
 *  time picker. [save] gets the picked time as `HH:MM`. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PluginTime(title: String, description: String?, time: String, save: (String) -> Unit) {
    var open by remember { mutableStateOf(false) }
    SettingsRow(title, summary = description, modifier = Modifier.clickable { open = true }, trailing = {
        Text(time, color = MaterialTheme.colorScheme.primary, style = MaterialTheme.typography.titleMedium.copy(fontFeatureSettings = "tnum"))
    })
    if (!open) return
    val state = rememberTimePickerState((time.substringBefore(':').toIntOrNull() ?: 0).coerceIn(0, 23),
        (time.substringAfter(':').toIntOrNull() ?: 0).coerceIn(0, 59), is24Hour = true)
    var mode by remember { mutableStateOf(TimePickerDisplayMode.Picker) }
    // The dial needs a height a phone on its side lacks: there the time is typed.
    val tall = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp() } >= TimePickerDialogDefaults.MinHeightForTimePicker
    TimePickerDialog(onDismissRequest = { open = false }, title = { Text(title) },
        confirmButton = {
            TextButton({
                save("${state.hour.toString().padStart(2, '0')}:${state.minute.toString().padStart(2, '0')}")
                open = false
            }) { Text(translate("Save")) }
        },
        dismissButton = { TextButton({ open = false }) { Text(translate("Cancel")) } },
        modeToggleButton = {
            if (tall) TimePickerDialogDefaults.DisplayModeToggle({
                mode = if (mode == TimePickerDisplayMode.Picker) TimePickerDisplayMode.Input else TimePickerDisplayMode.Picker
            }, mode)
        }) {
        if (tall && mode == TimePickerDisplayMode.Picker) TimePicker(state) else TimeInput(state)
    }
}

/** A pair as its line shows it, which is what was typed until its fields are left. */
private class PairDraft(name: String = "", value: String = "") {
    var name by mutableStateOf(name)
    var value by mutableStateOf(value)
    val blank get() = name.isEmpty() && value.isEmpty()
}

/** Pairs of a name and a value under the field's label: a line of two fields for each, with the button that
 *  removes it, and an empty line that adds the next. What is typed is sent, all pairs at once, when the keyboard
 *  says done, when the lines are left, and when the page is; `asTyped` sends it with every change too. */
@Composable
private fun PluginPairs(title: String, description: String?, kind: PluginFieldKind.Pairs, asTyped: Boolean,
    send: (List<PluginPair>) -> Unit) {
    val kept = kind.pairs
    val focus = LocalFocusManager.current
    val nameLabel = kind.nameLabel.ifEmpty { translate("Name") }
    val valueLabel = kind.valueLabel.ifEmpty { translate("Value") }
    fun lines(pairs: List<PluginPair>) = pairs.map { PairDraft(it.name, it.value) } + PairDraft()
    val drafts = remember { mutableStateListOf<PairDraft>().apply { addAll(lines(kept)) } }
    /** Whether one of the fields has the focus. */
    var held by remember { mutableStateOf(false) }
    /** What core keeps, or will once it has taken what was last sent. */
    var settled by remember { mutableStateOf(kept) }
    val sender by rememberUpdatedState(send)
    fun load(pairs: List<PluginPair>) {
        settled = pairs
        drafts.clear()
        drafts.addAll(lines(pairs))
    }
    /** Sends the lines if they changed, as core keeps them: a name without the spaces around it, and no pair
     *  without one. */
    fun commit(): Boolean {
        val typed = drafts.map { PluginPair(it.name.trim(), it.value) }.filter { it.name.isNotEmpty() }
        if (typed == settled) return false
        settled = typed
        sender(typed)
        return true
    }
    // What core keeps takes the lines' place when it changes, unless the person is in one of them: a refresh
    // leaves what is being typed.
    LaunchedEffect(kept) { if (!held) load(kept) }
    // Leaving the lines sends them. With nothing to send they show what is kept, once that is what was sent.
    LaunchedEffect(held) { if (!held && !commit() && settled == kept) load(kept) }
    DisposableEffect(Unit) { onDispose { commit() } }
    SettingsRow(title, summary = description)
    Column(Modifier.fillMaxWidth().onFocusChanged { held = it.hasFocus }) {
        drafts.forEachIndexed { at, draft -> key(draft) {
            val last = at == drafts.lastIndex
            // The empty line that is typed in is a pair, and the next empty line follows it.
            fun typed() {
                if (last && !draft.blank) drafts += PairDraft()
                if (asTyped) commit()
            }
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(draft.name, { draft.name = it; typed() }, Modifier.weight(1f), label = { Text(nameLabel) },
                    singleLine = true, shape = RoundedCornerShape(12.dp),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Next))
                OutlinedTextField(draft.value, { draft.value = it; typed() }, Modifier.weight(1f), label = { Text(valueLabel) },
                    singleLine = true, shape = RoundedCornerShape(12.dp),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { focus.clearFocus() }))
                if (last) Spacer(Modifier.size(48.dp))
                else IconButton({ drafts.remove(draft); commit() }) {
                    RufinIcon("rufin-user-trash-symbolic", "${translate("Remove")}: ${draft.name}")
                }
            }
        } }
    }
}

/** A running job of a plugin: what it is, what it does now, how far it is, and the way to stop it. */
@Composable
private fun PluginJobRow(job: PluginJob, stop: () -> Unit) {
    Column(Modifier.fillMaxWidth()) {
        SettingsRow(job.title, summary = job.detail.ifEmpty { null },
            trailing = { TextButton(stop, enabled = !job.stopping) { Text(translate("Stop")) } })
        val bar = Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, bottom = 8.dp).semantics { contentDescription = job.title }
        // How far it is, where the plugin tells.
        val fraction = job.fraction?.toFloat()
        if (fraction == null) LinearProgressIndicator(bar) else LinearProgressIndicator({ fraction }, bar)
    }
}

/** One plugin's page: what it is, what it needs from the person, its own settings, what it adds and what it may
 *  reach. */
@Composable
internal fun PluginPage(preferences: PreferencesConnection, id: String, back: () -> Unit) {
    val plugins = preferences.plugins
    FollowPlugins(plugins)
    val page = plugins.page
    if (page == null) { PageLoading(); return }
    val row = page.plugins.find { it.id == id }
    // A removed plugin's page leaves.
    if (row == null) { LaunchedEffect(Unit) { back() }; return }
    val idle = plugins.working != row.id
    val allowedFirst = allowedFirst(plugins)
    var asking by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    var submitting by remember { mutableStateOf<PluginSubmission?>(null) }
    SettingsPage {
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(row.name, style = MaterialTheme.typography.titleLarge)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    PluginTags(row.tag, row.version)
                }
                Text(row.from, style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (row.summary.isNotEmpty()) Text(row.summary, style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
                PluginTagChips(row.tags)
            }
            Switch(row.on, { on -> if (on && !row.allowed) allowedFirst { plugins.act { setOn(row.id, true) } } else plugins.act { setOn(row.id, on) } },
                Modifier.semantics { contentDescription = row.name })
        }
        if (row.description.isNotEmpty()) Text(row.description, Modifier.padding(horizontal = 8.dp))
        // What it waits for comes first: allowed here, then fetched here, then started again.
        when {
            !row.allowed -> PluginNotice(row.attention.orEmpty(), translate("Allow Plugins...")) { allowedFirst { } }
            !row.here -> PluginNotice(row.attention.orEmpty())
            row.stopped != null -> PluginNotice(row.attention.orEmpty(), translate("Restart"), failure = true) { plugins.act { restart(row.id) } }
        }
        // What its source says of it, with nothing to press.
        if (row.update == null) row.notice?.let { PluginNotice(it) }
        row.update?.let { newer ->
            if (newer.asks.isEmpty()) PluginNotice(translate("Version {version} is available").replace("{version}", newer.version),
                translate("Update"), enabled = idle) { plugins.act(row.id) { update(row.id) } }
            else PluginNotice(translate("Version {version} asks for more access").replace("{version}", newer.version),
                translate("Allow and Update"), newer.asks, enabled = idle) { asking = true }
            if (asking) AlertDialog(onDismissRequest = { asking = false },
                title = { Text(translate("{name} {version} asks for more").replace("{name}", row.name).replace("{version}", newer.version)) },
                text = {
                    Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(translate("It keeps working as it is until you decide."))
                        PluginLines(newer.asks)
                    }
                },
                confirmButton = { TextButton({ asking = false; plugins.act(row.id) { update(row.id) } }) { Text(translate("Allow and Update")) } },
                dismissButton = { TextButton({ asking = false }) { Text(translate("Not Now")) } })
        }
        row.account?.let { account ->
            SettingsGroup {
                SettingsRow(translate("Account"), summary = account.signedIn.ifEmpty { null }, trailing = when {
                    account.signedIn.isEmpty() -> ({
                        FilledTonalButton({ plugins.signIn(row) }, enabled = idle) { Text(translate("Sign in")) }
                    })
                    account.signOut -> ({
                        TextButton({ plugins.act(row.id) { signOut(row.id) } }, enabled = idle) { Text(translate("Disconnect")) }
                    })
                    else -> null
                })
            }
        }
        row.settings.forEach { group -> key(group.title) {
            SettingsGroup(group.title.ifEmpty { null }) {
                group.fields.forEach { field -> key(field.key) {
                    PluginFieldRow(preferences, row, field, idle) { value -> plugins.act { setValue(row.id, field.key, value) } }
                } }
            }
        } }
        if (row.adds.isNotEmpty()) SettingsGroup(translate("What it adds")) { row.adds.forEach { SettingsRow(it) } }
        SettingsGroup(translate("What it may reach")) {
            row.access.ifEmpty { listOf(translate("Nothing outside Rufin")) }.forEach { SettingsRow(it) }
        }
        SettingsGroup {
            row.homepage?.let { LinkRow(preferences, translate("Web page"), it, it) }
            row.repository?.let { LinkRow(preferences, translate("Source code"), it, it) }
            // A plugin from a folder source, as one being written is, is listed from here.
            if (row.submits) SettingsRow(translate("Submit"), summary = translate("List it in Rufin's plugin repository"),
                trailing = { RufinIcon("rufin-external-link-symbolic", null, Modifier.size(20.dp)) },
                modifier = Modifier.clickable { plugins.submit(row.id) { submitting = it } })
            SettingsRow(translate("Remove"), titleColor = MaterialTheme.colorScheme.error,
                modifier = Modifier.clickable(enabled = idle) { removing = true })
        }
    }
    submitting?.let { submission ->
        AlertDialog(onDismissRequest = { submitting = null }, title = { Text(submission.heading) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    submission.paragraphs.forEach { Text(it) }
                    submission.entry?.let { entry ->
                        SelectionContainer {
                            Text(entry, Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
                                .background(MaterialTheme.colorScheme.surfaceContainerHighest).padding(12.dp),
                                fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
            },
            confirmButton = {
                submission.link?.let { link -> TextButton({ submitting = null; plugins.open(link) }) { Text(translate("Open")) } }
            },
            dismissButton = {
                Row {
                    submission.entry?.let { entry -> TextButton({ plugins.copy(entry) }) { Text(translate("Copy")) } }
                    TextButton({ submitting = null }) { Text(translate("Close")) }
                }
            })
    }
    if (removing) AlertDialog(onDismissRequest = { removing = false },
        title = { Text(translate("Remove {name}?").replace("{name}", row.name)) },
        confirmButton = { TextButton({ removing = false; plugins.act(row.id) { remove(row.id) } }) { Text(translate("Remove")) } },
        dismissButton = { TextButton({ removing = false }) { Text(translate("Cancel")) } })
    plugins.signing?.takeIf { it.id == row.id }?.let { PluginSignInDialog(preferences, row, it) }
}

/** A form's field as it shows once the person gave it `value`, which is not sent yet. */
private fun PluginField.holding(value: PluginValue?): PluginField {
    val kind = kind
    return copy(kind = when {
        kind is PluginFieldKind.Toggle && value is PluginValue.Toggle -> kind.copy(on = value.on)
        kind is PluginFieldKind.Choice && value is PluginValue.Text -> kind.copy(chosen = value.text)
        kind is PluginFieldKind.Text && value is PluginValue.Text -> kind.copy(text = value.text)
        kind is PluginFieldKind.Secret && value is PluginValue.Text -> kind.copy(set = value.text.isNotEmpty())
        kind is PluginFieldKind.Number && value is PluginValue.Number -> kind.copy(value = value.value)
        kind is PluginFieldKind.Several && value is PluginValue.Several -> kind.copy(chosen = value.chosen)
        kind is PluginFieldKind.Duration && value is PluginValue.Number -> kind.copy(seconds = value.value)
        kind is PluginFieldKind.Time && value is PluginValue.Text -> kind.copy(time = value.text)
        kind is PluginFieldKind.ServerAddress && value is PluginValue.Text -> kind.copy(address = value.text)
        // Core names a picked folder or file once it has it; until then it shows as the picker gave it.
        kind is PluginFieldKind.Folder && value is PluginValue.Text -> kind.copy(location = value.text, shown = value.text)
        kind is PluginFieldKind.File && value is PluginValue.Text -> kind.copy(location = value.text, shown = value.text)
        kind is PluginFieldKind.Ordered && value is PluginValue.Ordered -> kind.copy(entries = value.entries)
        kind is PluginFieldKind.Pairs && value is PluginValue.Pairs -> kind.copy(pairs = value.pairs)
        else -> kind
    })
}

/** A plugin's sign-in in its dialog, under the form's title or else the plugin's name: the step its script asks
 *  for now, which is a form to fill and send, the browser it opened, a code to type elsewhere, or only the wait.
 *  Cancel, Back and a tap outside stop the sign-in. */
@Composable
private fun PluginSignInDialog(preferences: PreferencesConnection, plugin: PluginRow, signing: PluginSigning) {
    val plugins = preferences.plugins
    val step = signing.step
    val title = (step as? PluginSignInStep.Form)?.title?.ifEmpty { null } ?: signing.name
    val colors = MaterialTheme.colorScheme
    AlertDialog(onDismissRequest = plugins::stopSignIn, title = { Text(title) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                val waiting = @Composable { LinearProgressIndicator(Modifier.fillMaxWidth().semantics { contentDescription = title }) }
                when (step) {
                    is PluginSignInStep.Form -> {
                        if (step.text.isNotEmpty()) Text(step.text)
                        // The fields read as the page's rows do, not as the dialog's own words.
                        CompositionLocalProvider(LocalContentColor provides colors.onSurface) {
                            Column {
                                step.fields.forEach { field -> key(field.key) {
                                    PluginFieldRow(preferences, plugin, field.holding(signing.values[field.key]),
                                        plugins.working != plugin.id, asTyped = true) { signing.values[field.key] = it }
                                    step.errors.filter { it.key == field.key }.forEach {
                                        Text(it.text, Modifier.padding(start = 8.dp, end = 8.dp, bottom = 8.dp), color = colors.error,
                                            style = MaterialTheme.typography.bodyMedium)
                                    }
                                } }
                            }
                        }
                    }
                    is PluginSignInStep.Browser -> {
                        if (step.text.isNotEmpty()) Text(step.text)
                        waiting()
                    }
                    is PluginSignInStep.Code -> {
                        SelectionContainer {
                            Text(step.code, Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
                                .background(colors.onSurface.copy(alpha = .08f)).padding(12.dp), color = colors.onSurface,
                                textAlign = TextAlign.Center, style = MaterialTheme.typography.headlineMedium.copy(fontFeatureSettings = "tnum"))
                        }
                        if (step.text.isNotEmpty()) Text(step.text)
                        waiting()
                    }
                    else -> waiting()
                }
            }
        },
        confirmButton = {
            when (step) {
                is PluginSignInStep.Form -> TextButton(plugins::answerSignIn) { Text(translate("Continue")) }
                is PluginSignInStep.Browser -> TextButton({ plugins.open(step.url) }) { Text(translate("Open")) }
                is PluginSignInStep.Code -> {
                    TextButton({ plugins.copy(step.code) }) { Text(translate("Copy")) }
                    if (step.url.isNotEmpty()) TextButton({ plugins.open(step.url) }) { Text(translate("Open")) }
                }
                else -> {}
            }
        },
        dismissButton = { TextButton(plugins::stopSignIn) { Text(translate("Cancel")) } })
}

/** A plugin a source offers, opened to say what it is, how to use it, where it is from, what it adds and may reach,
 *  and its links: Install there is what installing asks. */
@Composable
private fun OfferDialog(offer: PluginOfferRow, preferences: PreferencesConnection, close: () -> Unit, install: () -> Unit) {
    AlertDialog(onDismissRequest = close,
        title = { Text(offer.name) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    PluginTags(offer.tag, offer.version)
                }
                Text(offer.from, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (offer.summary.isNotEmpty()) Text(offer.summary)
                PluginTagChips(offer.tags)
                // One for a newer Rufin says so in place of what it adds and may reach, and has no Install.
                offer.needs?.let { Text(it, color = warningColor()) }
                if (offer.description.isNotEmpty()) Text(offer.description)
                if (offer.adds.isNotEmpty()) {
                    Text(translate("What it adds"), style = MaterialTheme.typography.titleSmall)
                    PluginLines(offer.adds)
                }
                if (offer.needs == null) {
                    Text(translate("What it may reach"), style = MaterialTheme.typography.titleSmall)
                    PluginLines(offer.access.ifEmpty { listOf(translate("Nothing outside Rufin")) })
                }
                offer.homepage?.let { LinkRow(preferences, translate("Web page"), it, it) }
                offer.repository?.let { LinkRow(preferences, translate("Source code"), it, it) }
            }
        },
        confirmButton = { if (offer.needs == null) TextButton(install) { Text(translate("Install")) } },
        dismissButton = { TextButton(close) { Text(translate("Close")) } })
}
