package com.troikoss.continuum_explorer.managers

import android.content.Context
import android.net.Uri
import android.os.Environment
import android.webkit.MimeTypeMap
import androidx.documentfile.provider.DocumentFile
import com.troikoss.continuum_explorer.managers.VideoManager
import com.troikoss.continuum_explorer.model.LibraryItem
import com.troikoss.continuum_explorer.model.StorageProvider
import com.troikoss.continuum_explorer.model.UniversalFile
import com.troikoss.continuum_explorer.providers.LocalProvider
import com.troikoss.continuum_explorer.providers.SafProvider
import com.troikoss.continuum_explorer.providers.StorageProviders
import com.troikoss.continuum_explorer.utils.AppConfigurations
import com.troikoss.continuum_explorer.utils.RestrictedCache
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext
import java.io.File
import java.util.regex.Pattern

object SearchManager {

    suspend fun search(
        context: Context,
        query: String,
        currentPath: File?,
        currentSafUri: Uri?,
        currentNetworkProvider: StorageProvider? = null,
        currentNetworkId: String? = null,
        searchSubfolders: Boolean,
        archiveCache: Map<String, List<UniversalFile>>?,
        currentArchivePath: String,
        libraryItem: LibraryItem = LibraryItem.None,
        appConfigs: AppConfigurations? = null
    ): List<UniversalFile> = withContext(Dispatchers.IO) {
        val results = mutableListOf<UniversalFile>()
        val parsedQuery = parseQuery(query)

        if (archiveCache != null) {
            val startPath = currentArchivePath.removeSuffix("/")
            for ((path, files) in archiveCache) {
                if (!isActive) break
                val isSubfolder = path.startsWith(if (startPath.isEmpty()) "" else "$startPath/")
                val isExactFolder = path == startPath
                if (isExactFolder || (searchSubfolders && isSubfolder)) {
                    results.addAll(filterBatch(files, parsedQuery))
                }
            }
        } else if (currentNetworkProvider != null && currentNetworkId != null) {
            searchRemote(currentNetworkProvider, currentNetworkId, parsedQuery.expression, if (searchSubfolders) 2 else 0, results)
        } else if (libraryItem == LibraryItem.Music) {
            val allMusic = MusicMetadataManager.getSongs(context)
            results.addAll(filterBatch(allMusic, parsedQuery))
        } else if (libraryItem == LibraryItem.Gallery) {
            val allGallery = GalleryManager.getGalleryFiles(context, if (SettingsManager.isGalleryFilterEnabled.value) SettingsManager.galleryFolders.value else emptySet())
            results.addAll(filterBatch(allGallery, parsedQuery))
        } else if (libraryItem == LibraryItem.Videos) {
            val allVideos = VideoManager.getVideoFiles(context, if (SettingsManager.isVideoFilterEnabled.value) SettingsManager.videoFolders.value else emptySet())
            results.addAll(filterBatch(allVideos, parsedQuery))
        } else if (libraryItem == LibraryItem.Downloads) {
            val allDownloads = DownloadsManager.getDownloadsFiles(context)
            results.addAll(filterBatch(allDownloads, parsedQuery))
        } else if (libraryItem == LibraryItem.Documents) {
            val allDocuments = DocumentsManager.getDocumentsFiles(context)
            results.addAll(filterBatch(allDocuments, parsedQuery))
        } else if (libraryItem == LibraryItem.Recent) {
            val allRecent = RecentFilesManager.getRecentFiles(context)
            results.addAll(filterBatch(allRecent, parsedQuery))
        } else if (libraryItem == LibraryItem.Archives) {
            val allArchives = ArchivesManager.getArchivesFiles(context)
            results.addAll(filterBatch(allArchives, parsedQuery))
        } else if (libraryItem == LibraryItem.Apks) {
            val allApks = ApksManager.getApksFiles(context)
            results.addAll(filterBatch(allApks, parsedQuery))
        } else if (libraryItem == LibraryItem.InstalledApps) {
            val allApps = InstalledAppsManager.getInstalledFiles(context)
            results.addAll(filterBatch(allApps, parsedQuery))
        } else if (libraryItem == LibraryItem.NetworkStorages && appConfigs != null) {
            val allConnections = appConfigs.networkConnections.map { conn ->
                UniversalFile(
                    name = conn.displayName,
                    isDirectory = true,
                    lastModified = 0L,
                    length = 0L,
                    provider = StorageProviders.network(conn),
                    providerId = "network://${conn.id}",
                )
            }
            results.addAll(filterBatch(allConnections, parsedQuery))
        } else if (libraryItem == LibraryItem.Home) {
            val root = currentPath ?: Environment.getExternalStorageDirectory()
            searchDirectory(root.absolutePath, parsedQuery.expression, true, results, parsedQuery.source)
        } else if (libraryItem == LibraryItem.Games && appConfigs != null) {
            val allGames = GamesManager.getGames(context, appConfigs)
            val matchedGames = filterBatch(allGames, parsedQuery)
            results.addAll(matchedGames)
            if (searchSubfolders) {
                // Search inside each game folder
                for (game in allGames) {
                    if (!isActive) break
                    if (game.providerId.startsWith("virtual://")) continue // Skip virtual entries
                    searchDirectory(game.providerId, parsedQuery.expression, true, results, parsedQuery.source)
                }
            }
        } else if (currentPath != null) {
            searchDirectory(currentPath.absolutePath, parsedQuery.expression, searchSubfolders, results, parsedQuery.source)
        } else if (currentSafUri != null) {
            val docFile = DocumentFile.fromTreeUri(context, currentSafUri)
            if (docFile != null) {
                searchSaf(docFile, parsedQuery.expression, searchSubfolders, results)
            }
        }

        results
    }

