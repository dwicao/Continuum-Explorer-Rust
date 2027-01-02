package com.troikoss.continuum_explorer.ui.components
import android.content.Intent
import android.widget.Toast
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.automirrored.filled.ExitToApp
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.List
import androidx.compose.material.icons.automirrored.filled.ListAlt
import androidx.compose.material.icons.automirrored.filled.NoteAdd
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.*
import androidx.compose.foundation.background
import androidx.compose.ui.draw.clip
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Alignment
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment.Companion.CenterVertically
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import com.troikoss.continuum_explorer.managers.CleanupManager
import com.troikoss.continuum_explorer.managers.DetailsMode
import com.troikoss.continuum_explorer.managers.MusicMetadataManager
import com.troikoss.continuum_explorer.managers.SettingsManager
import com.troikoss.continuum_explorer.managers.IndexManager
import com.troikoss.continuum_explorer.ui.theme.LocalExtendedColors
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.documentfile.provider.DocumentFile
import com.troikoss.continuum_explorer.R
import com.troikoss.continuum_explorer.ui.activities.SettingsActivity
import com.troikoss.continuum_explorer.model.NavLocation
import com.troikoss.continuum_explorer.model.ScreenSize
import com.troikoss.continuum_explorer.model.NavAnimationDirection
import com.troikoss.continuum_explorer.model.LibraryItem
import com.troikoss.continuum_explorer.model.ViewMode
import com.troikoss.continuum_explorer.model.FileColumnType
import com.troikoss.continuum_explorer.utils.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.io.File

