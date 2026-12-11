pub mod ftp;
pub mod mdns;
pub mod net_monitor;
pub mod platform;
pub mod state;
pub mod storage;
#[cfg(target_os = "android")]
pub mod ui;

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use jni::objects::{JClass, JObject, JObjectArray, JString};
use jni::sys::{jboolean, jfloat};
use jni::JNIEnv;
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use ftp::{FtpConfig, FtpController};
use mdns::{MdnsController, MdnsStatus};
use net_monitor::{list_ipv4_interfaces, run_netlink_watcher, select_endpoint, AndroidNetworkHints};
use state::{
    ServerStatus, SafeInsets, SettingsStore, ShareSettings, ShareState, ShareVolume,
    StorageLocation, ADDRESS,
};
use storage::saf::SafBackend;
use storage::volume::VolumeBackend;
use storage::StorageBackend;


pub struct UiSnapshot {
    pub settings: ShareSettings,
    pub state: ShareState,
    pub client_status: Option<String>,
    pub feedback: Option<String>,
    pub choosing_folder: bool,
    pub all_files_access: bool,
    pub volumes: Vec<ShareVolume>,
    pub insets: SafeInsets,
    pub dark_theme: bool,
    pub starting_grace_until: Option<Instant>,
}

static ENGINE: OnceLock<Arc<ShareEngine>> = OnceLock::new();

pub fn get_or_init_engine(files_dir: PathBuf) -> Arc<ShareEngine> {
    ENGINE
        .get_or_init(|| ShareEngine::new(files_dir))
        .clone()
}

fn try_engine() -> Option<Arc<ShareEngine>> {
    ENGINE.get().cloned()
}

struct EngineInner {
    settings: ShareSettings,
    state: ShareState,
    client_status: Option<String>,
    feedback: Option<String>,
    choosing_folder: bool,
    all_files_access: bool,
    volumes: Vec<ShareVolume>,
    insets: SafeInsets,
    dark_theme: bool,
    starting_grace_until: Option<Instant>,
    hints: AndroidNetworkHints,
    ftp_listening: bool,
    service_running: bool,
    sharing_generation: u64,
    mdns_status: Option<(Ipv4Addr, MdnsStatus)>,
    active_ip: Option<Ipv4Addr>,
    active_hotspot: bool,
    storage_error: bool,
    last_notif: Option<ServerStatus>,
}

pub struct ShareEngine {
    rt: Runtime,
    store: SettingsStore,
    inner: RwLock<EngineInner>,
    egui_ctx: Mutex<Option<egui::Context>>,
    ftp: FtpController,
    mdns: MdnsController,
    reconcile_tx: mpsc::UnboundedSender<()>,
}

impl ShareEngine {
    fn new(files_dir: PathBuf) -> Arc<Self> {
        let store = SettingsStore::new(&files_dir);
        let settings = store.load();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("narzo-net")
            .enable_io()
            .enable_time()
            .build()
            .expect("Tokio runtime init failed");

        let (reconcile_tx, reconcile_rx) = mpsc::unbounded_channel();

        let ftp = FtpController::spawn(
            rt.handle(),
            |listening| {
                if let Some(engine) = try_engine() {
                    engine.on_ftp_listen_changed(listening);
                }
            },
            |msg| {
                if let Some(engine) = try_engine() {
                    engine.on_client_feedback(msg);
                }
            },
        );

        let mdns = MdnsController::spawn(rt.handle(), |ip, status| {
            if let Some(engine) = try_engine() {
                engine.on_mdns_status(ip, status);
            }
        });

        let engine = Arc::new(Self {
            rt,
            store,
            inner: RwLock::new(EngineInner {
                settings,
                state: ShareState::default(),
                client_status: None,
                feedback: None,
                choosing_folder: false,
                all_files_access: false,
                volumes: Vec::new(),
                insets: SafeInsets::default(),
                dark_theme: false,
                starting_grace_until: None,
                hints: AndroidNetworkHints::default(),
                ftp_listening: false,
                service_running: false,
                sharing_generation: 0,
                mdns_status: None,
                active_ip: None,
                active_hotspot: false,
                storage_error: false,
                last_notif: None,
            }),
            egui_ctx: Mutex::new(None),
            ftp,
            mdns,
            reconcile_tx,
        });

        let netlink_tx = engine.reconcile_tx.clone();
        engine.rt.spawn(run_netlink_watcher(netlink_tx));
        engine.rt.spawn(run_reconcile_loop(Arc::downgrade(&engine), reconcile_rx));

        engine
    }