    private suspend fun searchRemote(
        provider: StorageProvider,
        id: String,
        expr: SearchExpression,
        maxDepth: Int,
        results: MutableList<UniversalFile>,
    ) {
        val children = try { provider.listChildren(id) } catch (_: Exception) { return }
        for (child in children) {
            if (evaluateExpression(child, expr)) results.add(child)
            if (child.isDirectory && maxDepth > 0) {
                searchRemote(provider, child.providerId, expr, maxDepth - 1, results)
            }
        }
    }

    private suspend fun searchDirectory(path: String, expr: SearchExpression, recursive: Boolean, results: MutableList<UniversalFile>, source: String = "") {
        // Rust single-call recursive search (continuum-fs search_local):
        // walks the tree and parses the query once, returning only
        // matches. kind: queries, restricted (Shizuku) roots, and any
        // Rust no-result keep the Kotlin recursion below.
        if (source.isNotEmpty() && !source.contains("kind:", ignoreCase = true) && !RestrictedCache.isRestrictedPath(path)) {
            val json = RustBridge.searchLocalJson(path, source, recursive)
            if (json != null) {
                LocalProvider.universalFilesFromRustJson(json)?.let { matched ->
                    results.addAll(matched)
                    return
                }
            }
        }
        val children = try {
            LocalProvider.listChildren(path)
        } catch (_: Exception) {
            return
        }
        for (child in children) {
            if (child.name == ".metadata") continue
            if (evaluateExpression(child, expr)) {
                results.add(child)
            }
            if (recursive && child.isDirectory) {
                searchDirectory(child.providerId, expr, recursive, results, source)
            }
        }
    }

    private fun searchSaf(dir: DocumentFile, expr: SearchExpression, recursive: Boolean, results: MutableList<UniversalFile>) {
        val files = dir.listFiles()
        for (file in files) {
            val universalFile = file.toUniversal()
            if (evaluateExpression(universalFile, expr)) {
                results.add(universalFile)
            }
            if (recursive && file.isDirectory) {
                searchSaf(file, expr, recursive, results)
            }
        }
    }

    private fun matches(file: UniversalFile, query: ParsedQuery): Boolean {
        // Rust engine first (port of this evaluate/matchTerm logic), except
        // for kind: terms where Kotlin's MimeTypeMap fallback can differ
        // from the Rust extension-only classification.
        if (!query.source.contains("kind:", ignoreCase = true)) {
            RustBridge.searchMatches(file.name, file.isDirectory, file.mimeType, query.source)?.let { return it }
        }
        // Evaluate the boolean expression
        return evaluateExpression(file, query.expression)
    }

    /**
     * Batch filter over a whole list: one Rust call (one query parse)
     * instead of per-file matches(). Falls back to the per-file loop
     * for kind: queries (MimeTypeMap-aware Kotlin evaluation) and on
     * any Rust no-result.
     */
    private fun filterBatch(files: List<UniversalFile>, query: ParsedQuery): List<UniversalFile> {
        if (files.isEmpty() || query.source.contains("kind:", ignoreCase = true)) {
            return files.filter { matches(it, query) }
        }
        val flags = RustBridge.searchFilterBatch(
            files.map { it.name }.toTypedArray(),
            BooleanArray(files.size) { files[it].isDirectory },
            files.map { it.mimeType.orEmpty() }.toTypedArray(),
            query.source,
        ) ?: return files.filter { matches(it, query) }
        return files.filterIndexed { i, _ -> flags[i] }
    }

    private fun evaluateExpression(file: UniversalFile, expr: SearchExpression): Boolean {
        return when (expr) {
            is SearchExpression.Term -> matchTerm(file, expr.term)
            is SearchExpression.And -> evaluateExpression(file, expr.left) && evaluateExpression(file, expr.right)
            is SearchExpression.Or -> evaluateExpression(file, expr.left) || evaluateExpression(file, expr.right)
            is SearchExpression.Not -> evaluateExpression(file, expr.left) && !evaluateExpression(file, expr.right)
        }
    }

