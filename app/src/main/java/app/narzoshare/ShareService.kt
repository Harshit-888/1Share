package app.narzoshare

import android.annotation.TargetApi
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.database.Cursor
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.TetheringInterface
import android.net.TetheringManager
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.PowerManager
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import java.net.Inet4Address
import java.util.concurrent.Executor

internal class ShareService : Service() {
    private val connectivity by lazy { getSystemService(ConnectivityManager::class.java) }
    private val notifications by lazy { getSystemService(NotificationManager::class.java) }
    private val wifi by lazy { applicationContext.getSystemService(WifiManager::class.java) }
    private val power by lazy { getSystemService(PowerManager::class.java) }

    private val thread = HandlerThread("NarzoShare-NetHints")
    private lateinit var worker: Handler
    private var multicastLock: WifiManager.MulticastLock? = null
    private var transferWakeLock: PowerManager.WakeLock? = null
    private var activeTransfers = 0
    private var destroyed = false

    private val wifiLinks = linkedMapOf<Network, LinkProperties>()
    private var tetheredNames = emptySet<String>()
    private var broadcastHotspotName: String? = null
    private var hotspotState = -1
    private var observing = false
    private var observingHotspot = false
    private var stopTetheringObserver: (() -> Unit)? = null

    private val wifiObserver = object : ConnectivityManager.NetworkCallback() {
        override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) {
            wifiLinks[network] = properties
            pushHintsToRust()
        }

