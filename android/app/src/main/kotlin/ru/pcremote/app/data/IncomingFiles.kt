package ru.pcremote.app.data

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import androidx.annotation.RequiresApi
import androidx.core.content.FileProvider
import java.io.File
import java.io.OutputStream

/** A file from the PC that finished downloading. */
data class SavedFile(
    /** Name it was saved under on the phone. */
    val name: String,
    /** Where the user can find it, shown in the UI. */
    val location: String,
    /** Opens the file itself; `null` when the platform gives no handle. */
    val uri: Uri?,
    /** Folder inside shared storage the file manager can show, when known. */
    val folder: String?,
)

/** One file the PC sends, written on the phone. */
interface IncomingFileWriter {
    /** Appends [count] bytes of [bytes]. */
    fun write(bytes: ByteArray, count: Int)

    /** Publishes the file and returns where it landed. */
    fun finish(): SavedFile

    /** Removes a file that never completed. */
    fun discard()
}

/** Hands out writers for files sent by the PC. */
interface IncomingFileSink {
    fun create(name: String): IncomingFileWriter
}

/**
 * Saves files the PC sends into the phone's Downloads folder.
 *
 * Android 10 and newer use MediaStore, so no storage permission is needed and
 * the file shows up in the Downloads app. Older releases fall back to the
 * app's own external folder, which also needs no permission.
 */
class DownloadsFileSink(private val context: Context) : IncomingFileSink {
    override fun create(name: String): IncomingFileWriter =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            MediaStoreWriter(context, name)
        } else {
            LegacyWriter(context, name)
        }
}

/** Basic MIME type from the file extension, so the phone can open the file. */
private fun mimeType(name: String): String = when (name.substringAfterLast('.', "").lowercase()) {
    "jpg", "jpeg" -> "image/jpeg"
    "png" -> "image/png"
    "gif" -> "image/gif"
    "webp" -> "image/webp"
    "pdf" -> "application/pdf"
    "txt" -> "text/plain"
    "mp4" -> "video/mp4"
    "mp3" -> "audio/mpeg"
    "zip" -> "application/zip"
    else -> "application/octet-stream"
}

@RequiresApi(Build.VERSION_CODES.Q)
private class MediaStoreWriter(context: Context, private val name: String) : IncomingFileWriter {
    private val resolver = context.contentResolver
    private val uri: Uri
    private val stream: OutputStream

    init {
        val values = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, mimeType(name))
            put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/PC Remote")
            // Hidden from other apps until the last byte is written.
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
            ?: error("cannot create $name in Downloads")
        stream = resolver.openOutputStream(uri) ?: error("cannot open $name in Downloads")
    }

    override fun write(bytes: ByteArray, count: Int) {
        stream.write(bytes, 0, count)
    }

    override fun finish(): SavedFile {
        stream.flush()
        stream.close()
        val done = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
        resolver.update(uri, done, null, null)
        return SavedFile(
            name = name,
            location = "$DOWNLOAD_FOLDER/$name",
            uri = uri,
            folder = DOWNLOAD_FOLDER,
        )
    }

    override fun discard() {
        runCatching { stream.close() }
        runCatching { resolver.delete(uri, null, null) }
    }
}

private class LegacyWriter(context: Context, name: String) : IncomingFileWriter {
    private val context = context.applicationContext
    private val file: File
    private val stream: OutputStream

    init {
        val dir = File(context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), DOWNLOAD_FOLDER)
        dir.mkdirs()
        file = uniqueFile(dir, name)
        stream = file.outputStream()
    }

    override fun write(bytes: ByteArray, count: Int) {
        stream.write(bytes, 0, count)
    }

    override fun finish(): SavedFile {
        stream.flush()
        stream.close()
        // The app-private folder needs FileProvider for other apps to read it.
        val uri = runCatching {
            FileProvider.getUriForFile(context, "${context.packageName}.files", file)
        }.getOrNull()
        return SavedFile(name = file.name, location = file.absolutePath, uri = uri, folder = null)
    }

    override fun discard() {
        runCatching { stream.close() }
        runCatching { file.delete() }
    }
}

/** Avoids overwriting a file that is already there. */
private fun uniqueFile(dir: File, name: String): File {
    var candidate = File(dir, name)
    if (!candidate.exists()) return candidate
    val stem = name.substringBeforeLast('.', name)
    val extension = name.substringAfterLast('.', "").let { if (it.isEmpty()) "" else ".$it" }
    var index = 1
    while (candidate.exists() && index < 10_000) {
        candidate = File(dir, "$stem ($index)$extension")
        index += 1
    }
    return candidate
}

private const val DOWNLOAD_FOLDER = "Download/PC Remote"
