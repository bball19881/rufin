package app.rufin.rufin.player

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.ParcelFileDescriptor
import app.rufin.rufin.RufinService
import app.rufin.rufin.core.AndroidPlayer
import kotlinx.coroutines.runBlocking
import java.io.FileNotFoundException

/** The covers the media session and the media browsers (Android Auto, the system's media controls) show, by
 *  artwork binding. The image key in the address changes when the cover does, so a reader never keeps an old one. */
@androidx.media3.common.util.UnstableApi
internal class ArtworkProvider : ContentProvider() {
    override fun onCreate() = true

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw SecurityException("Covers are read-only")
        val binding = uri.lastPathSegment?.chunked(2)?.map { it.toInt(16).toByte() }?.toByteArray()
            ?: throw FileNotFoundException(uri.toString())
        val player = RufinService.running?.runtime?.value?.getOrNull()?.player() ?: throw FileNotFoundException("Rufin is not running")
        // A cover that cannot load is a missing one to the reader: an error does not cross to its process.
        val bytes = try { runBlocking { player.artworkFile(binding, SIZE) } }
            catch (error: Exception) { throw FileNotFoundException(error.message) }
            finally { player.destroy() }
            ?: throw FileNotFoundException(uri.toString())
        val (read, write) = ParcelFileDescriptor.createPipe()
        Thread { ParcelFileDescriptor.AutoCloseOutputStream(write).use { it.write(bytes) } }.start()
        return read
    }

    // JPEG, or PNG for a transparent cover: readers tell them apart by their bytes.
    override fun getType(uri: Uri): String? = null
    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?) = null
    override fun insert(uri: Uri, values: ContentValues?) = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) = 0

    companion object {
        private const val SIZE = 512u

        /** The address of the cover `binding` shows now. */
        fun uri(context: Context, player: AndroidPlayer, binding: ByteArray): Uri = Uri.Builder().scheme("content")
            .authority("${context.packageName}.artwork")
            .appendPath(binding.joinToString("") { "%02x".format(it) })
            .appendQueryParameter("image", player.artworkIdentity(binding)).build()
    }
}