    pub fn set_egui_ctx(&self, ctx: Option<egui::Context>) {
        if let Ok(mut guard) = self.egui_ctx.lock() {
            *guard = ctx;
        }
    }

    fn wake_ui(&self) {
        if let Ok(guard) = self.egui_ctx.lock() {
            if let Some(ctx) = guard.as_ref() {
                ctx.request_repaint();
            }
        }
    }

    pub fn snapshot(&self) -> UiSnapshot {
        let guard = self.inner.read().unwrap();
        UiSnapshot {
            settings: guard.settings.clone(),
            state: guard.state.clone(),
            client_status: guard.client_status.clone(),
            feedback: guard.feedback.clone(),
            choosing_folder: guard.choosing_folder,
            all_files_access: guard.all_files_access,
            volumes: guard.volumes.clone(),
            insets: guard.insets,
            dark_theme: guard.dark_theme,
            starting_grace_until: guard.starting_grace_until,
        }
    }

    pub fn clear_feedback(&self) {
        if let Ok(mut guard) = self.inner.write() {
            guard.feedback = None;
        }
    }

    pub fn copy_address(&self, text: &str) {
        platform::copy_to_clipboard(text);
    }

    pub fn refresh_volumes(&self) {
        platform::refresh_volumes();
    }

    pub fn choose_folder(&self) {
        let initial = {
            let mut guard = self.inner.write().unwrap();
            if guard.choosing_folder || guard.state.status.is_running() {
                return;
            }
            guard.choosing_folder = true;
            guard.settings.tree_uri().map(str::to_string)
        };
        self.wake_ui();
        platform::open_folder_picker(initial.as_deref());
    }

    pub fn request_storage_access(&self) {
        platform::open_all_files_settings();
    }

    pub fn choose_volume(&self, volume: ShareVolume) {
        if !platform::is_volume_available(&volume.id) {
            platform::refresh_volumes();
            let mut guard = self.inner.write().unwrap();
            guard.feedback = Some("That storage is no longer available.".into());
            self.wake_ui();
            return;
        }
        {
            let mut guard = self.inner.write().unwrap();
            if guard.state.status.is_running() {
                return;
            }
            guard.settings.location = StorageLocation::Volume {
                id: volume.id,
                name: volume.name,
                root_path: volume.root_path,
            };
            guard.settings.writable = false;
            let _ = self.store.save(&guard.settings);
        }
        self.wake_ui();
    }

    pub fn set_writable(&self, writable: bool) {
        let current = {
            let guard = self.inner.read().unwrap();
            if guard.state.status.is_running() || !guard.settings.has_storage() {
                return;
            }
            guard.settings.clone()
        };
        if writable {
            let allowed = match &current.location {
                StorageLocation::Volume { id, .. } => platform::is_volume_writable(id),
                StorageLocation::Tree { uri, .. } => platform::has_tree_write_grant(uri),
                StorageLocation::None => false,
            };
            if !allowed {
                let mut guard = self.inner.write().unwrap();
                guard.feedback = Some("Android allows read-only access to this location.".into());
                self.wake_ui();
                return;
            }
        }
        {
            let mut guard = self.inner.write().unwrap();
            guard.settings.writable = writable;
            let _ = self.store.save(&guard.settings);
        }
        self.wake_ui();
    }

    pub fn set_anonymous(&self, anonymous: bool) {
        {
            let mut guard = self.inner.write().unwrap();
            if guard.state.status.is_running() {
                return;
            }
            guard.settings.anonymous = anonymous;
            let _ = self.store.save(&guard.settings);
        }
        self.wake_ui();
    }

    pub fn request_start(&self) {
        let selected = {
            let guard = self.inner.read().unwrap();
            if !guard.settings.has_storage() || guard.choosing_folder || guard.state.status.is_running() {
                return;
            }
            guard.settings.clone()
        };
        if let Some(vid) = selected.volume_id() {
            if !platform::is_volume_available(vid) {
                let mut guard = self.inner.write().unwrap();
                guard.feedback =
                    Some("Open the storage picker and check that the drive is mounted and has permission.".into());
                self.wake_ui();
                return;
            }
        }
        platform::request_start_sharing();
    }