/**
 * Standardized Top Bar for the explorer. 
 * Shows navigation controls, breadcrumbs, and a toggleable address bar.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TopBar(
    onMenuClick: () -> Unit,
    appState: FileExplorerState,
    hideNavButtons: Boolean = false,
    hideSearchButton: Boolean = false,
    hideMenuButton: Boolean = false,
    contentWindowInsets: WindowInsets = WindowInsets(0, 0, 0, 0),
    onOpenInstantSearch: () -> Unit = {}
) {

    val context = LocalContext.current
    val msgNotDirArchive = stringResource(R.string.msg_not_dir_archive)
    val msgFileNotFound = stringResource(R.string.msg_file_not_found)
    val msgInvalidPath = stringResource(R.string.msg_invalid_path)

    var optionsMenuExpanded by remember { mutableStateOf(false) }
    var currentOptionsScreen by remember { mutableStateOf("MAIN") }

    // Search related state (keyed per tab/appState so switching tabs keeps
    // each tab's query isolated and avoids leaking stale text across tabs).
    var searchBarFocusedOnce by remember(appState) { mutableStateOf(false) }
    var isSearchFieldFocused by remember(appState) { mutableStateOf(false) }
    var searchQuery by remember(appState) {
        mutableStateOf(TextFieldValue(appState.searchQueryText, TextRange(appState.searchQueryText.length)))
    }
    var searchOptionsMenuExpanded by remember { mutableStateOf(false) }
    var searchSubfolders by remember { mutableStateOf(SettingsManager.searchSubfolders.value) }
    val searchMatchPath = appState.searchMatchPath

    // Keep text field synced when appState clears or updates query externally
    // (e.g. Back button, folder navigation, or close button).
    LaunchedEffect(appState, appState.searchQueryText) {
        if (searchQuery.text != appState.searchQueryText) {
            searchQuery = TextFieldValue(
                appState.searchQueryText,
                TextRange(appState.searchQueryText.length),
            )
        }
    }

    // Everything-style live search on every keystroke (40 ms debounce).
    // Initial composition is skipped so a restored search-mode state with an
    // empty field is not torn down instantly.
    var liveSearchKey by remember(appState) {
        mutableStateOf(Triple(searchQuery.text, searchSubfolders, searchMatchPath))
    }
    LaunchedEffect(appState, searchQuery.text, searchSubfolders, searchMatchPath) {
        val key = Triple(searchQuery.text, searchSubfolders, searchMatchPath)
        if (key == liveSearchKey) return@LaunchedEffect
        liveSearchKey = key
        delay(40)
        if (Triple(searchQuery.text, searchSubfolders, searchMatchPath) == key) {
            appState.onSearchQueryChanged(searchQuery.text, searchSubfolders, searchMatchPath)
        }
    }
    var searchKindMenuExpanded by remember { mutableStateOf(false) }

    var addressBarFocusedOnce by remember { mutableStateOf(false) }

    val interactionSource = remember { MutableInteractionSource() }
    val focusManager = LocalFocusManager.current
    val addressFocusRequester = remember { FocusRequester() }
    val searchFocusRequester = remember { FocusRequester() }
    val coroutineScope = rememberCoroutineScope()
    val navButtonBg = LocalExtendedColors.current.navButtonBackground

    LaunchedEffect(optionsMenuExpanded) {
        if (!optionsMenuExpanded) {
            currentOptionsScreen = "MAIN"
        }
    }

    val virtualStorage = listOf(LibraryItem.RecycleBin, LibraryItem.Gallery, LibraryItem.Videos, LibraryItem.Recent, LibraryItem.Documents, LibraryItem.Games)
    val isInVirtualStorage = appState.libraryItem in virtualStorage
    val isInRecycleBin = appState.libraryItem == LibraryItem.RecycleBin

    // Logic to determine what to show in the address bar text field
    val currentPathString = remember(appState.currentPath, appState.currentSafUri, appState.currentArchiveFile, appState.currentArchiveUri, appState.currentArchivePath, appState.currentNetworkId) {
        if (appState.currentNetworkId != null) {
            appState.currentNetworkId ?: ""
        } else if (appState.currentArchiveFile != null) {
            val base = appState.currentArchiveFile?.absolutePath ?: ""
            if (appState.currentArchivePath.isEmpty()) base else "$base/${appState.currentArchivePath}"
        } else if (appState.currentArchiveUri != null) {
            val base = appState.currentArchiveUri.toString()
            if (appState.currentArchivePath.isEmpty()) base else "$base/${appState.currentArchivePath}"
        } else if (appState.currentPath != null) {
            appState.currentPath?.absolutePath ?: ""
        } else if (appState.currentSafUri != null) {
            appState.currentSafUri.toString()
        } else {
            ""
        }
    }

    // Breadcrumbs logic for File paths (including local Archives)
    val allSegments = remember(appState.currentPath, appState.currentArchiveFile, appState.currentArchivePath) {
        val fullPath = if (appState.currentArchiveFile != null) {
            val base = appState.currentArchiveFile?.absolutePath ?: ""
            val inner = appState.currentArchivePath
            if (inner.isEmpty()) base else "$base/$inner"
        } else {
            appState.currentPath?.absolutePath ?: ""
        }
        fullPath.split("/").filter { it.isNotEmpty() }
    }

    val zeroIndex = allSegments.indexOf("0")
    val visibleSegments = if (zeroIndex != -1) {
        allSegments.subList(zeroIndex, allSegments.size)
    } else {
        allSegments
    }

    var textPathValue by remember(currentPathString) {
        mutableStateOf(TextFieldValue(currentPathString))
    }

    LaunchedEffect(appState.isAddressBarActive) {
        if (appState.isAddressBarActive) {
            if (runCatching { addressFocusRequester.requestFocus() }.isFailure) {
                withFrameNanos { }
                runCatching { addressFocusRequester.requestFocus() }
            }
            textPathValue = textPathValue.copy(
                selection = TextRange(0, textPathValue.text.length)
            )
        } else {
            addressBarFocusedOnce = false
        }
    }

    LaunchedEffect(appState, appState.isSearchUIActive) {
        if (appState.isSearchUIActive) {
            if (runCatching { searchFocusRequester.requestFocus() }.isFailure) {
                withFrameNanos { }
                runCatching { searchFocusRequester.requestFocus() }
            }
            searchQuery = searchQuery.copy(
                selection = TextRange(0, searchQuery.text.length)
            )
        } else {
            searchBarFocusedOnce = false
            isSearchFieldFocused = false
        }
    }

    val breadcrumbScrollState = rememberScrollState()

    // Auto-scroll to end when path changes (includes network navigation)
    LaunchedEffect(currentPathString, appState.currentNetworkId) {
        breadcrumbScrollState.animateScrollTo(breadcrumbScrollState.maxValue)
    }

    // Debounced Cancel button logic
    var showCancelButton by remember { mutableStateOf(false) }
    LaunchedEffect(appState.isLoading) {
        if (appState.isLoading) {
            delay(400) // Match the 400ms delay of the spinner
            showCancelButton = true
        } else {
            showCancelButton = false
        }
    }

    val hazeState = LocalHazeState.current

    Surface(
        modifier = Modifier
            .fillMaxWidth()
            .height(56.dp)
            .hazeBackground(hazeState),
        color = LocalExtendedColors.current.topBarBackground
    ) {
        Row (
            modifier = Modifier
                .fillMaxWidth()
                .windowInsetsPadding(contentWindowInsets)
                .padding(8.dp),
            verticalAlignment = CenterVertically
        ) {
            if (!hideNavButtons) {
                // NAV BUTTON BACKGROUND SURFACE - INSIDE THE TOP BAR
                Surface(
                    color = navButtonBg,
                    shape = RoundedCornerShape(8.dp),
                    modifier = Modifier.padding(end = 4.dp)
                ) {
                    NavigationControls(
                        appState = appState,
                        onMenuClick = onMenuClick,
                        showCancelButton = showCancelButton
                    )
                }
            } else if (!hideMenuButton && appState.getScreenSize() == ScreenSize.SMALL) {
                IconButton(onClick = onMenuClick) {
                    Icon(Icons.Default.Menu, contentDescription = stringResource(R.string.menu))
                }
            }

            // Breadcrumbs / Address Bar Area
            Surface(
                modifier = Modifier
                    .padding(horizontal = 8.dp)
                    .height(40.dp)
                    .weight(1f)
                    .clickable(
                        interactionSource = interactionSource,
                        indication = null
                    ) {
                        if (!appState.isAddressBarActive && !appState.isSearchUIActive && appState.libraryItem != LibraryItem.Music) appState.isAddressBarActive = true
                    },
                color = if (!appState.isSearchUIActive && 
                           (appState.libraryItem == LibraryItem.Home || appState.libraryItem == LibraryItem.Music || !appState.isAddressBarActive)) 
                           Color.Transparent 
                        else 
                           LocalExtendedColors.current.searchBoxBackground,
                shape = RoundedCornerShape(20.dp)
            ) {
                    if (appState.isSearchUIActive) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(start = 12.dp),
                            verticalAlignment = CenterVertically
                        ) {
                            BasicTextField(
                                value = searchQuery,
                                onValueChange = {
                                    searchQuery = it
                                    appState.searchQueryText = it.text
                                },
                                modifier = Modifier
                                    .weight(1f)
                                    .focusRequester(searchFocusRequester)
                                    .onFocusChanged {
                                        isSearchFieldFocused = it.isFocused
                                        if (it.isFocused) {
                                            searchBarFocusedOnce = true
                                        } else if (appState.isSearchUIActive && searchBarFocusedOnce && searchQuery.text.isEmpty()) {
                                            coroutineScope.launch {
                                                delay(150)
                                                if (appState.isSearchUIActive &&
                                                    !isSearchFieldFocused &&
                                                    !searchOptionsMenuExpanded &&
                                                    !searchKindMenuExpanded &&
                                                    searchQuery.text.isEmpty()
                                                ) {
                                                    appState.isSearchUIActive = false
                                                }
                                            }
                                        }
                                    }
                                    .focusProperties {
                                        down = FocusRequester.Cancel
                                        up = FocusRequester.Cancel
                                    }
                                    .onPreviewKeyEvent { event ->
                                        if (event.key == Key.DirectionUp || event.key == Key.DirectionDown) {
                                            true // Consume Up/Down keys to prevent focus from leaving the search bar
                                        } else {
                                            false
                                        }
                                    },
                                singleLine = true,
                                textStyle = MaterialTheme.typography.bodyMedium.copy(
                                    fontSize = 14.sp,
                                    color = MaterialTheme.colorScheme.onSurface
                                ),
                                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                                keyboardActions = KeyboardActions(
                                    onSearch = {
                                        appState.onSearchQueryChanged(searchQuery.text, searchSubfolders, searchMatchPath)
                                    }
                                ),
                                decorationBox = { innerTextField ->
                                    if (searchQuery.text.isEmpty()) {
                                        Text(
                                            text = stringResource(R.string.search_hint),
                                            style = MaterialTheme.typography.bodyMedium.copy(
                                                fontSize = 14.sp,
                                                color = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.5f)
                                            )
                                        )
                                    }
                                    innerTextField()
                                }
                            )

                            Box {
                                IconButton(onClick = { searchOptionsMenuExpanded = true }) {
                                    Icon(Icons.Default.ArrowDropDown, contentDescription = stringResource(R.string.dialog_search_options))
                                }

                                val hazeState = LocalHazeState.current
                                DropdownMenu(
                                    expanded = searchOptionsMenuExpanded,
                                    onDismissRequest = {
                                        searchOptionsMenuExpanded = false
                                        searchKindMenuExpanded = false
                                    },
                                    modifier = Modifier.hazeBlur(
                                        hazeState,
                                        LocalExtendedColors.current.menuBackground.copy(alpha = 0.65f),
                                        RoundedCornerShape(16.dp)
                                    ),
                                    shape = RoundedCornerShape(16.dp),
                                    containerColor = Color.Transparent
                                ) {
                                    if (searchKindMenuExpanded) {
                                        DropdownMenuItem(
                                            text = { Text(stringResource(R.string.back)) },
                                            leadingIcon = { Icon(Icons.AutoMirrored.Filled.ArrowBack, null) },
                                            onClick = { searchKindMenuExpanded = false }
                                        )
                                        HorizontalDivider()
                                        val kinds = listOf("folder", "document", "image", "video", "audio", "archive")
                                        kinds.forEach { kind ->
                                            DropdownMenuItem(
                                                text = { Text("kind:$kind") },
                                                onClick = {
                                                    val next = searchQuery.text + "kind:$kind "
                                                    searchQuery = TextFieldValue(next, TextRange(next.length))
                                                    appState.searchQueryText = next
                                                    searchOptionsMenuExpanded = false
                                                    searchKindMenuExpanded = false
                                                    runCatching { searchFocusRequester.requestFocus() }
                                                }
                                            )
                                        }
                                    } else {
                                        DropdownMenuItem(
                                            text = { Text(stringResource(R.string.search_subfolders)) },
                                            trailingIcon = {
                                                Checkbox(checked = searchSubfolders, onCheckedChange = null)
                                            },
                                            onClick = {
                                                val newVal = !searchSubfolders
                                                searchSubfolders = newVal
                                                SettingsManager.setSearchSubfolders(context, newVal)
                                            }
                                        )
                                        DropdownMenuItem(
                                            text = { Text(stringResource(R.string.search_match_path)) },
                                            trailingIcon = {
                                                Checkbox(checked = searchMatchPath, onCheckedChange = null)
                                            },
                                            onClick = {
                                                appState.searchMatchPath = !searchMatchPath
                                            }
                                        )
                                        HorizontalDivider()
                                        DropdownMenuItem(
                                            text = { Text(stringResource(R.string.search_kind)) },
                                            onClick = { searchKindMenuExpanded = true },
                                            trailingIcon = { Icon(Icons.Default.ChevronRight, null) }
                                        )
                                        DropdownMenuItem(
                                            text = { Text(stringResource(R.string.search_and)) },
                                            onClick = {
                                                val next = searchQuery.text + " AND "
                                                searchQuery = TextFieldValue(next, TextRange(next.length))
                                                appState.searchQueryText = next
                                                searchOptionsMenuExpanded = false
                                                runCatching { searchFocusRequester.requestFocus() }
                                            }
                                        )
                                        DropdownMenuItem(
                                            text = { Text(stringResource(R.string.search_or)) },
                                            onClick = {
                                                val next = searchQuery.text + " OR "
                                                searchQuery = TextFieldValue(next, TextRange(next.length))
                                                appState.searchQueryText = next
                                                searchOptionsMenuExpanded = false
                                                runCatching { searchFocusRequester.requestFocus() }
                                            }
                                        )
                                        DropdownMenuItem(
                                            text = { Text(stringResource(R.string.search_not)) },
                                            onClick = {
                                                val next = searchQuery.text + " NOT "
                                                searchQuery = TextFieldValue(next, TextRange(next.length))
                                                appState.searchQueryText = next
                                                searchOptionsMenuExpanded = false
                                                runCatching { searchFocusRequester.requestFocus() }
                                            }
                                        )
                                        DropdownMenuItem(
                                            text = { Text(stringResource(R.string.search_ext)) },
                                            onClick = {
                                                val next = searchQuery.text + "*.zip "
                                                searchQuery = TextFieldValue(next, TextRange(next.length))
                                                appState.searchQueryText = next
                                                searchOptionsMenuExpanded = false
                                                runCatching { searchFocusRequester.requestFocus() }
                                            }
                                        )
                                    }
                                }
                            }

                            IconButton(onClick = {
                                appState.isSearchUIActive = false
                                searchQuery = TextFieldValue("")
                                appState.searchQueryText = ""
                                focusManager.clearFocus()
                                if (appState.isSearchMode) {
                                    appState.refresh() // Reset to normal view if search was closed
                                }
                            }) {
                                Icon(
                                    Icons.Default.Close,
                                    contentDescription = stringResource(R.string.close),
                                    modifier = Modifier.size(20.dp),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant
                                )
                            }
                        }
                    } else if (!appState.isAddressBarActive || appState.libraryItem == LibraryItem.Music) {
                        Row(
                            modifier = Modifier
                                .padding(horizontal = 4.dp)
                                .pointerInput(Unit) {
                                    awaitPointerEventScope {
                                        while (true) {
                                            val event = awaitPointerEvent()
                                            if (event.type == PointerEventType.Scroll) {
                                                val delta = event.changes.first().scrollDelta
                                                coroutineScope.launch {
                                                    breadcrumbScrollState.scrollBy(delta.y * 60f)
                                                }
                                            }
                                        }
                                    }
                                }
                                .horizontalScroll(breadcrumbScrollState),
                            verticalAlignment = CenterVertically
                        ) {
                            if (appState.libraryItem == LibraryItem.Music) {
                                Text(
                                    text = stringResource(R.string.menu_musicplayer),
                                    modifier = Modifier.padding(horizontal = 15.dp),
                                    style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.onSurface
                                )
                            } else if ((appState.libraryItem == LibraryItem.Gallery || appState.libraryItem == LibraryItem.Videos) && appState.currentPath != null) {
                                // Library root button (Gallery or Videos)
                                val rootLabel = if (appState.libraryItem == LibraryItem.Gallery) stringResource(R.string.nav_gallery) else stringResource(R.string.nav_video)
                                val rootItem = if (appState.libraryItem == LibraryItem.Gallery) LibraryItem.Gallery else LibraryItem.Videos

                                TextButton(
                                    onClick = { appState.navigateTo(null, null, libraryItem = rootItem, navAnimation = NavAnimationDirection.BACKWARD) },
                                    contentPadding = PaddingValues(horizontal = 12.dp)
                                ) {
                                    Text(
                                        text = rootLabel,
                                        style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp),
                                        color = MaterialTheme.colorScheme.onSurface)
                                }
                                Icon(painterResource(id = R.drawable.ic_breadcrumb_arrow), null, modifier = Modifier.size(16.dp))

                                if (appState.libraryItem == LibraryItem.Gallery) {
                                    // Gallery remains one-level (Albums)
                                    Text(
                                        text = appState.currentPath!!.name,
                                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                        style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                        color = MaterialTheme.colorScheme.primary)
                                } else {
                                    // Videos supports full hierarchical breadcrumbs
                                    visibleSegments.forEachIndexed { index, folderName ->
                                        val displayName = if (folderName == "0") stringResource(R.string.nav_internal_storage) else folderName
                                        val isLast = index == visibleSegments.size - 1

                                        val realIndex = if (zeroIndex != -1) zeroIndex + index else index
                                        val targetPathSegments = allSegments.take(realIndex + 1)
                                        val targetPathString = "/" + targetPathSegments.joinToString("/")
                                        val targetFile = File(targetPathString)

                                        val leavingFile = if (realIndex + 1 < allSegments.size) {
                                            val leavingPathSegments = allSegments.take(realIndex + 2)
                                            File("/" + leavingPathSegments.joinToString("/"))
                                        } else null

                                        TextButton(
                                            onClick = {
                                                appState.navigateTo(targetFile, null, libraryItem = LibraryItem.Videos, navAnimation = NavAnimationDirection.BACKWARD)
                                                appState.focusItemInList(leavingFile, null)
                                            },
                                            contentPadding = PaddingValues(horizontal = 12.dp),
                                            modifier = if (targetFile.isDirectory) Modifier.fileDropTarget(appState, destPath = targetFile) else Modifier
                                        ) {
                                            Text(
                                                text = displayName,
                                                style = MaterialTheme.typography.bodyMedium.copy(
                                                    fontSize = 13.sp,
                                                    fontWeight = if (isLast) FontWeight.Bold else FontWeight.Normal
                                                ),
                                                color = if (isLast) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface
                                            )
                                        }
                                        if (!isLast) {
                                            Icon(painterResource(id = R.drawable.ic_breadcrumb_arrow), null, modifier = Modifier.size(16.dp))
                                        }
                                    }
                                }
                            } else if (appState.libraryItem == LibraryItem.RecycleBin) {
                                Text(
                                    text = stringResource(R.string.nav_recycle_bin),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.Documents) {
                                Text(
                                    text = stringResource(R.string.nav_documents),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.Games) {
                                Text(
                                    text = stringResource(R.string.nav_game_saves),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.currentPath != null || appState.currentArchiveFile != null) {
                                visibleSegments.forEachIndexed { index, folderName ->
                                    val displayName = if (folderName == "0") stringResource(R.string.nav_internal_storage) else folderName

                                    val realIndex = if (zeroIndex != -1) zeroIndex + index else index
                                    val targetPathSegments = allSegments.take(realIndex + 1)
                                    val targetPathString = "/" + targetPathSegments.joinToString("/")
                                    val targetFile = File(targetPathString)

                                    val leavingFile = if (realIndex + 1 < allSegments.size) {
                                        val leavingPathSegments = allSegments.take(realIndex + 2)
                                        File("/" + leavingPathSegments.joinToString("/"))
                                    } else null

                                    TextButton(
                                        onClick = {
                                            if (appState.currentArchiveFile != null) {
                                                val archiveFile = appState.currentArchiveFile!!
                                                val archivePath = archiveFile.absolutePath
                                                if (targetPathString == archivePath) {
                                                    // Navigating to the root of the archive
                                                    appState.navigateTo(null, null, archiveFile = archiveFile, archivePath = "", navAnimation = NavAnimationDirection.BACKWARD)
                                                } else if (targetPathString.startsWith("$archivePath/")) {
                                                    // Navigating to a folder inside the archive
                                                    val innerPath = targetPathString.removePrefix("$archivePath/")
                                                    appState.navigateTo(null, null, archiveFile = archiveFile, archivePath = "$innerPath/", navAnimation = NavAnimationDirection.BACKWARD)
                                                } else {
                                                    // Navigating outside the archive
                                                    appState.navigateTo(targetFile, null, navAnimation = NavAnimationDirection.BACKWARD)
                                                }
                                            } else {
                                                appState.navigateTo(targetFile, null, navAnimation = NavAnimationDirection.BACKWARD)
                                            }
                                            appState.focusItemInList(leavingFile, null)
                                        },
                                        contentPadding = PaddingValues(horizontal = 12.dp),
                                        modifier = if (targetFile.isDirectory) Modifier.fileDropTarget(appState, destPath = targetFile) else Modifier
                                    ) {
                                        val isLast = index == visibleSegments.size - 1
                                        if (index == 0) {
                                            Icon(
                                                painter = IconHelper.rememberThemePainter(resId = R.drawable.ic_folder),
                                                contentDescription = null,
                                                modifier = Modifier.size(16.dp).padding(end = 4.dp),
                                                tint = if (isLast) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface
                                            )
                                        }
                                        Text(
                                            text = displayName,
                                            style = MaterialTheme.typography.bodyMedium.copy(
                                                fontSize = 13.sp,
                                                fontWeight = if (isLast) FontWeight.Bold else FontWeight.Normal
                                            ),
                                            color = if (isLast) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface
                                        )
                                    }
                                    if (index < visibleSegments.size - 1) {
                                        Icon(painterResource(id = R.drawable.ic_breadcrumb_arrow), null, modifier = Modifier.size(16.dp))
                                    }
                                }
                            } else if (appState.currentArchiveUri != null) {
                                // Breadcrumbs for URI-based archives
                                val archiveName = appState.currentName // This should be the archive file name
                                val innerSegments = appState.currentArchivePath.split("/").filter { it.isNotEmpty() }
                                val segments = listOf(archiveName) + innerSegments

                                segments.forEachIndexed { index, segment ->
                                    TextButton(
                                        onClick = {
                                            if (index == 0) {
                                                appState.navigateTo(null, null, archiveUri = appState.currentArchiveUri, archivePath = "", navAnimation = NavAnimationDirection.BACKWARD)
                                            } else {
                                                val targetInnerPath = innerSegments.take(index).joinToString("/") + "/"
                                                appState.navigateTo(null, null, archiveUri = appState.currentArchiveUri, archivePath = targetInnerPath, navAnimation = NavAnimationDirection.BACKWARD)
                                            }
                                        },
                                        contentPadding = PaddingValues(horizontal = 12.dp)
                                        // Drop target not supported for inside URI-based archives yet
                                    ) {
                                        val isLast = index == segments.size - 1
                                        Text(
                                            text = segment,
                                            style = MaterialTheme.typography.bodyMedium.copy(
                                                fontSize = 13.sp,
                                                fontWeight = if (isLast) FontWeight.Bold else FontWeight.Normal
                                            ),
                                            color = if (isLast) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface
                                        )
                                    }
                                    if (index < segments.size - 1) {
                                        Icon(painterResource(id = R.drawable.ic_breadcrumb_arrow), null, modifier = Modifier.size(16.dp))
                                    }
                                }
                            } else if (appState.currentSafUri != null) {
                                // Full breadcrumbs for SAF
                                val safItems = appState.safStack.toList() + listOfNotNull(appState.currentSafUri)
                                safItems.forEachIndexed { index, uri ->
                                    val doc = DocumentFile.fromTreeUri(context, uri)
                                    val displayName = doc?.name ?: stringResource(R.string.unknown)

                                    val leavingUri = if (index + 1 < safItems.size) safItems[index + 1] else null

                                    TextButton(
                                        onClick = {
                                            // Navigation in SAF breadcrumbs
                                            if (index < appState.safStack.size) {
                                                val targetUri = appState.safStack[index]
                                                // We need to truncate the stack to this point
                                                repeat(appState.safStack.size - index) {
                                                    appState.safStack.removeAt(appState.safStack.lastIndex)
                                                }
                                                appState.navigateTo(null, targetUri, navAnimation = NavAnimationDirection.BACKWARD)
                                                appState.focusItemInList(null, leavingUri)
                                            }
                                        },
                                        contentPadding = PaddingValues(horizontal = 12.dp),
                                        modifier = Modifier.fileDropTarget(appState, destSafUri = uri)
                                    ) {
                                        val isLast = index == safItems.size - 1
                                        Text(
                                            text = displayName,
                                            style = MaterialTheme.typography.bodyMedium.copy(
                                                fontSize = 13.sp,
                                                fontWeight = if (isLast) FontWeight.Bold else FontWeight.Normal
                                            ),
                                            color = if (isLast) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface
                                        )
                                    }
                                    if (index < safItems.size - 1) {
                                        Icon(painterResource(id = R.drawable.ic_breadcrumb_arrow), null, modifier = Modifier.size(16.dp))
                                    }
                                }
                            } else if (appState.currentNetworkProvider != null && appState.currentNetworkId != null) {
                                val provider = appState.currentNetworkProvider!!
                                val networkId = appState.currentNetworkId!!
                                val breadcrumbIds = remember(networkId) {
                                    buildList {
                                        var id: String? = networkId
                                        val root = provider.rootId()
                                        while (id != null) {
                                            add(id)
                                            if (id == root) break
                                            id = provider.parentId(id)
                                        }
                                    }.reversed()
                                }
                                breadcrumbIds.forEachIndexed { index, id ->
                                    TextButton(
                                        onClick = {
                                            if (id != networkId) {
                                                appState.navigateTo(
                                                    null, null,
                                                    networkProvider = provider,
                                                    networkId = id,
                                                    networkConnectionId = appState.currentNetworkConnectionId,
                                                    navAnimation = NavAnimationDirection.BACKWARD
                                                )
                                            }
                                        },
                                        contentPadding = PaddingValues(horizontal = 12.dp)
                                    ) {
                                        val isLast = index == breadcrumbIds.lastIndex
                                        Text(
                                            text = provider.displayName(id),
                                            style = MaterialTheme.typography.bodyMedium.copy(
                                                fontSize = 13.sp,
                                                fontWeight = if (isLast) FontWeight.Bold else FontWeight.Normal
                                            ),
                                            color = if (isLast) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface
                                        )
                                    }
                                    if (index < breadcrumbIds.lastIndex) {
                                        Icon(painterResource(id = R.drawable.ic_breadcrumb_arrow), null, modifier = Modifier.size(16.dp))
                                    }
                                }
                            } else if (appState.libraryItem == LibraryItem.Gallery || appState.libraryItem == LibraryItem.Videos) {
                                Text(
                                    text = if (appState.libraryItem == LibraryItem.Gallery) stringResource(R.string.nav_gallery) else stringResource(R.string.nav_video),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.Recent) {
                                Text(
                                    text = stringResource(R.string.nav_recent),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.Downloads) {
                                Text(
                                    text = stringResource(R.string.nav_downloads),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.Documents) {
                                Text(
                                    text = stringResource(R.string.nav_documents),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.Archives) {
                                Text(
                                    text = stringResource(R.string.nav_archives),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.Apks) {
                                Text(
                                    text = stringResource(R.string.nav_apks),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.Games) {
                                Text(
                                    text = stringResource(R.string.nav_game_saves),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else if (appState.libraryItem == LibraryItem.NetworkStorages) {
                                Text(
                                    text = stringResource(R.string.nav_network_storages),
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontSize = 13.sp, lineHeight = 20.sp, fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.primary
                                )
                            } else {
                                Text(
                                    text = stringResource(R.string.nav_home),
                                    modifier = Modifier.padding(horizontal = 15.dp),
                                    style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.onSurface
                                )
                            }
                        }
                    } else {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(start = 12.dp),
                            verticalAlignment = CenterVertically
                        ) {
                            BasicTextField(
                                value = textPathValue,
                                onValueChange = { textPathValue = it },
                                modifier = Modifier
                                    .weight(1f)
                                    .focusRequester(addressFocusRequester)
                                    .onFocusChanged { 
                                        if (it.isFocused) addressBarFocusedOnce = true
                                        if (appState.isAddressBarActive && addressBarFocusedOnce && !it.isFocused) appState.isAddressBarActive = false
                                    },
                                singleLine = true,
                                textStyle = MaterialTheme.typography.bodyMedium.copy(
                                    fontSize = 14.sp,
                                    color = MaterialTheme.colorScheme.onSurface
                                ),
                                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                                keyboardActions = KeyboardActions(
                                    onDone = {
                                        val input = textPathValue.text
                                        if (input.startsWith("/") || input.startsWith("content://")) {
                                            if (input.startsWith("/")) {
                                                val newFile = File(input)
                                                if (newFile.exists()) {
                                                    if (newFile.isDirectory) {
                                                        appState.navigateTo(newFile, null)
                                                        appState.isAddressBarActive = false
                                                        focusManager.clearFocus()
                                                    } else if (ZipUtils.isArchive(newFile.toUniversal())) {
                                                        appState.navigateTo(null, null, archiveFile = newFile, archivePath = "")
                                                        appState.isAddressBarActive = false
                                                        focusManager.clearFocus()
                                                    } else {
                                                        Toast.makeText(context, msgNotDirArchive, Toast.LENGTH_SHORT).show()
                                                    }
                                                } else {
                                                    Toast.makeText(context, msgFileNotFound, Toast.LENGTH_SHORT).show()
                                                }
                                            } else {
                                                appState.isAddressBarActive = false
                                                focusManager.clearFocus()
                                            }
                                        } else {
                                            Toast.makeText(context, msgInvalidPath, Toast.LENGTH_SHORT).show()
                                            textPathValue = TextFieldValue(currentPathString)
                                        }
                                    }
                                )
                            )

                            IconButton(onClick = {
                                appState.isAddressBarActive = false
                                focusManager.clearFocus()
                            }) {
                                Icon(
                                    Icons.Default.Close,
                                    contentDescription = stringResource(R.string.close),
                                    modifier = Modifier.size(20.dp),
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant
                                )
                            }
                        }
                    }
                }

            IndexStatusChip(onOpenInstantSearch = onOpenInstantSearch)

            if (!hideSearchButton) {
                SearchButton(appState = appState)
            }


            Box {
                IconButton(onClick = { optionsMenuExpanded = true }) {
                    Icon(Icons.Default.MoreVert, contentDescription = stringResource(R.string.options))
                }

                val hazeState = LocalHazeState.current
                DropdownMenu(
                    expanded = optionsMenuExpanded,
                    onDismissRequest = { optionsMenuExpanded = false },
                    modifier = Modifier.hazeBlur(
                        hazeState,
                        LocalExtendedColors.current.menuBackground.copy(alpha = 0.65f),
                        RoundedCornerShape(16.dp)
                    ),
                    shape = RoundedCornerShape(16.dp),
                    containerColor = Color.Transparent
                ) {
                    when (currentOptionsScreen) {
                        "MAIN" -> {
                            if (!isInVirtualStorage || appState.libraryItem == LibraryItem.Gallery) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.folder)) },
                                    leadingIcon = { Icon(Icons.Default.CreateNewFolder, null) },
                                    onClick = {
                                        optionsMenuExpanded = false
                                        appState.createNewFolder()
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_text_document)) },
                                    leadingIcon = { Icon(Icons.AutoMirrored.Filled.NoteAdd, null) },
                                    onClick = {
                                        optionsMenuExpanded = false
                                        appState.createNewFile()
                                    }
                                )
                                HorizontalDivider()
                            }

                            if (appState.libraryItem == LibraryItem.Music || appState.getCurrentStorageKey()?.startsWith("virtual://music") == true) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_music)) },
                                    leadingIcon = { Icon(Icons.Default.MusicNote, null) },
                                    trailingIcon = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                                    onClick = { currentOptionsScreen = "MUSIC_MANAGER" }
                                )
                                HorizontalDivider()
                            }

                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.menu_view)) },
                                leadingIcon = { Icon(Icons.Default.ViewModule, null) },
                                trailingIcon = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                                onClick = { currentOptionsScreen = "VIEW" }
                            )

                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.menu_sort)) },
                                leadingIcon = { Icon(Icons.AutoMirrored.Filled.List, null) },
                                trailingIcon = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                                onClick = { currentOptionsScreen = "SORT" }
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.menu_tools)) },
                                leadingIcon = { Icon(Icons.Filled.AppSettingsAlt, null) },
                                trailingIcon = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                                onClick = { currentOptionsScreen = "TOOLS" }
                            )

                            HorizontalDivider()

                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.settings)) },
                                onClick = {
                                    optionsMenuExpanded = false
                                    val intent = Intent(context, SettingsActivity::class.java).apply {
                                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                                    }
                                    context.startActivity(intent)
                                },
                                leadingIcon = { Icon(Icons.Default.Settings, stringResource(R.string.settings)) }
                            )

                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.close)) },
                                onClick = {
                                    optionsMenuExpanded = false
                                    coroutineScope.launch {
                                        CleanupManager.clearCache(context.applicationContext)
                                        (context as? android.app.Activity)?.finish()
                                    }
                                },
                                leadingIcon = { Icon(Icons.AutoMirrored.Filled.ExitToApp, stringResource(R.string.close)) }
                            )
                        }

                        "VIEW" -> {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.back), color = MaterialTheme.colorScheme.primary) },
                                leadingIcon = { Icon(Icons.AutoMirrored.Filled.ArrowBack, null, tint = MaterialTheme.colorScheme.primary) },
                                onClick = { currentOptionsScreen = "MAIN" }
                            )
                            HorizontalDivider()

                            val storageKey = appState.getCurrentStorageKey() ?: ""
                            val isMusic = appState.libraryItem == LibraryItem.Music || storageKey.startsWith("virtual://music") || storageKey.startsWith("virtual://playlist")

                            if (isMusic) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_gallery)) },
                                    leadingIcon = { Icon(Icons.Default.PhotoLibrary, null) },
                                    trailingIcon = { if (appState.activeViewMode == ViewMode.GALLERY) { Icon(Icons.Default.Done, null) } },
                                    onClick = {
                                        appState.folderConfigs.updateViewMode(ViewMode.GALLERY, appState.getCurrentStorageKey())
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_grid)) },
                                    leadingIcon = { Icon(Icons.Default.ViewModule, null) },
                                    trailingIcon = { if (appState.activeViewMode == ViewMode.GRID) { Icon(Icons.Default.Done, null) } },
                                    onClick = {
                                        appState.folderConfigs.updateViewMode(ViewMode.GRID, appState.getCurrentStorageKey())
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_music)) },
                                    leadingIcon = { Icon(Icons.Default.MusicNote, null) },
                                    trailingIcon = { if (appState.activeViewMode == ViewMode.MUSIC) { Icon(Icons.Default.Done, null) } },
                                    onClick = {
                                        appState.folderConfigs.updateViewMode(ViewMode.MUSIC, appState.getCurrentStorageKey())
                                        optionsMenuExpanded = false
                                    }
                                )
                            } else {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_details)) },
                                    leadingIcon = { Icon(Icons.AutoMirrored.Filled.ListAlt, null) },
                                    trailingIcon = { if (appState.activeViewMode == ViewMode.DETAILS) { Icon(Icons.Default.Done, null) } },
                                    onClick = {
                                        appState.folderConfigs.updateViewMode(ViewMode.DETAILS, appState.getCurrentStorageKey())
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_grid)) },
                                    leadingIcon = { Icon(Icons.Default.ViewModule, null) },
                                    trailingIcon = { if (appState.activeViewMode == ViewMode.GRID) { Icon(Icons.Default.Done, null) } },
                                    onClick = {
                                        appState.folderConfigs.updateViewMode(ViewMode.GRID, appState.getCurrentStorageKey())
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_gallery)) },
                                    leadingIcon = { Icon(Icons.Default.PhotoLibrary, null) },
                                    trailingIcon = { if (appState.activeViewMode == ViewMode.GALLERY) { Icon(Icons.Default.Done, null) } },
                                    onClick = {
                                        appState.folderConfigs.updateViewMode(ViewMode.GALLERY, appState.getCurrentStorageKey())
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_content)) },
                                    leadingIcon = { Icon(Icons.AutoMirrored.Filled.List, null) },
                                    trailingIcon = { if (appState.activeViewMode == ViewMode.CONTENT) { Icon(Icons.Default.Done, null) } },
                                    onClick = {
                                        appState.folderConfigs.updateViewMode(ViewMode.CONTENT, appState.getCurrentStorageKey())
                                        optionsMenuExpanded = false
                                    }
                                )
                            }

                            HorizontalDivider()

                            val showHidden = SettingsManager.showHiddenFiles.value
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.settings_show_hidden_files)) },
                                leadingIcon = { Icon(if (showHidden) Icons.Default.VisibilityOff else Icons.Default.Visibility, null) },
                                trailingIcon = {
                                    Checkbox(
                                        checked = showHidden,
                                        onCheckedChange = null
                                    )
                                },
                                onClick = {
                                    SettingsManager.setShowHiddenFiles(context, !showHidden)
                                }
                            )
                        }

                        "SORT" -> {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.back), color = MaterialTheme.colorScheme.primary) },
                                leadingIcon = { Icon(Icons.AutoMirrored.Filled.ArrowBack, null, tint = MaterialTheme.colorScheme.primary) },
                                onClick = { currentOptionsScreen = "MAIN" }
                            )
                            HorizontalDivider()

                            val storageKey = appState.getCurrentStorageKey() ?: ""
                            val isMusic = appState.libraryItem == LibraryItem.Music || storageKey.startsWith("virtual://music") || storageKey.startsWith("virtual://playlist")

                            if (isMusic) {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_by_song_name)) },
                                    leadingIcon = { Icon(Icons.Default.TextFormat, null) },
                                    trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.MUSIC_TITLE) },
                                    onClick = {
                                        appState.folderConfigs.toggleSort(FileColumnType.MUSIC_TITLE, storageKey) { appState.refresh() }
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_by_artist_name)) },
                                    leadingIcon = { Icon(Icons.Default.MusicNote, null) },
                                    trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.MUSIC_ARTIST) },
                                    onClick = {
                                        appState.folderConfigs.toggleSort(FileColumnType.MUSIC_ARTIST, storageKey) { appState.refresh() }
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_by_album_name)) },
                                    leadingIcon = { Icon(Icons.Default.Folder, null) },
                                    trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.MUSIC_ALBUM) },
                                    onClick = {
                                        appState.folderConfigs.toggleSort(FileColumnType.MUSIC_ALBUM, storageKey) { appState.refresh() }
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_by_publish_date)) },
                                    leadingIcon = { Icon(Icons.Default.DateRange, null) },
                                    trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.MUSIC_PUBLISHED) },
                                    onClick = {
                                        appState.folderConfigs.toggleSort(FileColumnType.MUSIC_PUBLISHED, storageKey) { appState.refresh() }
                                        optionsMenuExpanded = false
                                    }
                                )
                            } else {
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_by_name)) },
                                    leadingIcon = { Icon(Icons.Default.TextFormat, null) },
                                    trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.NAME) },
                                    onClick = {
                                        appState.folderConfigs.toggleSort(FileColumnType.NAME, appState.getCurrentStorageKey()) { appState.refresh() }
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_by_date)) },
                                    leadingIcon = { Icon(Icons.Default.DateRange, null) },
                                    trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.DATE) },
                                    onClick = {
                                        appState.folderConfigs.toggleSort(FileColumnType.DATE, appState.getCurrentStorageKey()) { appState.refresh() }
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_by_type)) },
                                    leadingIcon = { Icon(Icons.AutoMirrored.Filled.List, null) },
                                    trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.TYPE) },
                                    onClick = {
                                        appState.folderConfigs.toggleSort(FileColumnType.TYPE, appState.getCurrentStorageKey()) { appState.refresh() }
                                        optionsMenuExpanded = false
                                    }
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(R.string.menu_by_size)) },
                                    leadingIcon = { Icon(Icons.AutoMirrored.Filled.List, null) },
                                    trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.SIZE) },
                                    onClick = {
                                        appState.folderConfigs.toggleSort(FileColumnType.SIZE, appState.getCurrentStorageKey()) { appState.refresh() }
                                        optionsMenuExpanded = false
                                    }
                                )
                                if (isInRecycleBin) {
                                    DropdownMenuItem(
                                        text = { Text(stringResource(R.string.menu_by_date_deleted)) },
                                        leadingIcon = { Icon(Icons.Default.DateRange, null) },
                                        trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.DATE_DELETED) },
                                        onClick = {
                                            appState.folderConfigs.toggleSort(FileColumnType.DATE_DELETED, appState.getCurrentStorageKey()) { appState.refresh() }
                                            optionsMenuExpanded = false
                                        }
                                    )
                                    DropdownMenuItem(
                                        text = { Text(stringResource(R.string.menu_by_location)) },
                                        leadingIcon = { Icon(Icons.Default.LocationOn, null) },
                                        trailingIcon = { appState.folderConfigs.SortArrow(FileColumnType.DELETED_FROM) },
                                        onClick = {
                                            appState.folderConfigs.toggleSort(FileColumnType.DELETED_FROM, appState.getCurrentStorageKey()) { appState.refresh() }
                                            optionsMenuExpanded = false
                                        }
                                    )
                                }
                            }
                        }
                        "TOOLS" -> {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.back), color = MaterialTheme.colorScheme.primary) },
                                leadingIcon = { Icon(Icons.AutoMirrored.Filled.ArrowBack, null, tint = MaterialTheme.colorScheme.primary) },
                                onClick = { currentOptionsScreen = "MAIN" }
                            )
                            HorizontalDivider()

                            val isCommandBarVisible = SettingsManager.isCommandBarVisible.value
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.settings_command_bar)) },
                                leadingIcon = { Icon(Icons.Default.TextFormat, null) },
                                trailingIcon = {
                                    Checkbox(
                                        checked = isCommandBarVisible,
                                        onCheckedChange = null
                                    )
                                },
                                onClick = {
                                    SettingsManager.setCommandBarVisible(context, !isCommandBarVisible)
                                }
                            )

                            val isDetailsModeOn = SettingsManager.detailsMode.value != DetailsMode.OFF
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.settings_details_mode)) },
                                leadingIcon = { Icon(Icons.Default.Info, null) },
                                trailingIcon = {
                                    Checkbox(
                                        checked = isDetailsModeOn,
                                        onCheckedChange = null
                                    )
                                },
                                onClick = {
                                    SettingsManager.toggleDetailsMode(context)
                                }
                            )

                            val showHidden = SettingsManager.showHiddenFiles.value
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.settings_show_hidden_files)) },
                                leadingIcon = { Icon(if (showHidden) Icons.Default.VisibilityOff else Icons.Default.Visibility, null) },
                                trailingIcon = {
                                    Checkbox(
                                        checked = showHidden,
                                        onCheckedChange = null
                                    )
                                },
                                onClick = {
                                    SettingsManager.setShowHiddenFiles(context, !showHidden)
                                }
                            )

                            val iconSelection = SettingsManager.iconTouchSelection.value
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.settings_icon_selection)) },
                                leadingIcon = { Icon(Icons.Default.TouchApp, null) },
                                trailingIcon = {
                                    Checkbox(
                                        checked = iconSelection,
                                        onCheckedChange = null
                                    )
                                },
                                onClick = {
                                    SettingsManager.setIconTouchSelection(context, !iconSelection)
                                }
                            )
                        }

                        "MUSIC_MANAGER" -> {
                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.back), color = MaterialTheme.colorScheme.primary) },
                                leadingIcon = { Icon(Icons.AutoMirrored.Filled.ArrowBack, null, tint = MaterialTheme.colorScheme.primary) },
                                onClick = { currentOptionsScreen = "MAIN" }
                            )
                            HorizontalDivider()

                            val isFilterEnabled by SettingsManager.isMusicFilterEnabled
                            DropdownMenuItem(
                                text = {
                                    Row(verticalAlignment = CenterVertically) {
                                        Text(stringResource(R.string.menu_music_folders))
                                        if (isFilterEnabled) {
                                            Spacer(Modifier.weight(1f))
                                            Icon(Icons.Default.Check, null, modifier = Modifier.size(18.dp))
                                        }
                                    }
                                },
                                onClick = {
                                    optionsMenuExpanded = false
                                    if (!isFilterEnabled) {
                                        SettingsManager.setMusicFilterEnabled(context, true)
                                        appState.refresh()
                                    }
                                    appState.isConfiguringMusicFolders = true
                                },
                                leadingIcon = { Icon(Icons.Default.Folder, null) }
                            )

                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.menu_create_playlist)) },
                                onClick = {
                                    optionsMenuExpanded = false
                                    appState.createNewPlaylist()
                                },
                                leadingIcon = { Icon(Icons.AutoMirrored.Filled.PlaylistAdd, null) }
                            )

                            DropdownMenuItem(
                                text = { Text(stringResource(R.string.menu_sync_list)) },
                                onClick = {
                                    optionsMenuExpanded = false
                                    appState.scope.launch(Dispatchers.IO) {
                                        MusicMetadataManager.sync(appState.context, SettingsManager.musicFolders.value)
                                        GlobalEvents.triggerRefresh()
                                    }
                                },
                                leadingIcon = { Icon(Icons.Default.Sync, null) }
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun SearchButton(
    appState: FileExplorerState,
) {
    IconButton(onClick = {
        if (appState.isSearchUIActive) {
            appState.onSearchQueryChanged(
                appState.searchQueryText,
                SettingsManager.searchSubfolders.value,
                appState.searchMatchPath,
            )
        } else {
            appState.isSearchUIActive = true
            appState.isAddressBarActive = false
        }
    }) {
        Icon(Icons.Default.Search, contentDescription = stringResource(R.string.search))
    }
}

@Composable
fun NavigationControls(
    appState: FileExplorerState,
    onMenuClick: () -> Unit,
    showCancelButton: Boolean = false
) {
    var historyMenuExpanded by remember { mutableStateOf(false) }

    Row(verticalAlignment = CenterVertically) {
        if (appState.getScreenSize() == ScreenSize.SMALL) {
            IconButton(onClick = onMenuClick) {
                Icon(Icons.Default.Menu, contentDescription = stringResource(R.string.menu))
            }
        }

        // NAVIGATION GROUP (Back/Forward/History)
        val isSmall = appState.getScreenSize() == ScreenSize.SMALL
        if (!isSmall || !appState.isSearchUIActive) Row(verticalAlignment = CenterVertically) {
            IconButton(
                onClick = { appState.goBack() },
                enabled = appState.canGoBack
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.ArrowBack,
                    contentDescription = stringResource(R.string.back),
                    tint = if (appState.canGoBack) LocalContentColor.current
                    else LocalContentColor.current.copy(alpha = 0.3f)
                )
            }

            IconButton(
                onClick = { appState.goForward() },
                enabled = appState.canGoForward
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.ArrowForward,
                    contentDescription = stringResource(R.string.forward),
                    tint = if (appState.canGoForward) LocalContentColor.current
                    else LocalContentColor.current.copy(alpha = 0.3f)
                )
            }

            // UNIFIED HISTORY DROPDOWN (MOVE TO RIGHT OF FORWARD)
            if (appState.getScreenSize() != ScreenSize.SMALL) {
                Box {
                    IconButton(
                        onClick = { historyMenuExpanded = true },
                        enabled = appState.backStack.isNotEmpty() || appState.forwardStack.isNotEmpty(),
                        modifier = Modifier
                            .size(24.dp)
                            .padding(start = 4.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.KeyboardArrowDown,
                            contentDescription = stringResource(R.string.history),
                            modifier = Modifier.size(16.dp),
                            tint = if (appState.backStack.isNotEmpty() || appState.forwardStack.isNotEmpty()) LocalContentColor.current
                            else LocalContentColor.current.copy(
                                alpha = 0.3f
                            )
                        )
                    }

                    val hazeState = LocalHazeState.current
                    DropdownMenu(
                        expanded = historyMenuExpanded,
                        onDismissRequest = { historyMenuExpanded = false },
                        modifier = Modifier.hazeBlur(
                            hazeState,
                            LocalExtendedColors.current.menuBackground.copy(alpha = 0.65f),
                            RoundedCornerShape(16.dp)
                        ),
                        shape = RoundedCornerShape(16.dp),
                        containerColor = Color.Transparent
                    ) {
                        // Forward History (Latest at top)
                        appState.forwardStack.take(5)
                            .forEachIndexed { reversedIndex, location ->
                                val unifiedIndex =
                                    appState.backStack.size + 1 + (appState.forwardStack.size - 1 - reversedIndex)
                                DropdownMenuItem(
                                    text = {
                                        Text(
                                            appState.getLocationName(
                                                location
                                            ),
                                            maxLines = 1
                                        )
                                    },
                                    onClick = {
                                        appState.jumpToHistory(unifiedIndex)
                                        historyMenuExpanded = false
                                    }
                                )
                            }

                        // Current Location (with Checkmark)
                        val currentNav = NavLocation(
                            path = appState.currentPath,
                            uri = appState.currentSafUri,
                            archiveFile = appState.currentArchiveFile,
                            archiveUri = appState.currentArchiveUri,
                            archivePath = appState.currentArchivePath,
                            safStack = ArrayList(appState.safStack),
                            networkConnectionId = appState.currentNetworkConnectionId,
                            networkPath = appState.currentNetworkId
                        )
                        DropdownMenuItem(
                            text = {
                                Text(
                                    appState.getLocationName(currentNav),
                                    maxLines = 1,
                                    fontWeight = FontWeight.Bold
                                )
                            },
                            leadingIcon = {
                                Icon(
                                    Icons.Default.Check,
                                    null,
                                    modifier = Modifier.size(18.dp)
                                )
                            },
                            onClick = { historyMenuExpanded = false }
                        )

                        // Back History (Most recent just below current)
                        appState.backStack.asReversed().take(5)
                            .forEachIndexed { reversedIndex, location ->
                                val originalIndex =
                                    appState.backStack.size - 1 - reversedIndex
                                DropdownMenuItem(
                                    text = {
                                        Text(
                                            appState.getLocationName(
                                                location
                                            ),
                                            maxLines = 1
                                        )
                                    },
                                    onClick = {
                                        appState.jumpToHistory(originalIndex)
                                        historyMenuExpanded = false
                                    }
                                )
                            }
                    }
                }
            }
        }

        // UP BUTTON

        if (appState.getScreenSize() != ScreenSize.SMALL) {
            IconButton(
                onClick = { appState.goUp() },
                enabled = appState.canGoUp
            ) {
                Icon(
                    imageVector = Icons.Default.ArrowUpward,
                    contentDescription = stringResource(R.string.up),
                    tint = if (appState.canGoUp) LocalContentColor.current
                    else LocalContentColor.current.copy(alpha = 0.3f)
                )
            }

            // REFRESH / CANCEL BUTTON
            if (showCancelButton) {
                IconButton(onClick = { appState.cancelLoading() }) {
                    Icon(
                        Icons.Default.Close,
                        contentDescription = stringResource(R.string.cancel)
                    )
                }
            } else {
                // Show Refresh button if not loading, or if loading hasn't reached the 400ms mark yet
                IconButton(onClick = { if (!appState.isLoading) appState.refresh() }) {
                    Icon(
                        Icons.Default.Refresh,
                        contentDescription = stringResource(R.string.menu_refresh)
                    )
                }
            }
        }
    }
}

/**
 * Background-index status pill (wave 7): spinner + scanned count while
 * the first Rust index scan runs, check + indexed-file count when ready,
 * warning icon when the engine failed. Tapping opens Instant Search.
 */
