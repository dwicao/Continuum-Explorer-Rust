package com.troikoss.continuum_explorer.ui.components

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.troikoss.continuum_explorer.R
import com.troikoss.continuum_explorer.managers.UpdateManager

/**
 * Startup update prompt host (wave 3), rendered once from
 * `MainActivity` next to `CrashDialog`. Runs the throttled periodic
 * check (12 h, see [UpdateManager]) a few seconds after launch so it
 * never competes with first frame, and shows [UpdateAvailableDialog]
 * when a newer verified build is available.
 */
@Composable
fun AppUpdateHost() {
    val context = LocalContext.current
    var update by remember { mutableStateOf<UpdateManager.RemoteVersion?>(null) }

    LaunchedEffect(Unit) {
        if (UpdateManager.shouldRunPeriodicCheck(context)) {
            delay(4_000L)
            UpdateManager.checkForUpdate(context, manual = false)?.let { update = it }
        }
    }

    update?.let { remote ->
        UpdateAvailableDialog(
            remote = remote,
            onDismiss = { update = null },
            onSkip = {
                UpdateManager.setSkippedVersion(context, remote.versionCode)
                update = null
            },
        )
    }
}

/**
 * Shared update prompt used by the startup host and by the manual
 * "Check for updates" row in Settings. Download verifies size +
 * SHA-256 in [UpdateManager.downloadApk] before the system installer
 * is opened; a denied install permission routes to system settings
 * and the (cached, verified) APK can be retried from here.
 */
@Composable
fun UpdateAvailableDialog(
    remote: UpdateManager.RemoteVersion,
    onDismiss: () -> Unit,
    onSkip: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var downloading by remember(remote.tag) { mutableStateOf(false) }
    var progress by remember(remote.tag) { mutableStateOf(0f) }
    var error by remember(remote.tag) { mutableStateOf<String?>(null) }
    var needsPermission by remember(remote.tag) { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = { if (!downloading) onDismiss() },
        title = { Text(stringResource(R.string.update_dialog_title)) },
        text = {
            Column {
                Text(
                    stringResource(
                        R.string.update_dialog_version,
                        remote.versionName,
                        remote.versionCode.toString(),
                    )
                )
                if (remote.releaseNotes.isNotBlank()) {
                    Text(
                        text = remote.releaseNotes,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 300.dp)
                            .verticalScroll(rememberScrollState()),
                    )
                }
                if (downloading) {
                    LinearProgressIndicator(
                        progress = { progress },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Text(stringResource(R.string.update_downloading))
                }
                if (needsPermission) {
                    Text(stringResource(R.string.update_permission_needed))
                }
                error?.let { message ->
                    Text(
                        text = stringResource(R.string.update_failed_generic, message),
                        color = MaterialTheme.colorScheme.error,
                    )
                }
            }
        },
        confirmButton = {
            Button(
                enabled = !downloading,
                onClick = {
                    downloading = true
                    error = null
                    scope.launch {
                        try {
                            val apk = UpdateManager.downloadApk(context, remote) { done, total ->
                                progress = if (total > 0) done.toFloat() / total else 0f
                            }
                            when (UpdateManager.installApk(context, apk)) {
                                UpdateManager.InstallOutcome.LAUNCHED -> onDismiss()
                                UpdateManager.InstallOutcome.NEEDS_PERMISSION -> {
                                    needsPermission = true
                                    downloading = false
                                }
                            }
                        } catch (e: Exception) {
                            error = e.message ?: e.javaClass.simpleName
                            downloading = false
                        }
                    }
                },
            ) {
                Text(stringResource(R.string.update_download_install))
            }
        },
        dismissButton = {
            Row {
                TextButton(onClick = onSkip, enabled = !downloading) {
                    Text(stringResource(R.string.update_skip_version))
                }
                TextButton(onClick = onDismiss, enabled = !downloading) {
                    Text(stringResource(R.string.update_later))
                }
            }
        },
    )
}