        override fun onLost(network: Network) {
            wifiLinks.remove(network)
            pushHintsToRust()
        }
    }

    private val hotspotObserver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val state = intent.getIntExtra("wifi_state", -1)
            if (state == hotspotState) return
            hotspotState = state
            if (state == HOTSPOT_ENABLED) {
                broadcastHotspotName = intent.getStringExtra("android.net.wifi.extra.WIFI_AP_INTERFACE_NAME")
            } else if (state == HOTSPOT_DISABLING || state == HOTSPOT_DISABLED || state == HOTSPOT_FAILED) {
                broadcastHotspotName = null
            }
            pushHintsToRust()
        }
    }

    override fun onCreate() {
        super.onCreate()
        thread.start()
        worker = Handler(thread.looper)
        notifications.createNotificationChannel(
            NotificationChannel(CHANNEL, "Folder sharing", NotificationManager.IMPORTANCE_LOW)
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            NativeBridge.nativeStopService()
            stopSelf()
            return START_NOT_STICKY
        }

        val initial = buildNotification("Starting up", "Preparing the FTP server and local address.", false)
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(NOTIFICATION, initial, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE)
        } else {
            startForeground(NOTIFICATION, initial)
        }

        if (multicastLock == null) {
            multicastLock = wifi.createMulticastLock("NarzoShare:mDNS").apply {
                setReferenceCounted(false)
                runCatching { acquire() }
            }
        }

        NativeBridge.nativeInitService(this, filesDir.absolutePath, intent != null)

        if (!observing) {
            val request = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .build()
            connectivity.registerNetworkCallback(request, wifiObserver, worker)
            observingHotspot = runCatching {
                val filter = IntentFilter(HOTSPOT_STATE_ACTION)
                if (Build.VERSION.SDK_INT >= 33) {
                    registerReceiver(hotspotObserver, filter, null, worker, Context.RECEIVER_EXPORTED)
                } else {
                    registerReceiver(hotspotObserver, filter, null, worker)
                }
            }.isSuccess
            if (Build.VERSION.SDK_INT >= 36) {
                stopTetheringObserver = runCatching {
                    observeTethering(this, Executor { worker.post(it) }) { names ->
                        if (tetheredNames != names) {
                            tetheredNames = names
                            pushHintsToRust()
                        }
                    }
                }.getOrNull()
            }
            observing = true
            worker.post { pushHintsToRust() }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        stopTetheringObserver?.invoke()
        if (observingHotspot) unregisterReceiver(hotspotObserver)
        if (observing) connectivity.unregisterNetworkCallback(wifiObserver)
        NativeBridge.nativeStopService()
        NativeBridge.nativeDestroyService()
        runCatching { multicastLock?.let { if (it.isHeld) it.release() } }
        multicastLock = null
        synchronized(this) {
            destroyed = true
            activeTransfers = 0
            runCatching { transferWakeLock?.let { if (it.isHeld) it.release() } }
            transferWakeLock = null
        }
        thread.quitSafely()
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun pushHintsToRust() {
        val stationIfaces = wifiLinks.values.mapNotNull { it.interfaceName }.toTypedArray()
        val stationIps = wifiLinks.values
            .flatMap { it.linkAddresses }
            .mapNotNull { (it.address as? Inet4Address)?.hostAddress }
            .toTypedArray()
        val hotspotIfaces = (tetheredNames + listOfNotNull(broadcastHotspotName)).toTypedArray()
        NativeBridge.nativeUpdateNetworkHints(stationIfaces, stationIps, hotspotIfaces)
    }

    private fun buildNotification(title: String, detail: String, showStop: Boolean = true): Notification {
        val show = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        val stop = PendingIntent.getService(
            this, 1, Intent(this, ShareService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE
        )
        val builder = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(title)
            .setContentText(detail)
            .setContentIntent(show)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
        if (showStop) {
            builder.addAction(Notification.Action.Builder(null, "Stop sharing", stop).build())
        }
        return builder.build()
    }

    // --- Methods invoked from Rust via JNI ---

    fun updateNotification(title: String, detail: String) {
        notifications.notify(NOTIFICATION, buildNotification(title, detail, true))
    }

    @Synchronized
    fun acquireTransferWakeLock() {
        if (destroyed) return
        val lock = transferWakeLock ?: power.newWakeLock(
            PowerManager.PARTIAL_WAKE_LOCK,
            "NarzoShare:transfer"
        ).apply { setReferenceCounted(false) }
        transferWakeLock = lock
        if (!lock.isHeld) lock.acquire(60 * 60 * 1000L)
        activeTransfers++
    }

    @Synchronized
    fun releaseTransferWakeLock() {
        if (activeTransfers == 0) return
        activeTransfers--
        if (activeTransfers == 0) {
            transferWakeLock?.let { if (it.isHeld) it.release() }
        }
    }

    fun safStatRoot(treeUriString: String): String? {
        return runCatching {
            val tree = Uri.parse(treeUriString)
            val rootUri = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
            contentResolver.query(rootUri, SAF_COLUMNS, null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) packCursorRow(cursor) else null
            }
        }.getOrNull()
    }

    fun safListChildren(treeUriString: String, parentDocId: String): Array<String>? {
        return runCatching {
            val tree = Uri.parse(treeUriString)
            val childrenUri = DocumentsContract.buildChildDocumentsUriUsingTree(tree, parentDocId)
            contentResolver.query(childrenUri, SAF_COLUMNS, null, null, null)?.use { cursor ->
                val out = ArrayList<String>(cursor.count.coerceAtLeast(0))
                while (cursor.moveToNext()) {
                    out.add(packCursorRow(cursor))
                }
                out.toTypedArray()
            }
        }.getOrNull()
    }

    fun safOpenFd(treeUriString: String, docId: String, mode: String): Int {
        return runCatching {
            val tree = Uri.parse(treeUriString)
            val docUri = DocumentsContract.buildDocumentUriUsingTree(tree, docId)
            contentResolver.openFileDescriptor(docUri, mode)?.detachFd() ?: -1
        }.getOrDefault(-1)
    }

    fun safCreateDocument(treeUriString: String, parentDocId: String, mime: String, name: String): String? {
        return runCatching {
            val tree = Uri.parse(treeUriString)
            val parentUri = DocumentsContract.buildDocumentUriUsingTree(tree, parentDocId)
            val created = DocumentsContract.createDocument(contentResolver, parentUri, mime, name) ?: return null
            DocumentsContract.getDocumentId(created)
        }.getOrNull()
    }

    fun safDeleteDocument(treeUriString: String, docId: String): Boolean {
        return runCatching {
            val tree = Uri.parse(treeUriString)
            val docUri = DocumentsContract.buildDocumentUriUsingTree(tree, docId)
            DocumentsContract.deleteDocument(contentResolver, docUri)
        }.getOrDefault(false)
    }

    fun safRenameDocument(treeUriString: String, docId: String, newName: String): Boolean {
        return runCatching {
            val tree = Uri.parse(treeUriString)
            val docUri = DocumentsContract.buildDocumentUriUsingTree(tree, docId)
            DocumentsContract.renameDocument(contentResolver, docUri, newName) != null
        }.getOrDefault(false)
    }

    fun isVolumeWritable(volumeId: String): Boolean =
        availableVolumes(this).any { it.id == volumeId && it.writable }

    fun isVolumeAvailable(volumeId: String): Boolean =
        availableVolumes(this).any { it.id == volumeId }

    private fun packCursorRow(cursor: Cursor): String {
        val docId = escapeTab(cursor.getString(0).orEmpty())
        val name = escapeTab(cursor.getString(1).orEmpty())
        val isDir = if (cursor.getString(2) == Document.MIME_TYPE_DIR) "1" else "0"
        val size = cursor.getLong(3)
        val modified = cursor.getLong(4)
        val flags = cursor.getInt(5)
        return "$docId\t$name\t$isDir\t$size\t$modified\t$flags"
    }

    private fun escapeTab(s: String): String = buildString(s.length) {
        for (ch in s) {
            when (ch) {
                '\\' -> append("\\\\")
                '\t' -> append("\\t")
                '\n' -> append("\\n")
                '\r' -> append("\\r")
                else -> append(ch)
            }
        }
    }

    companion object {
        const val ACTION_STOP = "app.narzoshare.STOP"
        private const val NOTIFICATION = 7
        private const val CHANNEL = "folder_sharing"
        private const val HOTSPOT_STATE_ACTION = "android.net.wifi.WIFI_AP_STATE_CHANGED"
        private const val HOTSPOT_DISABLING = 10
        private const val HOTSPOT_DISABLED = 11
        private const val HOTSPOT_ENABLED = 13
        private const val HOTSPOT_FAILED = 14

        private val SAF_COLUMNS = arrayOf(
            Document.COLUMN_DOCUMENT_ID,
            Document.COLUMN_DISPLAY_NAME,
            Document.COLUMN_MIME_TYPE,
            Document.COLUMN_SIZE,
            Document.COLUMN_LAST_MODIFIED,
            Document.COLUMN_FLAGS,
        )
    }
}

@TargetApi(36)
private fun observeTethering(service: Service, executor: Executor, update: (Set<String>) -> Unit): () -> Unit {
    val manager = service.getSystemService(TetheringManager::class.java)
    val callback = object : TetheringManager.TetheringEventCallback {
        override fun onTetheredInterfacesChanged(interfaces: MutableSet<TetheringInterface>) {
            update(interfaces.filter { it.type == TetheringManager.TETHERING_WIFI }.map { it.getInterface() }.toSet())
        }
    }
    manager.registerTetheringEventCallback(executor, callback)
    return { runCatching { manager.unregisterTetheringEventCallback(callback) }; Unit }
}
