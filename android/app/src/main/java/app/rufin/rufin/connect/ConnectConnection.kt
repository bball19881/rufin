package app.rufin.rufin.connect

import androidx.compose.runtime.*
import app.rufin.rufin.app.RufinConnection
import app.rufin.rufin.core.*
import app.rufin.rufin.shared.rufin_core.*
import app.rufin.rufin.shared.rufin_core.Action as ConnectAction
import app.rufin.rufin.shared.rufin_core.Status as ConnectStatus
import app.rufin.rufin.shared.rufin_core.Control as ConnectControl

import kotlinx.coroutines.*
import kotlinx.coroutines.flow.collectLatest
import app.rufin.rufin.ui.userMessage

internal data class ConnectConfirmation(val kind: Confirmation, val message: String, val retry: () -> Unit)

@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
internal class ConnectConnection(private val model: RufinConnection) {
    var pageVisible by mutableStateOf(false)
    var operationActive by mutableStateOf(false)
        private set
    var state by mutableStateOf<ConnectStatus?>(null)
        private set
    var pending by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    var confirmation by mutableStateOf<ConnectConfirmation?>(null)
        private set
    var fileSources by mutableStateOf<List<FileIntegration>>(emptyList())
        private set

    /** Reads the file connections again, as after one is added. */
    suspend fun readFileSources() {
        runtime?.source()?.use { source -> fileSources = withContext(Dispatchers.IO) { source.fileIntegrations() } }
    }

    /** The drives plugins that are on add: kinds of storage after WebDAV and SMB. */
    suspend fun drives(): List<ProviderRow> = withContext(Dispatchers.IO) { runtime?.plugins()?.use { it.driveRows() } }.orEmpty()
    private var bridge: ConnectOwner? = null
    private var runtime: AndroidRuntime? = null
    private var dismissedStatusError: String? = null
    private var offered: String? = null
    val visibleError get() = error ?: state?.error?.takeUnless { it == dismissedStatusError }

    suspend fun observe() {
        snapshotFlow { model.service }.collectLatest { service ->
            state = null
            if (service == null) return@collectLatest
            service.runtime.collectLatest { result ->
                val runtime = result?.getOrNull() ?: return@collectLatest
                val owner = runtime.connect()
                bridge = owner
                this@ConnectConnection.runtime = runtime
                val subscription = owner.changes()
                val source = runtime.source()
                try {
                    fileSources = withContext(Dispatchers.IO) { source.fileIntegrations() }
                    coroutineScope {
                        launch {
                            snapshotFlow { model.sources }.collect {
                                fileSources = withContext(Dispatchers.IO) { source.fileIntegrations() }
                            }
                        }
                        while (isActive) {
                            val next = withContext(Dispatchers.Default) { subscription.next() }
                            if (next.connecting && state?.connecting != true) operationActive = true
                            if (!next.connecting && next.error == null) operationActive = false
                            // Core raises each offer once; a new key is a new offer.
                            val continuation = next.continuation
                            if (continuation != null && continuation.key != offered) model.showOffer(
                                OperationFeedback(continuation.title, continuation.subtitle,
                                    listOfNotNull(continuation.track?.mediaUri), false),
                                RufinConnection.FeedbackAction(translate("Continue")) { restore(continuation.id) })
                            offered = continuation?.key
                            state = next
                        }
                    }
                } catch (cancelled: CancellationException) { throw cancelled }
                catch (failure: Exception) { error = failure.userMessage() }
                finally {
                    bridge = null
                    this@ConnectConnection.runtime = null
                    state = null
                    operationActive = false
                    subscription.destroy()
                    source.destroy()
                    owner.destroy()
                }
            }
        }
    }

    private fun request(operation: suspend (ConnectOwner) -> ConnectStatus,
        confirmed: (suspend (ConnectOwner) -> ConnectStatus)? = null, blocking: Boolean = true) {
        val owner = bridge ?: return
        model.runAction {
            if (blocking) pending = true
            error = null
            dismissedStatusError = null
            try { operation(owner).let { if (bridge === owner) state = it } }
            catch (cancelled: CancellationException) { throw cancelled }
            catch (failure: ActionException.ConfirmationRequired) {
                if (confirmed != null) confirmation = ConnectConfirmation(failure.confirmation, failure.reason) { request(confirmed) }
                else error = failure.reason
            }
            catch (failure: ActionException.Failed) { error = failure.v1 }
            catch (failure: Exception) { error = failure.userMessage() }
            finally { if (blocking) pending = false }
        }
    }

    fun action(action: ConnectAction) {
        val needsLocalNetwork = when (action) {
            ConnectAction.Discover -> true
            is ConnectAction.Invite -> state?.settings?.nearby == true
            is ConnectAction.Nearby -> action.enabled && state?.settings?.nearby != true
            else -> false
        }
        val confirmed: (suspend (ConnectOwner) -> ConnectStatus)? =
            when {
                action is ConnectAction.Pair && action.approve && !action.replace ->
                    { owner -> owner.execute(action.copy(replace = true)) }
                else -> null
            }
        request({ owner ->
            if (needsLocalNetwork && !model.connectedService().requestLocalNetworkAccess()) {
                throw IllegalStateException(translate("Local network permission was denied"))
            }
            owner.execute(action)
        }, confirmed = confirmed, blocking = action != ConnectAction.Refresh)
    }
    /** Brings back another device's or a server's queue, where it stopped. */
    fun restore(id: HistoryId) {
        val current = runtime ?: return
        model.runAction { current.player().use { it.restoreQueue(id) } }
    }
    /** The app came back to the front: core meets the devices again, at most once a minute. */
    fun foreground() {
        if (state?.settings?.enabled == true) request({ it.execute(ConnectAction.Foreground) }, blocking = false)
    }
    fun join(invitation: String) = request({ it.execute(ConnectAction.Join(invitation, false)) },
        { it.execute(ConnectAction.Join(invitation, true)) })
    fun confirm() { confirmation?.let { choice -> confirmation = null; choice.retry() } }
    fun cancelConfirmation() { confirmation = null }
    fun dismissOperation() { operationActive = false }
    fun showOperation() { operationActive = true }
    fun reportError(failure: Exception) { error = failure.userMessage() }
    fun dismissError() { error = null; dismissedStatusError = state?.error }
}
