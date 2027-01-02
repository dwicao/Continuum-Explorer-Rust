package com.troikoss.continuum_explorer.managers

import android.content.Context
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * Smart rules engine (Pilar 4): moves files out of the public Downloads
 * folder into rule folders by extension or name keyword. Rules persist in
 * SharedPreferences. A light polling loop runs while enabled; it only
 * touches the top level of Downloads and never overwrites existing files.
 */
object AutoSorter {

    data class Rule(val kind: String, val pattern: String, val folder: String)

    private const val PREFS = "dex_autosorter"
    private const val KEY_ENABLED = "enabled"
    private const val KEY_RULES = "rules"

    @Volatile
    private var pollingJob: Job? = null

    fun isEnabled(context: Context): Boolean =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY_ENABLED, false)

    fun setEnabled(context: Context, value: Boolean) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putBoolean(KEY_ENABLED, value).apply()
    }

    fun load(context: Context): List<Rule> {
        val raw = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY_RULES, null)
            ?: return emptyList()
        return try {
            val arr = JSONArray(raw)
            List(arr.length()) { i ->
                val o = arr.getJSONObject(i)
                Rule(o.optString("kind", "ext"), o.optString("pattern"), o.optString("folder"))
            }
        } catch (_: Exception) {
            emptyList()
        }
    }

    fun save(context: Context, rules: List<Rule>) {
        val arr = JSONArray()
        rules.forEach { r ->
            arr.put(JSONObject().put("kind", r.kind).put("pattern", r.pattern).put("folder", r.folder))
        }
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putString(KEY_RULES, arr.toString()).apply()
    }

    internal fun matches(file: File, rule: Rule, origins: Map<String, String> = emptyMap()): Boolean = when (rule.kind) {
        "ext" -> {
            val ext = file.name.substringAfterLast('.', "").lowercase()
            val pat = rule.pattern.trim().trimStart('.').lowercase()
            pat.isNotEmpty() && ext == pat
        }
        "keyword" -> file.name.contains(rule.pattern, ignoreCase = true)
        "domain" -> {
            val origin = origins[file.name] ?: origins[file.name.substringBeforeLast('.')] ?: ""
            val host = DownloadIpc.hostOf(origin) ?: ""
            host.isNotEmpty() && host.contains(rule.pattern.trim().lowercase(), ignoreCase = true)
        }
        else -> false
    }

    /** Moves matching top-level Downloads files. Returns files moved. */
    suspend fun applyNow(context: Context, origins: Map<String, String> = emptyMap()): Int = withContext(Dispatchers.IO) {
        val rules = load(context)
        if (rules.isEmpty()) return@withContext 0
        val downloads = android.os.Environment.getExternalStoragePublicDirectory(
            android.os.Environment.DIRECTORY_DOWNLOADS
        )
        val files = downloads.listFiles()?.filter { it.isFile } ?: return@withContext 0
        var moved = 0
        for (file in files) {
            val rule = rules.firstOrNull { matches(file, it, origins) } ?: continue
            val destDir = File(rule.folder)
            if (!destDir.exists()) destDir.mkdirs()
            var dest = File(destDir, file.name)
            if (dest.exists()) {
                val stem = file.name.substringBeforeLast('.', file.name)
                val ext = file.name.substringAfterLast('.', "")
                var n = 1
                while (dest.exists()) {
                    dest = File(destDir, if (ext.isEmpty()) "$stem ($n)" else "$stem ($n).$ext")
                    n++
                }
            }
            if (runCatching { file.renameTo(dest) }.getOrDefault(false)) moved++
        }
        moved
    }

    /** Start the background polling loop (idempotent). */
    fun start(context: Context, scope: CoroutineScope) {
        if (pollingJob?.isActive == true) return
        val appContext = context.applicationContext
        pollingJob = scope.launch(Dispatchers.IO) {
            while (true) {
                if (isEnabled(appContext)) {
                    runCatching {
                        applyNow(appContext, DownloadIpc.originByFilename(appContext))
                    }
                }
                delay(30_000)
            }
        }
    }
}