    pub fn begin_starting_grace(&self) {
        {
            let mut guard = self.inner.write().unwrap();
            guard.starting_grace_until = Some(Instant::now() + Duration::from_millis(900));
            guard.settings.sharing_wanted = true;
            let _ = self.store.save(&guard.settings);
        }
        self.wake_ui();
    }

    pub fn stop_sharing(&self) {
        {
            let mut guard = self.inner.write().unwrap();
            guard.starting_grace_until = None;
            guard.settings.sharing_wanted = false;
            guard.service_running = false;
            guard.sharing_generation += 1;
            guard.active_ip = None;
            guard.ftp_listening = false;
            guard.mdns_status = None;
            guard.client_status = None;
            guard.state = ShareState::default();
            self.ftp.update(None);
            self.mdns.set_target(None);
            let _ = self.store.save(&guard.settings);
        }
        platform::stop_share_service();
        self.wake_ui();
    }

    pub fn on_service_start(&self) {
        {
            let mut guard = self.inner.write().unwrap();
            guard.service_running = true;
            guard.settings.sharing_wanted = true;
            if !guard.state.status.is_running() {
                guard.state = ShareState {
                    status: ServerStatus::Starting,
                    ip: None,
                    hotspot: false,
                };
            }
            let _ = self.store.save(&guard.settings);
        }
        self.refresh_derived_state();
        let _ = self.reconcile_tx.send(());
        self.wake_ui();
    }

    pub fn on_service_stop(&self) {
        {
            let mut guard = self.inner.write().unwrap();
            guard.settings.sharing_wanted = false;
            guard.service_running = false;
            guard.sharing_generation += 1;
            guard.starting_grace_until = None;
            guard.active_ip = None;
            guard.ftp_listening = false;
            guard.mdns_status = None;
            guard.client_status = None;
            guard.state = ShareState::default();
            guard.last_notif = None;
            self.ftp.update(None);
            self.mdns.set_target(None);
            let _ = self.store.save(&guard.settings);
        }
        let _ = self.reconcile_tx.send(());
        self.wake_ui();
    }

    fn on_ftp_listen_changed(&self, listening: bool) {
        {
            let mut guard = self.inner.write().unwrap();
            guard.ftp_listening = listening;
        }
        self.refresh_derived_state();
        self.wake_ui();
    }

    fn on_mdns_status(&self, ip: Ipv4Addr, status: MdnsStatus) {
        {
            let mut guard = self.inner.write().unwrap();
            if guard.active_ip != Some(ip) || guard.mdns_status == Some((ip, status)) {
                return;
            }
            guard.mdns_status = Some((ip, status));
        }
        self.refresh_derived_state();
        self.wake_ui();
    }

    fn on_client_feedback(&self, msg: &'static str) {
        {
            let mut guard = self.inner.write().unwrap();
            if guard.settings.sharing_wanted {
                guard.client_status = Some(msg.to_string());
            }
        }
        self.wake_ui();
    }

    fn reconcile_once(&self) {
        let (settings, hints, generation) = {
            let guard = self.inner.read().unwrap();
            if !guard.service_running || !guard.settings.sharing_wanted {
                return;
            }
            (guard.settings.clone(), guard.hints.clone(), guard.sharing_generation)
        };

        let ifaces = list_ipv4_interfaces();
        let next = select_endpoint(&ifaces, &hints);
        let next_ip = next.as_ref().map(|e| e.ip);
        let storage = next_ip.map(|_| open_storage_backend(&settings));

        let state_changed = {
            let mut guard = self.inner.write().unwrap();
            if !guard.service_running || guard.sharing_generation != generation || guard.settings != settings {
                return;
            }
            let address_changed = guard.active_ip != next_ip;
            let recovered = guard.storage_error;
            let next_hotspot = next.as_ref().is_some_and(|e| e.is_hotspot);
            let hotspot_changed = guard.active_hotspot != next_hotspot;
            guard.active_ip = next_ip;
            guard.active_hotspot = next_hotspot;
            if address_changed {
                guard.client_status = None;
                guard.mdns_status = None;
            }
            guard.storage_error = matches!(storage, Some(Err(_)));

            match (next_ip, storage) {
                (Some(ip), Some(Ok(storage))) if address_changed || recovered => {
                    self.ftp.update(Some(FtpConfig {
                        active_ip: Some(ip),
                        settings,
                        storage: Some(storage),
                    }));
                    self.mdns.set_target(Some(ip));
                }
                (_, Some(Err(err))) if address_changed || !recovered => {
                    log::warn!("Shared storage unavailable: {err}");
                    self.ftp.update(None);
                    self.mdns.set_target(None);
                }
                (None, None) if address_changed => {
                    self.ftp.update(None);
                    self.mdns.set_target(None);
                }
                _ => {}
            }
            address_changed || hotspot_changed || recovered != guard.storage_error
        };

        if state_changed {
            self.refresh_derived_state();
            self.wake_ui();
        }
    }

