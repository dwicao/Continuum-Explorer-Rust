package com.troikoss.continuum_explorer.managers

import android.content.Context
import android.content.Intent
import android.net.Uri
import java.net.URI

/**
 * File-manager client for the cross-app download IPC contract v1
 * (see docs/download-ipc-contract.md).
 *
 * The provider lives in the Dextop-rust browser app
 * (`content://com.dextop.rust.provider.downloads/jobs`, backed by
 * dextop-core's downloader job registry). Every entry point degrades
 * to empty/false when the provider is absent, denied, or malformed —
 * the Download Hub must never error because the browser is not
 * installed or has not shipped its side of the contract yet.
 */
object DownloadIpc {

    const val CONTRACT_VERSION = 1
    const val AUTHORITY = "com.dextop.rust.provider.downloads"
    val JOBS_URI: Uri by lazy { Uri.parse("content://$AUTHORITY/jobs") }

    data class RemoteJob(
        val id: Long,
        val url: String,
        val finalUrl: String,
        val filename: String,
        val path: String?,
        val state: String,
        val downloadedBytes: Long,
        val totalBytes: Long,
        val speedBytesPerSec: Long,
        val error: String,
    ) {
        val progress: Float
            get() = if (totalBytes > 0) {
                (downloadedBytes.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f)
            } else 0f
        val originUrl: String get() = finalUrl.ifBlank { url }
    }

    fun queryJobs(context: Context): List<RemoteJob> = try {
        val out = mutableListOf<RemoteJob>()
        context.contentResolver.query(
            JOBS_URI,
            arrayOf(
                "_id", "url", "final_url", "filename", "path", "state",
                "downloaded_bytes", "total_bytes", "speed_bytes_per_sec", "error",
            ),
            null, null, null,
        )?.use { cursor ->
            while (cursor.moveToNext()) {
                fun str(col: String): String {
                    val i = cursor.getColumnIndex(col)
                    return if (i >= 0 && !cursor.isNull(i)) cursor.getString(i) ?: "" else ""
                }
                fun lng(col: String): Long {
                    val i = cursor.getColumnIndex(col)
                    return if (i >= 0 && !cursor.isNull(i)) cursor.getLong(i) else 0L
                }
                out += RemoteJob(
                    id = lng("_id"),
                    url = str("url"),
                    finalUrl = str("final_url"),
                    filename = str("filename"),
                    path = str("path").ifBlank { null },
                    state = str("state"),
                    downloadedBytes = lng("downloaded_bytes"),
                    totalBytes = lng("total_bytes"),
                    speedBytesPerSec = lng("speed_bytes_per_sec"),
                    error = str("error"),
                )
            }
        }
        out
    } catch (_: Exception) {
        emptyList()
    }

    /** filename -> origin URL, for tags and domain rules. */
    fun originByFilename(context: Context): Map<String, String> =
        queryJobs(context)
            .filter { it.filename.isNotBlank() && it.originUrl.isNotBlank() }
            .associate { it.filename to it.originUrl }

    fun hostOf(url: String): String? = try {
        URI(url).host
    } catch (_: Exception) {
        null
    }

    /** Opens the download's source page in the browser. */
    fun openSourcePage(context: Context, url: String): Boolean = try {
        context.startActivity(
            Intent(Intent.ACTION_VIEW, Uri.parse(url)).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
        )
        true
    } catch (_: Exception) {
        false
    }
}
