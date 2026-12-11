package app.narzoshare

import android.content.Context
import android.os.Build
import android.os.Environment
import android.os.storage.StorageManager
import java.io.File

internal data class ShareVolume(val id: String, val name: String, val root: File, val writable: Boolean)

internal fun availableVolumes(context: Context): List<ShareVolume> {
    if (Build.VERSION.SDK_INT < 30 || !Environment.isExternalStorageManager()) return emptyList()
    return context.getSystemService(StorageManager::class.java).storageVolumes.mapNotNull { volume ->
        if (volume.state != Environment.MEDIA_MOUNTED && volume.state != Environment.MEDIA_MOUNTED_READ_ONLY) {
            return@mapNotNull null
        }
        val id = if (volume.isPrimary) "primary" else volume.uuid ?: return@mapNotNull null
        val root = volume.directory?.takeIf { it.isDirectory && it.canRead() } ?: return@mapNotNull null
        val name = if (volume.isPrimary) "Internal storage" else volume.getDescription(context)
        ShareVolume(id, name, root, volume.state == Environment.MEDIA_MOUNTED && root.canWrite())
    }
}
