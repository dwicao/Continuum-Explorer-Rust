package com.troikoss.continuum_explorer.managers

import android.content.Context
import android.content.pm.PackageManager
import com.troikoss.continuum_explorer.model.UniversalFile
import com.troikoss.continuum_explorer.providers.LocalProvider
import java.io.File

/**
 * Installed-apps library (wave 5): installed packages as virtual files
 * (`installed://<package>`), with APK extraction (base APK copy, or a
 * Rust-zipped `.apks` bundle when split APKs exist).
 */
object InstalledAppsManager {

    const val ID_PREFIX = "installed://"
    const val VIRTUAL_ROOT = "virtual://installed_apps"

    data class InstalledApp(
        val label: String,
        val packageName: String,
        val versionName: String,
        val versionCode: Long,
        val sourceDir: String,
        val splitDirs: List<String>,
        val sizeBytes: Long,
        val isSystem: Boolean,
    )

    fun getInstalledApps(context: Context): List<InstalledApp> {
        val pm = context.packageManager
        val apps = try {
            @Suppress("DEPRECATION")
            pm.getInstalledApplications(0)
        } catch (_: Exception) {
            return emptyList()
        }
        return apps.mapNotNull { ai ->
            val source = ai.sourceDir ?: return@mapNotNull null
            val splits = ai.splitSourceDirs?.toList() ?: emptyList()
            val size = File(source).length() + splits.sumOf { runCatching { File(it).length() }.getOrDefault(0L) }
            val label = runCatching { pm.getApplicationLabel(ai).toString() }.getOrDefault(ai.packageName)
            val (vName, vCode) = runCatching {
                val pi = pm.getPackageInfo(ai.packageName, 0)
                (pi.versionName ?: "-") to pi.longVersionCode
            }.getOrDefault("-" to 0L)
            InstalledApp(
                label = label,
                packageName = ai.packageName,
                versionName = vName,
                versionCode = vCode,
                sourceDir = source,
                splitDirs = splits,
                sizeBytes = size,
                isSystem = (ai.flags and android.content.pm.ApplicationInfo.FLAG_SYSTEM) != 0,
            )
        }.sortedBy { it.label.lowercase() }
    }

    fun findApp(context: Context, packageName: String): InstalledApp? =
        getInstalledApps(context).firstOrNull { it.packageName == packageName }

    fun resolveApp(context: Context, universal: UniversalFile): InstalledApp? {
        if (!universal.providerId.startsWith(ID_PREFIX)) return null
        return findApp(context, universal.providerId.removePrefix(ID_PREFIX))
    }

    fun getInstalledFiles(context: Context): List<UniversalFile> =
        getInstalledApps(context).map { app ->
            UniversalFile(
                name = app.label,
                isDirectory = false,
                lastModified = runCatching { File(app.sourceDir).lastModified() }.getOrDefault(0L),
                length = app.sizeBytes,
                provider = LocalProvider,
                providerId = ID_PREFIX + app.packageName,
                parentId = VIRTUAL_ROOT,
            )
        }

    /**
     * Extracts the app's APK to [destDir]: a plain copy for a single
     * base APK, or a Rust-zipped `.apks` bundle (base + splits) when
     * split APKs exist. Returns the extracted file path, or null.
     */
    fun extractApk(context: Context, packageName: String, destDir: File): String? {
        val app = findApp(context, packageName) ?: return null
        if (!destDir.exists()) destDir.mkdirs()
        val safeLabel = app.label.replace(Regex("[^A-Za-z0-9._-]"), "_").ifBlank { app.packageName }
        return try {
            val base = File(app.sourceDir)
            if (app.splitDirs.isEmpty()) {
                val dest = File(destDir, "$safeLabel.apk")
                base.inputStream().use { inp -> dest.outputStream().use { out -> inp.copyTo(out) } }
                dest.absolutePath
            } else {
                val bundle = File(destDir, "$safeLabel.apks")
                val items = mutableListOf<Pair<String, String>>()
                items += "base.apk" to base.absolutePath
                app.splitDirs.forEachIndexed { idx, split ->
                    items += "split_$idx.apk" to split
                }
                if (RustBridge.zipCreate(bundle.absolutePath, items)) {
                    bundle.absolutePath
                } else {
                    null
                }
            }
        } catch (_: Exception) {
            null
        }
    }
}
