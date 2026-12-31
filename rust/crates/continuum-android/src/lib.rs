//! JNI entry points for `com.troikoss.continuum_explorer.managers.RustBridge`.
//! The Kotlin shell loads `libcontinuum_explorer.so` (built in CI by
//! cargo-ndk into `jniLibs`) and calls these for the logic that now lives
//! in the Rust crates. Empty string / -1 / false means "no result": the
//! Kotlin wrapper falls back to its original implementation verbatim.
//! Every entry point runs under `catch_unwind`; a panic can never abort
//! the host JVM through this boundary.

use jni::objects::{JBooleanArray, JIntArray, JLongArray, JObject, JObjectArray, JString};
use jni::sys::{jboolean, jint, jlong};
use jni::JNIEnv;
use std::panic::{catch_unwind, AssertUnwindSafe};

fn version_string() -> String {
    format!("continuum-rust/{}", env!("CARGO_PKG_VERSION"))
}

fn read_string(env: &mut JNIEnv, value: &JString) -> String {
    env.get_string(value)
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn out_string<'local>(env: &mut JNIEnv<'local>, value: &str) -> JString<'local> {
    env.new_string(value).unwrap_or_else(|_| JString::default())
}

fn guard<T, F: FnOnce() -> T>(default: T, f: F) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(default)
}

fn read_bool_array(env: &mut JNIEnv, value: &JBooleanArray) -> Vec<bool> {
    let len = env.get_array_length(value).unwrap_or(0).max(0) as usize;
    let mut buf = vec![0 as jboolean; len];
    if len > 0 && env.get_boolean_array_region(value, 0, &mut buf).is_err() {
        return Vec::new();
    }
    buf.into_iter().map(|v| v != 0).collect()
}

fn read_long_array(env: &mut JNIEnv, value: &JLongArray) -> Vec<i64> {
    let len = env.get_array_length(value).unwrap_or(0).max(0) as usize;
    let mut buf = vec![0i64; len];
    if len > 0 && env.get_long_array_region(value, 0, &mut buf).is_err() {
        return Vec::new();
    }
    buf
}

fn read_string_array(env: &mut JNIEnv, value: &JObjectArray) -> Vec<String> {
    let len = env.get_array_length(value).unwrap_or(0).max(0) as usize;
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        match env.get_object_array_element(value, i as i32) {
            Ok(object) => {
                let text = JString::from(object);
                out.push(read_string(env, &text));
            }
            Err(_) => out.push(String::new()),
        }
    }
    out
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeVersion<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
) -> JString<'local> {
    out_string(&mut env, &version_string())
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativePing<
    'local,
>(
    _env: JNIEnv<'local>,
    _this: JObject<'local>,
) -> jboolean {
    1
}

/// Search: parse+evaluate one file against the query (port of
/// `SearchManager.matches`). Empty mime string means "no mime type".
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSearchMatches<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    name: JString<'local>,
    is_dir: jboolean,
    mime: JString<'local>,
    query: JString<'local>,
) -> jboolean {
    let name = read_string(&mut env, &name);
    let mime_text = read_string(&mut env, &mime);
    let query = read_string(&mut env, &query);
    let mime_opt = if mime_text.is_empty() { None } else { Some(mime_text.as_str()) };
    guard(false, || {
        continuum_domain::search::matches(&name, is_dir != 0, mime_opt, None, &query)
    }) as jboolean
}

/// Batch sort for NAME(0)/DATE(1)/SIZE(2) columns. Returns the index
/// permutation, or an empty array on any failure (Kotlin sorts itself).
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSortIndices<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    names: JObjectArray<'local>,
    is_dirs: JBooleanArray<'local>,
    lengths: JLongArray<'local>,
    modified: JLongArray<'local>,
    column: jint,
    ascending: jboolean,
) -> JIntArray<'local> {
    let empty = env.new_int_array(0).unwrap_or_default();
    let names = read_string_array(&mut env, &names);
    let dirs = read_bool_array(&mut env, &is_dirs);
    let lens = read_long_array(&mut env, &lengths);
    let mods = read_long_array(&mut env, &modified);
    let n = names.len().min(dirs.len()).min(lens.len()).min(mods.len());
    if n == 0 || n != names.len() {
        return empty;
    }
    let Some(col) = continuum_core::sort::SortColumn::from_code(column) else {
        return empty;
    };
    let indices = guard(Vec::new(), || {
        continuum_core::sort::sort_indices(&names, &dirs, &lens, &mods, col, ascending != 0)
    });
    match env.new_int_array(indices.len() as i32) {
        Ok(array) => {
            let _ = env.set_int_array_region(&array, 0, &indices);
            array
        }
        Err(_) => empty,
    }
}

