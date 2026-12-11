package app.narzoshare

import android.Manifest
import android.app.Activity
import android.app.NativeActivity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.Settings
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController

class MainActivity : NativeActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        NativeBridge.nativeAttachActivity(this, filesDir.absolutePath)
        migrateLegacyPrefsIfNeeded()
        setupEdgeToEdge()
        refreshVolumes()
    }

    override fun onResume() {
        super.onResume()
        refreshVolumes()
    }

    override fun onDestroy() {
        NativeBridge.nativeDetachActivity()
        super.onDestroy()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        applySystemBarAppearance(isDarkTheme(newConfig))
        window.decorView.requestApplyInsets()
    }

    @Deprecated("Required for NativeActivity without AndroidX")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        when (requestCode) {
            REQ_FOLDER_PICKER -> handleFolderResult(resultCode, data)
            REQ_ALL_FILES -> refreshVolumes()
        }
    }

    @Deprecated("Required for NativeActivity without AndroidX")
    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == REQ_NOTIFICATIONS) {
            startShareService()
        }
    }

    private fun handleFolderResult(resultCode: Int, data: Intent?) {
        val uri = data?.data
        if (resultCode != Activity.RESULT_OK || uri == null) {
            NativeBridge.nativeOnFolderPicked(null, null, false, null)
            return
        }
        val flags = data.flags
        Thread {
            try {
                val modes = flags and (Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
                if (modes and Intent.FLAG_GRANT_READ_URI_PERMISSION == 0) {
                    throw SecurityException("No read access was granted")
                }
                val doc = DocumentsContract.buildDocumentUriUsingTree(uri, DocumentsContract.getTreeDocumentId(uri))
                val name = contentResolver.query(
                    doc,
                    arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME),
                    null,
                    null,
                    null,
                )?.use { if (it.moveToFirst()) it.getString(0) else null }
                    ?: throw SecurityException("Selected folder is unavailable")
                contentResolver.takePersistableUriPermission(uri, modes)
                val writable = (modes and Intent.FLAG_GRANT_WRITE_URI_PERMISSION) != 0
                NativeBridge.nativeOnFolderPicked(uri.toString(), name, writable, null)
            } catch (_: Exception) {
                NativeBridge.nativeOnFolderPicked(null, null, false, "Could not access that folder. Choose another folder.")
            }
        }.start()
    }

    private fun migrateLegacyPrefsIfNeeded() {
        val prefs = getSharedPreferences("share", MODE_PRIVATE)
        if (!prefs.contains("password") && !prefs.contains("folder") && !prefs.contains("volume")) return
        val volumeId = prefs.getString("volume", null)
        val volumeRoot = volumeId?.let { id -> availableVolumes(this).firstOrNull { it.id == id }?.root?.absolutePath }
        NativeBridge.nativeMigrateLegacySettings(
            filesDir.absolutePath,
            prefs.getString("folder", null),
            volumeId,
            volumeRoot,
            prefs.getString("folderName", ""),
            prefs.getString("password", null),
            prefs.getBoolean("writable", false),
            prefs.getBoolean("anonymous", false),
            prefs.getBoolean("sharingWanted", false),
        )
    }

    @Suppress("DEPRECATION")
    private fun setupEdgeToEdge() {
        window.statusBarColor = Color.TRANSPARENT
        window.navigationBarColor = Color.TRANSPARENT
        if (Build.VERSION.SDK_INT >= 29) {
            window.isNavigationBarContrastEnforced = false
        }
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
        } else {
            window.decorView.systemUiVisibility = (
                View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                    or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
            )
        }
        applySystemBarAppearance(isDarkTheme(resources.configuration))
        window.decorView.setOnApplyWindowInsetsListener { view, insets ->
            val density = resources.displayMetrics.density.coerceAtLeast(1f)
            val dark = isDarkTheme(resources.configuration)
            if (Build.VERSION.SDK_INT >= 30) {
                val sys = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
                NativeBridge.nativeUpdateInsets(
                    sys.top / density,
                    sys.bottom / density,
                    sys.left / density,
                    sys.right / density,
                    dark,
                )
            } else {
                NativeBridge.nativeUpdateInsets(
                    insets.systemWindowInsetTop / density,
                    insets.systemWindowInsetBottom / density,
                    insets.systemWindowInsetLeft / density,
                    insets.systemWindowInsetRight / density,
                    dark,
                )
            }
            view.onApplyWindowInsets(insets)
        }
    }

    @Suppress("DEPRECATION")
    private fun applySystemBarAppearance(dark: Boolean) {
        if (Build.VERSION.SDK_INT >= 30) {
            val mask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
            window.insetsController?.setSystemBarsAppearance(if (dark) 0 else mask, mask)
        } else {
            var flags = window.decorView.systemUiVisibility
            flags = if (dark) {
                flags and View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR.inv()
            } else {
                flags or View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR
            }
            window.decorView.systemUiVisibility = flags
        }
    }

    private fun isDarkTheme(config: Configuration): Boolean =
        (config.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES

    // --- Methods invoked by Rust via JNI ---

    fun openFolderPicker(initialUri: String?) {
        runOnUiThread {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION
                    or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                    or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
                    or Intent.FLAG_GRANT_PREFIX_URI_PERMISSION
            )
            if (!initialUri.isNullOrEmpty()) {
                intent.putExtra(DocumentsContract.EXTRA_INITIAL_URI, Uri.parse(initialUri))
            }
            try {
                @Suppress("DEPRECATION")
                startActivityForResult(intent, REQ_FOLDER_PICKER)
            } catch (_: android.content.ActivityNotFoundException) {
                NativeBridge.nativeOnFolderPicked(null, null, false, "The Android folder picker is unavailable.")
            }
        }
    }

    fun openAllFilesSettings() {
        if (Build.VERSION.SDK_INT < 30) return
        runOnUiThread {
            val pkgSettings = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:$packageName"))
            try {
                @Suppress("DEPRECATION")
                startActivityForResult(pkgSettings, REQ_ALL_FILES)
            } catch (_: android.content.ActivityNotFoundException) {
                try {
                    @Suppress("DEPRECATION")
                    startActivityForResult(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION), REQ_ALL_FILES)
                } catch (_: android.content.ActivityNotFoundException) {
                    NativeBridge.nativeOnStartDispatched(false, "Android did not provide an All files access settings screen.")
                }
            }
        }
    }

    fun requestNotificationPermissionAndStart() {
        runOnUiThread {
            val prefs = getPreferences(MODE_PRIVATE)
            if (Build.VERSION.SDK_INT >= 33
                && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
                && !prefs.getBoolean("asked", false)
            ) {
                prefs.edit().putBoolean("asked", true).apply()
                requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQ_NOTIFICATIONS)
            } else {
                startShareService()
            }
        }
    }

    fun startShareService() {
        runOnUiThread {
            try {
                startForegroundService(Intent(this, ShareService::class.java))
                NativeBridge.nativeOnStartDispatched(true, null)
            } catch (_: IllegalStateException) {
                NativeBridge.nativeOnStartDispatched(false, "Android could not start sharing. Try again from this screen.")
            }
        }
    }

    fun stopShareService() {
        runOnUiThread {
            stopService(Intent(this, ShareService::class.java))
        }
    }

    fun copyToClipboard(text: String) {
        runOnUiThread {
            getSystemService(ClipboardManager::class.java)
                .setPrimaryClip(ClipData.newPlainText("FTP address", text))
        }
    }

    fun refreshVolumes() {
        val allFiles = Build.VERSION.SDK_INT >= 30 && Environment.isExternalStorageManager()
        val list = availableVolumes(this)
        NativeBridge.nativeOnVolumesRefreshed(
            allFiles,
            list.map { it.id }.toTypedArray(),
            list.map { it.name }.toTypedArray(),
            list.map { it.root.absolutePath }.toTypedArray(),
            list.map { if (it.writable) "1" else "0" }.toTypedArray(),
        )
    }

    fun hasTreeWriteGrant(uriString: String): Boolean {
        val uri = Uri.parse(uriString)
        return contentResolver.persistedUriPermissions.any { it.uri == uri && it.isWritePermission }
    }

    fun isVolumeWritable(volumeId: String): Boolean =
        availableVolumes(this).any { it.id == volumeId && it.writable }

    fun isVolumeAvailable(volumeId: String): Boolean =
        availableVolumes(this).any { it.id == volumeId }

    private companion object {
        const val REQ_FOLDER_PICKER = 1001
        const val REQ_ALL_FILES = 1002
        const val REQ_NOTIFICATIONS = 1003
    }
}
