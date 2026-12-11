use std::fs::File;
use std::sync::{Mutex, OnceLock};

use jni::objects::{GlobalRef, JObject, JObjectArray, JString, JValue};
use jni::JavaVM;

use crate::storage::saf::SafDoc;
use crate::storage::StorageError;

struct PlatformBridge {
    vm: JavaVM,
    activity: Mutex<Option<GlobalRef>>,
    service: Mutex<Option<GlobalRef>>,
}

static BRIDGE: OnceLock<PlatformBridge> = OnceLock::new();

pub fn init_vm(vm: JavaVM) {
    let _ = BRIDGE.get_or_init(|| PlatformBridge {
        vm,
        activity: Mutex::new(None),
        service: Mutex::new(None),
    });
}

pub fn set_activity(activity: Option<GlobalRef>) {
    if let Some(bridge) = BRIDGE.get() {
        if let Ok(mut guard) = bridge.activity.lock() {
            *guard = activity;
        }
    }
}

pub fn set_service(service: Option<GlobalRef>) {
    if let Some(bridge) = BRIDGE.get() {
        if let Ok(mut guard) = bridge.service.lock() {
            *guard = service;
        }
    }
}

fn with_activity<R>(f: impl FnOnce(&mut jni::JNIEnv<'_>, &JObject<'_>) -> Option<R>) -> Option<R> {
    let bridge = BRIDGE.get()?;
    let target = bridge.activity.lock().ok()?.as_ref()?.clone();
    let mut env = bridge.vm.attach_current_thread().ok()?;
    f(&mut env, target.as_obj())
}

fn with_service<R>(f: impl FnOnce(&mut jni::JNIEnv<'_>, &JObject<'_>) -> Option<R>) -> Option<R> {
    let bridge = BRIDGE.get()?;
    let target = bridge.service.lock().ok()?.as_ref()?.clone();
    let mut env = bridge.vm.attach_current_thread().ok()?;
    f(&mut env, target.as_obj())
}

fn with_any_context<R>(f: impl FnOnce(&mut jni::JNIEnv<'_>, &JObject<'_>) -> Option<R>) -> Option<R> {
    let bridge = BRIDGE.get()?;
    let target = bridge
        .service
        .lock()
        .ok()
        .and_then(|g| g.as_ref().cloned())
        .or_else(|| bridge.activity.lock().ok().and_then(|g| g.as_ref().cloned()))?;
    let mut env = bridge.vm.attach_current_thread().ok()?;
    f(&mut env, target.as_obj())
}

pub fn open_folder_picker(initial_uri: Option<&str>) {
    with_activity(|env, act| {
        let juri = match initial_uri {
            Some(u) => env.new_string(u).ok()?.into(),
            None => JObject::null(),
        };
        let _ = env.call_method(
            act,
            "openFolderPicker",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&juri)],
        );
        Some(())
    });
}

pub fn open_all_files_settings() {
    with_activity(|env, act| {
        let _ = env.call_method(act, "openAllFilesSettings", "()V", &[]);
        Some(())
    });
}

pub fn request_start_sharing() {
    with_activity(|env, act| {
        let _ = env.call_method(act, "requestNotificationPermissionAndStart", "()V", &[]);
        Some(())
    });
}

pub fn stop_share_service() {
    with_activity(|env, act| {
        let _ = env.call_method(act, "stopShareService", "()V", &[]);
        Some(())
    });
}

pub fn copy_to_clipboard(text: &str) {
    with_activity(|env, act| {
        let jtext = env.new_string(text).ok()?;
        let _ = env.call_method(
            act,
            "copyToClipboard",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&jtext)],
        );
        Some(())
    });
}

pub fn refresh_volumes() {
    with_activity(|env, act| {
        let _ = env.call_method(act, "refreshVolumes", "()V", &[]);
        Some(())
    });
}

pub fn has_tree_write_grant(uri: &str) -> bool {
    with_activity(|env, act| {
        let juri = env.new_string(uri).ok()?;
        env.call_method(
            act,
            "hasTreeWriteGrant",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&juri)],
        )
        .ok()?
        .z()
        .ok()
    })
    .unwrap_or(false)
}

pub fn is_volume_writable(volume_id: &str) -> bool {
    with_any_context(|env, ctx| {
        let jid = env.new_string(volume_id).ok()?;
        env.call_method(
            ctx,
            "isVolumeWritable",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&jid)],
        )
        .ok()?
        .z()
        .ok()
    })
    .unwrap_or(false)
}

pub fn is_volume_available(volume_id: &str) -> bool {
    with_any_context(|env, ctx| {
        let jid = env.new_string(volume_id).ok()?;
        env.call_method(
            ctx,
            "isVolumeAvailable",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&jid)],
        )
        .ok()?
        .z()
        .ok()
    })
    .unwrap_or(true)
}

pub fn update_notification(title: &str, detail: &str) {
    with_service(|env, svc| {
        let jtitle = env.new_string(title).ok()?;
        let jdetail = env.new_string(detail).ok()?;
        let _ = env.call_method(
            svc,
            "updateNotification",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&jtitle), JValue::Object(&jdetail)],
        );
        Some(())
    });
}

pub fn acquire_transfer_wakelock() {
    with_service(|env, svc| {
        let _ = env.call_method(svc, "acquireTransferWakeLock", "()V", &[]);
        Some(())
    });
}

pub fn release_transfer_wakelock() {
    with_service(|env, svc| {
        let _ = env.call_method(svc, "releaseTransferWakeLock", "()V", &[]);
        Some(())
    });
}