@Composable
private fun IndexStatusChip(onOpenInstantSearch: () -> Unit) {
    val state by IndexManager.stateFlow().collectAsState()
    val scanning = state as? IndexManager.IndexState.Scanning
    val ready = state as? IndexManager.IndexState.Ready
    val failed = state is IndexManager.IndexState.Failed
    Row(
        modifier = Modifier
            .padding(horizontal = 4.dp)
            .clip(RoundedCornerShape(50))
            .background(MaterialTheme.colorScheme.secondaryContainer)
            .clickable { onOpenInstantSearch() }
            .padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        when {
            failed -> {
                Icon(
                    Icons.Default.Warning,
                    contentDescription = null,
                    modifier = Modifier.size(12.dp),
                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                )
                Spacer(Modifier.width(4.dp))
                Text(
                    "Index",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                    maxLines = 1,
                )
            }
            scanning != null || state is IndexManager.IndexState.Starting -> {
                CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 2.dp)
                Spacer(Modifier.width(4.dp))
                Text(
                    if (scanning != null && scanning.scannedFiles > 0) "${scanning.scannedFiles}" else "Index",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                    maxLines = 1,
                )
            }
            ready != null -> {
                Icon(
                    Icons.Default.Check,
                    contentDescription = null,
                    modifier = Modifier.size(12.dp),
                    tint = MaterialTheme.colorScheme.onSecondaryContainer,
                )
                Spacer(Modifier.width(4.dp))
                Text(
                    "${ready.files}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                    maxLines = 1,
                )
            }
        }
    }
}
