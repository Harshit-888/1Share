package app.narzoshare

internal object NativeBridge {
    init {
        System.loadLibrary("narzo_share")
    }

    external fun nativeInitService(service: ShareService, filesDir: String, startRequested: Boolean)
    external fun nativeStopService()
    external fun nativeDestroyService()
    external fun nativeUpdateNetworkHints(
        stationIfaces: Array<String>,
        stationIps: Array<String>,
        hotspotIfaces: Array<String>,
    )

    external fun nativeAttachActivity(activity: MainActivity, filesDir: String)
    external fun nativeDetachActivity()
    external fun nativeUpdateInsets(topDp: Float, bottomDp: Float, leftDp: Float, rightDp: Float, isDark: Boolean)
    external fun nativeOnFolderPicked(uri: String?, displayName: String?, writable: Boolean, errorMsg: String?)
    external fun nativeOnVolumesRefreshed(
        allFiles: Boolean,
        ids: Array<String>,
        names: Array<String>,
        roots: Array<String>,
        writables: Array<String>,
    )
    external fun nativeOnStartDispatched(ok: Boolean, errorMsg: String?)
    external fun nativeMigrateLegacySettings(
        filesDir: String,
        folderUri: String?,
        volumeId: String?,
        volumeRoot: String?,
        folderName: String?,
        password: String?,
        writable: Boolean,
        anonymous: Boolean,
        sharingWanted: Boolean,
    )
}