    fn fallback_reconcile_interval(&self) -> Option<Duration> {
        let guard = self.inner.read().unwrap();
        if !guard.service_running {
            return None;
        }
        // Network callbacks and netlink handle normal transitions. Keep a watchdog
        // for missed OEM hotspot events and storage media or permission changes.
        Some(Duration::from_secs(if guard.active_ip.is_none() || guard.storage_error {
            2
        } else {
            30
        }))
    }

    fn refresh_derived_state(&self) {
        let notif_update = {
            let mut guard = self.inner.write().unwrap();
            if !guard.settings.sharing_wanted {
                guard.state = ShareState::default();
                None
            } else {
                let status = match guard.active_ip {
                    None => ServerStatus::Waiting,
                    Some(_) if guard.storage_error => ServerStatus::FolderError,
                    Some(_) if !guard.ftp_listening => ServerStatus::ServerError,
                    Some(ip) => match guard.mdns_status {
                        Some((mip, MdnsStatus::Ready)) if mip == ip => ServerStatus::Ready,
                        Some((mip, MdnsStatus::Error)) if mip == ip => ServerStatus::AddressError,
                        _ => ServerStatus::Publishing,
                    },
                };
                let next_state = ShareState {
                    status,
                    ip: guard.active_ip,
                    hotspot: guard.active_hotspot,
                };
                guard.state = next_state;
                if guard.last_notif == Some(status) {
                    None
                } else {
                    guard.last_notif = Some(status);
                    let detail = if status.is_listening() { ADDRESS } else { status.detail() };
                    Some((status.label(), detail))
                }
            }
        };

        if let Some((title, detail)) = notif_update {
            platform::update_notification(title, detail);
        }
    }
}

fn open_storage_backend(settings: &ShareSettings) -> Result<StorageBackend, String> {
    match &settings.location {
        StorageLocation::None => Err("No storage selected".into()),
        StorageLocation::Volume { id, root_path, .. } => {
            if !platform::is_volume_available(id) {
                return Err("Selected volume unavailable".into());
            }
            let writable = settings.writable && platform::is_volume_writable(id);
            let backend = VolumeBackend::new(root_path, writable).map_err(|e| e.to_string())?;
            backend.verify_access().map_err(|e| format!("{e:?}"))?;
            Ok(StorageBackend::Volume(Arc::new(backend)))
        }
        StorageLocation::Tree { uri, .. } => {
            let backend = SafBackend::new(uri.clone(), settings.writable);
            backend.verify_access().map_err(|e| format!("{e:?}"))?;
            Ok(StorageBackend::Saf(Arc::new(backend)))
        }
    }
}

async fn run_reconcile_loop(
    engine: std::sync::Weak<ShareEngine>,
    mut rx: mpsc::UnboundedReceiver<()>,
) {
    loop {
        let Some(eng) = engine.upgrade() else {
            break;
        };
        let fallback = eng.fallback_reconcile_interval();
        drop(eng);
        let watchdog = async {
            match fallback {
                Some(delay) => tokio::time::sleep(delay).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            msg = rx.recv() => {
                if msg.is_none() { break; }
                // Coalesce bursty netlink and Android callback notifications.
                tokio::time::sleep(Duration::from_millis(60)).await;
                while rx.try_recv().is_ok() {}
            }
            _ = watchdog => {}
        }
        let Some(eng) = engine.upgrade() else {
            break;
        };
        eng.reconcile_once();
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("NarzoShare"),
    );

    if let Ok(vm) = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) } {
        platform::init_vm(vm);
    }

    let data_dir = app
        .internal_data_path()
        .unwrap_or_else(|| PathBuf::from("/data/data/app.narzoshare/files"));
    let engine = get_or_init_engine(data_dir);

    let options = eframe::NativeOptions {
        android_app: Some(app),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    let ui_engine = engine.clone();
    if let Err(err) = eframe::run_native(
        "1Share",
        options,
        Box::new(move |cc| Ok(Box::new(ui::NarzoApp::new(cc, ui_engine)))),
    ) {
        log::error!("eframe exited with error: {err}");
    }
}