/// Local directory listing as JSON array of domain FileEntry objects.
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeListDir<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> JString<'local> {
    let path = read_string(&mut env, &path);
    let json = guard(String::new(), || match continuum_fs::list_dir(&path) {
        Ok(entries) => serde_json::to_string(&entries).unwrap_or_default(),
        Err(_) => String::new(),
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeTreeSize<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> jlong {
    let path = read_string(&mut env, &path);
    guard(-1, || continuum_fs::tree_size(&path).unwrap_or(-1))
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeIsExternalStoragePath<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> jboolean {
    let path = read_string(&mut env, &path);
    guard(false, || continuum_core::is_external_storage_path(&path)) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFsTypeForPath<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> JString<'local> {
    let path = read_string(&mut env, &path);
    let result = guard(String::new(), || continuum_core::mounts::fs_type_for_path_str(&path));
    out_string(&mut env, &result)
}

/// ZIP entry listing as JSON (name/is_dir/size/compressed_size/mtime_ms).
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeZipList<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> JString<'local> {
    let path = read_string(&mut env, &path);
    let json = guard(String::new(), || match continuum_archive::list_entries(&path) {
        Ok(entries) => serde_json::to_string(&entries).unwrap_or_default(),
        Err(_) => String::new(),
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeZipExtract<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    archive: JString<'local>,
    entry: JString<'local>,
    dest: JString<'local>,
) -> jboolean {
    let archive = read_string(&mut env, &archive);
    let entry = read_string(&mut env, &entry);
    let dest = read_string(&mut env, &dest);
    guard(false, || continuum_archive::extract_entry(&archive, &entry, &dest).is_ok()) as jboolean
}

// --- FTP (plain, passive). Empty string / false = fall back to Kotlin. ---

fn ftp_connect(
    host: &str,
    port: jint,
    user: &str,
    pass: &str,
) -> Option<continuum_network::ftp::FtpClient> {
    continuum_network::ftp::FtpClient::connect(host, port.max(0) as u16, user, pass).ok()
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFtpList<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    path: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    let json = guard(String::new(), || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass) else {
            return String::new();
        };
        let result = match client.list(&path) {
            Ok(entries) => serde_json::to_string(&entries).unwrap_or_default(),
            Err(_) => String::new(),
        };
        client.quit();
        result
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFtpDownload<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    remote: JString<'local>,
    dest: JString<'local>,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let remote = read_string(&mut env, &remote);
    let dest = read_string(&mut env, &dest);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass) else {
            return false;
        };
        let ok = client.download(&remote, &dest).is_ok();
        client.quit();
        ok
    }) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFtpUpload<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    src: JString<'local>,
    remote: JString<'local>,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let src = read_string(&mut env, &src);
    let remote = read_string(&mut env, &remote);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass) else {
            return false;
        };
        let ok = client.upload(&src, &remote).is_ok();
        client.quit();
        ok
    }) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFtpDelete<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    path: JString<'local>,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass) else {
            return false;
        };
        let ok = client.delete(&path).is_ok();
        client.quit();
        ok
    }) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFtpMkdir<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    path: JString<'local>,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass) else {
            return false;
        };
        let ok = client.make_dir(&path).is_ok();
        client.quit();
        ok
    }) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFtpRename<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    from: JString<'local>,
    to: JString<'local>,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let from = read_string(&mut env, &from);
    let to = read_string(&mut env, &to);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass) else {
            return false;
        };
        let ok = client.rename(&from, &to).is_ok();
        client.quit();
        ok
    }) as jboolean
}

// --- WebDAV (plain HTTP only; HTTPS yields "" and Kotlin takes over). ---

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeWebDavList<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    base_url: JString<'local>,
    path: JString<'local>,
    user: JString<'local>,
    pass: JString<'local>,
) -> JString<'local> {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let json = guard(String::new(), || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new(&base_url, &user, &pass) else {
            return String::new();
        };
        match client.list(&path) {
            Ok(entries) => serde_json::to_string(&entries).unwrap_or_default(),
            Err(_) => String::new(),
        }
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeWebDavDownload<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    base_url: JString<'local>,
    path: JString<'local>,
    user: JString<'local>,
    pass: JString<'local>,
    dest: JString<'local>,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let dest = read_string(&mut env, &dest);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new(&base_url, &user, &pass) else {
            return false;
        };
        client.download(&path, &dest).is_ok()
    }) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeWebDavUpload<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    base_url: JString<'local>,
    path: JString<'local>,
    user: JString<'local>,
    pass: JString<'local>,
    src: JString<'local>,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let src = read_string(&mut env, &src);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new(&base_url, &user, &pass) else {
            return false;
        };
        client.upload(&src, &path).is_ok()
    }) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeWebDavDelete<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    base_url: JString<'local>,
    path: JString<'local>,
    user: JString<'local>,
    pass: JString<'local>,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new(&base_url, &user, &pass) else {
            return false;
        };
        client.delete(&path).is_ok()
    }) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeWebDavMkdir<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    base_url: JString<'local>,
    path: JString<'local>,
    user: JString<'local>,
    pass: JString<'local>,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new(&base_url, &user, &pass) else {
            return false;
        };
        client.make_dir(&path).is_ok()
    }) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeWebDavMove<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    base_url: JString<'local>,
    from: JString<'local>,
    to: JString<'local>,
    user: JString<'local>,
    pass: JString<'local>,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let from = read_string(&mut env, &from);
    let to = read_string(&mut env, &to);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new(&base_url, &user, &pass) else {
            return false;
        };
        client.move_path(&from, &to).is_ok()
    }) as jboolean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_shape() {
        assert!(version_string().starts_with("continuum-rust/"));
    }

    #[test]
    fn guard_recovers_from_panic() {
        let value: i32 = guard(-1, || panic!("boom"));
        assert_eq!(value, -1);
        assert_eq!(guard(3, || 3), 3);
    }
}