    private fun matchTerm(file: UniversalFile, term: String): Boolean {
        val lowerTerm = term.lowercase()
        if (lowerTerm.startsWith("kind:")) {
            val kind = lowerTerm.substring(5).lowercase()
            val fileKind = getFileKind(file)
            return fileKind == kind || fileKind.contains(kind)
        } else if (lowerTerm.contains("*") || lowerTerm.contains("?")) {
            val regexBuilder = StringBuilder()
            regexBuilder.append("^")
            for (c in lowerTerm) {
                when (c) {
                    '*' -> regexBuilder.append(".*")
                    '?' -> regexBuilder.append(".")
                    '.', '^', '$', '+', '-', '|', '[', ']', '(', ')', '{', '}', '\\' -> {
                        regexBuilder.append('\\').append(c)
                    }
                    else -> regexBuilder.append(c)
                }
            }
            regexBuilder.append("$")
            return try {
                val regex = Regex(regexBuilder.toString())
                regex.matches(file.name.lowercase())
            } catch (e: Exception) {
                false
            }
        } else {
            return file.name.lowercase().contains(lowerTerm)
        }
    }

    private fun getFileKind(file: UniversalFile): String {
        if (file.isDirectory) return "folder"

        // Try using the mimeType if available (useful for virtual files like in Music Manager)
        file.mimeType?.let { mime ->
            val type = mime.split("/")[0].lowercase()
            if (type in listOf("audio", "video", "image", "text")) return type
            if (mime == "application/pdf" || mime.contains("msword") || mime.contains("officedocument")) return "document"
            if (mime == "application/zip" || mime.contains("archive") || mime.contains("compressed")) return "archive"
        }

        val ext = file.name.substringAfterLast('.', "").lowercase()
        
        // Custom broad categories
        val archiveExtensions = listOf("zip", "rar", "7z", "tar", "gz", "bz2")
        if (archiveExtensions.contains(ext)) return "archive"
        
        val documentExtensions = listOf("pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt")
        if (documentExtensions.contains(ext)) return "document"

        val mimeType = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: return "unknown"
        return mimeType.split("/")[0] // e.g., "video", "image", "audio", "text", "application"
    }

    // Query Parsing
    
    sealed class SearchExpression {
        data class Term(val term: String) : SearchExpression()
        data class And(val left: SearchExpression, val right: SearchExpression) : SearchExpression()
        data class Or(val left: SearchExpression, val right: SearchExpression) : SearchExpression()
        data class Not(val left: SearchExpression, val right: SearchExpression) : SearchExpression()
    }

    data class ParsedQuery(val expression: SearchExpression, val source: String = "")

    private fun parseQuery(queryString: String): ParsedQuery {
        val tokens = tokenize(queryString)
        if (tokens.isEmpty()) return ParsedQuery(SearchExpression.Term(""), queryString)
        val expr = parseExpression(tokens)
        return ParsedQuery(expr, queryString)
    }

    private fun tokenize(query: String): List<String> {
        val tokens = mutableListOf<String>()
        val matcher = Pattern.compile("\"([^\"]*)\"|(\\S+)").matcher(query)
        while (matcher.find()) {
            if (matcher.group(1) != null) {
                tokens.add(matcher.group(1)!!)
            } else {
                tokens.add(matcher.group(2)!!)
            }
        }
        return tokens
    }

    private fun parseExpression(tokens: List<String>): SearchExpression {
        if (tokens.isEmpty()) return SearchExpression.Term("")
        
        var currentExpr: SearchExpression = SearchExpression.Term(tokens[0])
        var i = 1
        while (i < tokens.size) {
            val op = tokens[i].uppercase()
            if (op == "AND" || op == "OR" || op == "NOT") {
                if (i + 1 < tokens.size) {
                    val nextTerm = SearchExpression.Term(tokens[i + 1])
                    currentExpr = when (op) {
                        "AND" -> SearchExpression.And(currentExpr, nextTerm)
                        "OR" -> SearchExpression.Or(currentExpr, nextTerm)
                        "NOT" -> SearchExpression.Not(currentExpr, nextTerm)
                        else -> currentExpr
                    }
                    i += 2
                } else {
                    break
                }
            } else {
                // Implicit AND
                val nextTerm = SearchExpression.Term(tokens[i])
                currentExpr = SearchExpression.And(currentExpr, nextTerm)
                i += 1
            }
        }
        return currentExpr
    }

    private fun DocumentFile.toUniversal() = UniversalFile(
        name = name ?: "Unknown",
        isDirectory = isDirectory,
        lastModified = lastModified(),
        length = length(),
        provider = SafProvider,
        providerId = uri.toString(),
        parentId = parentFile?.uri?.toString(),
        mimeType = type,
    )
}