// ---------- JNI Exports invoked from Kotlin minimal shell ----------

fn get_str(env: &mut JNIEnv<'_>, s: &JString<'_>) -> Option<String> {
    if s.is_null() {
        return None;
    }
    env.get_string(s).ok().map(Into::into)
}

fn get_str_array(env: &mut JNIEnv<'_>, arr: &JObjectArray<'_>) -> Vec<String> {
    if arr.is_null() {
        return Vec::new();
    }
    let Ok(len) = env.get_array_length(arr) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(len.max(0) as usize);
    for i in 0..len {
        let Ok(elem) = env.get_object_array_element(arr, i) else {
            continue;
        };
        if elem.is_null() {
            continue;
        }
        let jstr = JString::from(elem);
        let text = env.get_string(&jstr).ok().map(String::from);
        if let Some(s) = text {
            out.push(s);
        }
    }
    out
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeInitService(
    mut env: JNIEnv<'_>,
    _cls: JClass<'_>,
    service: JObject<'_>,
    files_dir: JString<'_>,
    start_requested: jboolean,
) {
    if let Ok(vm) = env.get_java_vm() {
        platform::init_vm(vm);
    }
    if let Ok(gref) = env.new_global_ref(service) {
        platform::set_service(Some(gref));
    }
    let Some(dir) = get_str(&mut env, &files_dir) else {
        return;
    };
    let engine = get_or_init_engine(PathBuf::from(dir));
    if start_requested != 0 {
        engine.on_service_start();
    } else {
        let wanted = engine.inner.read().unwrap().settings.sharing_wanted;
        if wanted {
            engine.on_service_start();
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeStopService(
    _env: JNIEnv<'_>,
    _cls: JClass<'_>,
) {
    if let Some(engine) = try_engine() {
        engine.on_service_stop();
    }
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeDestroyService(
    _env: JNIEnv<'_>,
    _cls: JClass<'_>,
) {
    platform::set_service(None);
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeUpdateNetworkHints(
    mut env: JNIEnv<'_>,
    _cls: JClass<'_>,
    station_ifaces: JObjectArray<'_>,
    station_ips: JObjectArray<'_>,
    hotspot_ifaces: JObjectArray<'_>,
) {
    let Some(engine) = try_engine() else {
        return;
    };
    let s_ifaces = get_str_array(&mut env, &station_ifaces);
    let s_ips: Vec<Ipv4Addr> = get_str_array(&mut env, &station_ips)
        .into_iter()
        .filter_map(|s| s.parse::<Ipv4Addr>().ok())
        .collect();
    let h_ifaces = get_str_array(&mut env, &hotspot_ifaces);
    {
        let mut guard = engine.inner.write().unwrap();
        guard.hints = AndroidNetworkHints {
            station_ifaces: s_ifaces,
            station_ips: s_ips,
            hotspot_ifaces: h_ifaces,
        };
    }
    let _ = engine.reconcile_tx.send(());
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeAttachActivity(
    mut env: JNIEnv<'_>,
    _cls: JClass<'_>,
    activity: JObject<'_>,
    files_dir: JString<'_>,
) {
    if let Ok(vm) = env.get_java_vm() {
        platform::init_vm(vm);
    }
    if let Ok(gref) = env.new_global_ref(activity) {
        platform::set_activity(Some(gref));
    }
    if let Some(dir) = get_str(&mut env, &files_dir) {
        let _ = get_or_init_engine(PathBuf::from(dir));
    }
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeDetachActivity(
    _env: JNIEnv<'_>,
    _cls: JClass<'_>,
) {
    platform::set_activity(None);
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeUpdateInsets(
    _env: JNIEnv<'_>,
    _cls: JClass<'_>,
    top_dp: jfloat,
    bottom_dp: jfloat,
    left_dp: jfloat,
    right_dp: jfloat,
    is_dark: jboolean,
) {
    let Some(engine) = try_engine() else {
        return;
    };
    {
        let mut guard = engine.inner.write().unwrap();
        guard.insets = SafeInsets {
            top: top_dp,
            bottom: bottom_dp,
            left: left_dp,
            right: right_dp,
        };
        guard.dark_theme = is_dark != 0;
    }
    engine.wake_ui();
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeOnFolderPicked(
    mut env: JNIEnv<'_>,
    _cls: JClass<'_>,
    uri: JString<'_>,
    display_name: JString<'_>,
    writable: jboolean,
    error_msg: JString<'_>,
) {
    let Some(engine) = try_engine() else {
        return;
    };
    let uri_opt = get_str(&mut env, &uri);
    let name_opt = get_str(&mut env, &display_name);
    let err_opt = get_str(&mut env, &error_msg);
    {
        let mut guard = engine.inner.write().unwrap();
        guard.choosing_folder = false;
        if let (Some(u), Some(n)) = (uri_opt, name_opt) {
            let keep_writable = guard.settings.writable && writable != 0;
            guard.settings.location = StorageLocation::Tree { uri: u, name: n };
            guard.settings.writable = keep_writable;
            let _ = engine.store.save(&guard.settings);
            guard.feedback = Some("Shared folder updated".into());
        } else if let Some(msg) = err_opt {
            guard.feedback = Some(msg);
        }
    }
    engine.wake_ui();
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeOnVolumesRefreshed(
    mut env: JNIEnv<'_>,
    _cls: JClass<'_>,
    all_files: jboolean,
    ids: JObjectArray<'_>,
    names: JObjectArray<'_>,
    roots: JObjectArray<'_>,
    writables: JObjectArray<'_>,
) {
    let Some(engine) = try_engine() else {
        return;
    };
    let v_ids = get_str_array(&mut env, &ids);
    let v_names = get_str_array(&mut env, &names);
    let v_roots = get_str_array(&mut env, &roots);
    let v_write = get_str_array(&mut env, &writables);
    let volumes: Vec<ShareVolume> = v_ids
        .into_iter()
        .zip(v_names)
        .zip(v_roots)
        .zip(v_write)
        .map(|(((id, name), root_path), w)| ShareVolume {
            id,
            name,
            root_path,
            writable: w == "1" || w == "true",
        })
        .collect();

    {
        let mut guard = engine.inner.write().unwrap();
        guard.all_files_access = all_files != 0;
        guard.volumes = volumes;
    }
    engine.wake_ui();
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeOnStartDispatched(
    mut env: JNIEnv<'_>,
    _cls: JClass<'_>,
    ok: jboolean,
    error_msg: JString<'_>,
) {
    let Some(engine) = try_engine() else {
        return;
    };
    if ok != 0 {
        engine.begin_starting_grace();
    } else if let Some(msg) = get_str(&mut env, &error_msg) {
        let mut guard = engine.inner.write().unwrap();
        guard.starting_grace_until = None;
        guard.feedback = Some(msg);
        engine.wake_ui();
    }
}

#[no_mangle]
pub extern "system" fn Java_app_narzoshare_NativeBridge_nativeMigrateLegacySettings(
    mut env: JNIEnv<'_>,
    _cls: JClass<'_>,
    files_dir: JString<'_>,
    folder_uri: JString<'_>,
    volume_id: JString<'_>,
    volume_root: JString<'_>,
    folder_name: JString<'_>,
    password: JString<'_>,
    writable: jboolean,
    anonymous: jboolean,
    sharing_wanted: jboolean,
) {
    let Some(dir) = get_str(&mut env, &files_dir) else {
        return;
    };
    let engine = get_or_init_engine(PathBuf::from(dir));
    if engine.store.exists() {
        // Still migrate only if current store has no storage configured yet
        if engine.inner.read().unwrap().settings.has_storage() {
            return;
        }
    }
    let f_uri = get_str(&mut env, &folder_uri);
    let v_id = get_str(&mut env, &volume_id);
    let v_root = get_str(&mut env, &volume_root).unwrap_or_default();
    let f_name = get_str(&mut env, &folder_name).unwrap_or_default();
    let pass = get_str(&mut env, &password).filter(|p| !p.is_empty());

    let loc = if let Some(id) = v_id {
        StorageLocation::Volume {
            id,
            name: f_name,
            root_path: v_root,
        }
    } else if let Some(uri) = f_uri {
        StorageLocation::Tree { uri, name: f_name }
    } else {
        StorageLocation::None
    };

    if matches!(loc, StorageLocation::None) && pass.is_none() {
        return;
    }

    let mut guard = engine.inner.write().unwrap();
    guard.settings.location = loc;
    if let Some(p) = pass {
        guard.settings.password = p;
    }
    guard.settings.writable = writable != 0;
    guard.settings.anonymous = anonymous != 0;
    guard.settings.sharing_wanted = sharing_wanted != 0;
    let _ = engine.store.save(&guard.settings);
    engine.wake_ui();
}