pub fn saf_stat_root(tree_uri: &str) -> Result<SafDoc, StorageError> {
    let packed = with_service(|env, svc| {
        let juri = env.new_string(tree_uri).ok()?;
        let res = env
            .call_method(
                svc,
                "safStatRoot",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&juri)],
            )
            .ok()?
            .l()
            .ok()?;
        if res.is_null() {
            return None;
        }
        let jstr = JString::from(res);
        let text: String = env.get_string(&jstr).ok()?.into();
        Some(text)
    })
    .ok_or_else(|| StorageError::Unavailable("Shared folder is unavailable".into()))?;

    parse_saf_doc(&packed).ok_or_else(|| StorageError::Unavailable("Malformed SAF metadata".into()))
}

pub fn saf_list_children(tree_uri: &str, parent_doc_id: &str) -> Result<Vec<SafDoc>, StorageError> {
    with_service(|env, svc| {
        let juri = env.new_string(tree_uri).ok()?;
        let jpid = env.new_string(parent_doc_id).ok()?;
        let res = env
            .call_method(
                svc,
                "safListChildren",
                "(Ljava/lang/String;Ljava/lang/String;)[Ljava/lang/String;",
                &[JValue::Object(&juri), JValue::Object(&jpid)],
            )
            .ok()?
            .l()
            .ok()?;
        if res.is_null() {
            return None;
        }
        let arr = JObjectArray::from(res);
        let len = env.get_array_length(&arr).ok()?;
        let mut docs = Vec::with_capacity(len.max(0) as usize);
        for i in 0..len {
            let elem = env.get_object_array_element(&arr, i).ok()?;
            if elem.is_null() {
                continue;
            }
            let jstr = JString::from(elem);
            let parsed = env.get_string(&jstr).ok().map(String::from);
            if let Some(s) = parsed {
                if let Some(doc) = parse_saf_doc(&s) {
                    docs.push(doc);
                }
            }
        }
        Some(docs)
    })
    .ok_or_else(|| StorageError::Unavailable("Storage provider is unavailable".into()))
}

pub fn saf_open_file(tree_uri: &str, doc_id: &str, mode: &str) -> Result<File, StorageError> {
    let fd = with_service(|env, svc| {
        let juri = env.new_string(tree_uri).ok()?;
        let jid = env.new_string(doc_id).ok()?;
        let jmode = env.new_string(mode).ok()?;
        env.call_method(
            svc,
            "safOpenFd",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I",
            &[JValue::Object(&juri), JValue::Object(&jid), JValue::Object(&jmode)],
        )
        .ok()?
        .i()
        .ok()
    })
    .unwrap_or(-1);

    if fd < 0 {
        return Err(StorageError::Unavailable("File unavailable".into()));
    }
    #[cfg(unix)]
    unsafe {
        use std::os::fd::FromRawFd;
        Ok(File::from_raw_fd(fd))
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        Err(StorageError::Unavailable("Unsupported host platform".into()))
    }
}

pub fn saf_create_document(
    tree_uri: &str,
    parent_doc_id: &str,
    mime: &str,
    name: &str,
) -> Result<String, StorageError> {
    with_service(|env, svc| {
        let juri = env.new_string(tree_uri).ok()?;
        let jpid = env.new_string(parent_doc_id).ok()?;
        let jmime = env.new_string(mime).ok()?;
        let jname = env.new_string(name).ok()?;
        let res = env
            .call_method(
                svc,
                "safCreateDocument",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                &[
                    JValue::Object(&juri),
                    JValue::Object(&jpid),
                    JValue::Object(&jmime),
                    JValue::Object(&jname),
                ],
            )
            .ok()?
            .l()
            .ok()?;
        if res.is_null() {
            return None;
        }
        let jstr = JString::from(res);
        let text = env.get_string(&jstr).ok().map(String::from);
        text
    })
    .ok_or_else(|| StorageError::Unavailable("Could not create document".into()))
}

pub fn saf_delete_document(tree_uri: &str, doc_id: &str) -> Result<(), StorageError> {
    let ok = with_service(|env, svc| {
        let juri = env.new_string(tree_uri).ok()?;
        let jid = env.new_string(doc_id).ok()?;
        env.call_method(
            svc,
            "safDeleteDocument",
            "(Ljava/lang/String;Ljava/lang/String;)Z",
            &[JValue::Object(&juri), JValue::Object(&jid)],
        )
        .ok()?
        .z()
        .ok()
    })
    .unwrap_or(false);
    if ok {
        Ok(())
    } else {
        Err(StorageError::PermissionDenied)
    }
}

pub fn saf_rename_document(tree_uri: &str, doc_id: &str, new_name: &str) -> Result<(), StorageError> {
    let ok = with_service(|env, svc| {
        let juri = env.new_string(tree_uri).ok()?;
        let jid = env.new_string(doc_id).ok()?;
        let jname = env.new_string(new_name).ok()?;
        env.call_method(
            svc,
            "safRenameDocument",
            "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Z",
            &[JValue::Object(&juri), JValue::Object(&jid), JValue::Object(&jname)],
        )
        .ok()?
        .z()
        .ok()
    })
    .unwrap_or(false);
    if ok {
        Ok(())
    } else {
        Err(StorageError::PermissionDenied)
    }
}

fn parse_saf_doc(packed: &str) -> Option<SafDoc> {
    let mut fields = packed.split('\t');
    let doc_id = unescape_tab(fields.next()?);
    let name = unescape_tab(fields.next()?);
    let is_dir = fields.next()? == "1";
    let size = fields.next()?.parse::<u64>().ok()?;
    let modified_ms = fields.next()?.parse::<i64>().ok()?;
    let flags = fields.next()?.parse::<i32>().ok()?;
    Some(SafDoc {
        doc_id,
        name,
        is_dir,
        size,
        modified_ms,
        flags,
    })
}

fn unescape_tab(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}
