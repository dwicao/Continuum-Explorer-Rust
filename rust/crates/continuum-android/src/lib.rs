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

// --- FTP (passive; FTPS upgrade when use_tls). Empty/false = Kotlin fallback. ---

fn ftp_connect(
    host: &str,
    port: jint,
    user: &str,
    pass: &str,
    use_tls: bool,
    accept_untrusted: bool,
) -> Option<continuum_network::ftp::FtpClient> {
    continuum_network::ftp::FtpClient::connect(
        host,
        port.max(0) as u16,
        user,
        pass,
        use_tls,
        accept_untrusted,
    )
    .ok()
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
    use_tls: jboolean,
    accept_untrusted: jboolean,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    let json = guard(String::new(), || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass, use_tls != 0, accept_untrusted != 0) else {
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
    use_tls: jboolean,
    accept_untrusted: jboolean,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let remote = read_string(&mut env, &remote);
    let dest = read_string(&mut env, &dest);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass, use_tls != 0, accept_untrusted != 0) else {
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
    use_tls: jboolean,
    accept_untrusted: jboolean,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let src = read_string(&mut env, &src);
    let remote = read_string(&mut env, &remote);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass, use_tls != 0, accept_untrusted != 0) else {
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
    use_tls: jboolean,
    accept_untrusted: jboolean,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass, use_tls != 0, accept_untrusted != 0) else {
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
    use_tls: jboolean,
    accept_untrusted: jboolean,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass, use_tls != 0, accept_untrusted != 0) else {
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
    use_tls: jboolean,
    accept_untrusted: jboolean,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let from = read_string(&mut env, &from);
    let to = read_string(&mut env, &to);
    guard(false, || {
        let Some(mut client) = ftp_connect(&host, port, &user, &pass, use_tls != 0, accept_untrusted != 0) else {
            return false;
        };
        let ok = client.rename(&from, &to).is_ok();
        client.quit();
        ok
    }) as jboolean
}

// --- WebDAV (plain HTTP std client; HTTPS via reqwest, see network crate). ---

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
    accept_untrusted: jboolean,
) -> JString<'local> {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let json = guard(String::new(), || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new_tls(&base_url, &user, &pass, accept_untrusted != 0) else {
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
    accept_untrusted: jboolean,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let dest = read_string(&mut env, &dest);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new_tls(&base_url, &user, &pass, accept_untrusted != 0) else {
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
    accept_untrusted: jboolean,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let src = read_string(&mut env, &src);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new_tls(&base_url, &user, &pass, accept_untrusted != 0) else {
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
    accept_untrusted: jboolean,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new_tls(&base_url, &user, &pass, accept_untrusted != 0) else {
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
    accept_untrusted: jboolean,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let path = read_string(&mut env, &path);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new_tls(&base_url, &user, &pass, accept_untrusted != 0) else {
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
    accept_untrusted: jboolean,
) -> jboolean {
    let base_url = read_string(&mut env, &base_url);
    let from = read_string(&mut env, &from);
    let to = read_string(&mut env, &to);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    guard(false, || {
        let Ok(client) = continuum_network::webdav::WebDavClient::new_tls(&base_url, &user, &pass, accept_untrusted != 0) else {
            return false;
        };
        client.move_path(&from, &to).is_ok()
    }) as jboolean
}


// --- Wave 2: batch search, recursive search, fs ops, 7z, durations, tags, SFTP. ---
// Same contract as wave 1: empty/false = no result, Kotlin falls back verbatim.

/// Batch search filter: parse the query once, evaluate over arrays.
/// Returns per-entry match flags (empty array on any failure).
/// Empty mime string means "no mime type".
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSearchFilterBatch<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    names: JObjectArray<'local>,
    is_dirs: JBooleanArray<'local>,
    mimes: JObjectArray<'local>,
    query: JString<'local>,
) -> JBooleanArray<'local> {
    let empty = env.new_boolean_array(0).unwrap_or_default();
    let names = read_string_array(&mut env, &names);
    let dirs = read_bool_array(&mut env, &is_dirs);
    let mimes_raw = read_string_array(&mut env, &mimes);
    let query = read_string(&mut env, &query);
    let n = names.len().min(dirs.len()).min(mimes_raw.len());
    if n == 0 || n != names.len() {
        return empty;
    }
    let mimes: Vec<Option<String>> = mimes_raw
        .into_iter()
        .map(|m| if m.is_empty() { None } else { Some(m) })
        .collect();
    let flags = guard(Vec::new(), || {
        continuum_domain::search::filter_batch(&names, &dirs, &mimes, &query)
    });
    if flags.len() != n {
        return empty;
    }
    let jflags: Vec<jboolean> = flags.iter().map(|b| *b as jboolean).collect();
    match env.new_boolean_array(n as i32) {
        Ok(array) => {
            let _ = env.set_boolean_array_region(&array, 0, &jflags);
            array
        }
        Err(_) => empty,
    }
}

/// Single-call recursive local search (Rust walks; matches only).
/// JSON array of domain FileEntry objects; "" = fall back.
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSearchLocal<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    root: JString<'local>,
    query: JString<'local>,
    recursive: jboolean,
) -> JString<'local> {
    let root = read_string(&mut env, &root);
    let query = read_string(&mut env, &query);
    let json = guard(String::new(), || {
        let entries = continuum_fs::search_local(&root, &query, recursive != 0);
        serde_json::to_string(&entries).unwrap_or_default()
    });
    out_string(&mut env, &json)
}

/// Local fs mutations (recursive copy/move/delete live in Rust).
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFsCopy<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    src: JString<'local>,
    dest: JString<'local>,
) -> jboolean {
    let src = read_string(&mut env, &src);
    let dest = read_string(&mut env, &dest);
    guard(false, || continuum_fs::copy_path(&src, &dest).is_ok()) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFsMove<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    src: JString<'local>,
    dest: JString<'local>,
) -> jboolean {
    let src = read_string(&mut env, &src);
    let dest = read_string(&mut env, &dest);
    guard(false, || continuum_fs::move_path(&src, &dest).is_ok()) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFsDelete<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> jboolean {
    let path = read_string(&mut env, &path);
    guard(false, || continuum_fs::delete_path(&path).unwrap_or(false)) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFsCreateDir<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> jboolean {
    let path = read_string(&mut env, &path);
    guard(false, || continuum_fs::create_dir(&path).is_ok()) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFsCreateFile<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> jboolean {
    let path = read_string(&mut env, &path);
    guard(false, || continuum_fs::create_file(&path).is_ok()) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFsRename<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
    new_name: JString<'local>,
) -> jboolean {
    let path = read_string(&mut env, &path);
    let new_name = read_string(&mut env, &new_name);
    guard(false, || continuum_fs::rename_to(&path, &new_name).is_ok()) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFsSetLastModified<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
    ms: jlong,
) -> jboolean {
    let path = read_string(&mut env, &path);
    guard(false, || continuum_fs::set_last_modified_ms(&path, ms).unwrap_or(false)) as jboolean
}

/// 7z listing/extract via sevenz-rust (ZIP stays on the `zip` crate).
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSevenZipList<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    path: JString<'local>,
) -> JString<'local> {
    let path = read_string(&mut env, &path);
    let json = guard(String::new(), || match continuum_archive::list_7z_entries(&path) {
        Ok(entries) => serde_json::to_string(&entries).unwrap_or_default(),
        Err(_) => String::new(),
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSevenZipExtract<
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
    guard(false, || continuum_archive::extract_7z_entry(&archive, &entry, &dest).is_ok())
        as jboolean
}

/// Kotlin-exact duration formatting (`%02d:%02d` / `%d:%02d:%02d`).
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeFormatDurationMs<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    ms: jlong,
) -> JString<'local> {
    let text = guard(String::new(), || continuum_core::format_duration_ms(ms));
    out_string(&mut env, &text)
}

/// Batch audio tag scan (lofty): JSON array aligned with `paths`
/// (null entry = parse failed; Kotlin merges MediaMetadataRetriever).
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeScanAudioTags<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    paths: JObjectArray<'local>,
) -> JString<'local> {
    let paths = read_string_array(&mut env, &paths);
    if paths.is_empty() {
        return out_string(&mut env, "[]");
    }
    let json = guard(String::new(), || {
        let scanned = continuum_media::tags::scan_many(&paths);
        serde_json::to_string(&scanned).unwrap_or_default()
    });
    out_string(&mut env, &json)
}

// --- SFTP (russh). Header JSON on success; "" = Kotlin/JSch fallback. ---
// Header: {"pin":"algo:base64","fingerprint":"SHA256:..."}
// (list adds "entries":[...]). Kotlin drives the TOFU flow: probe first
// when no pin is stored, persist the pin, then call ops with the pin.

fn sftp_header(hk: &continuum_network::sftp::SftpHostKey) -> String {
    serde_json::json!({
        "pin": hk.pin,
        "fingerprint": hk.fingerprint,
    })
    .to_string()
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSftpProbe<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let json = guard(String::new(), || {
        match continuum_network::sftp::probe(&host, port.max(0) as u16, &user, &pass) {
            Ok(hk) if !hk.pin.is_empty() => sftp_header(&hk),
            _ => String::new(),
        }
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSftpList<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    path: JString<'local>,
    expected_pin: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    let pin = read_string(&mut env, &expected_pin);
    let json = guard(String::new(), || {
        match continuum_network::sftp::list(&host, port.max(0) as u16, &user, &pass, &path, &pin) {
            Ok((entries, hk)) => serde_json::json!({
                "pin": hk.pin,
                "fingerprint": hk.fingerprint,
                "entries": serde_json::to_value(&entries).unwrap_or(serde_json::Value::Null),
            })
            .to_string(),
            Err(_) => String::new(),
        }
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSftpDownload<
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
    expected_pin: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let remote = read_string(&mut env, &remote);
    let dest = read_string(&mut env, &dest);
    let pin = read_string(&mut env, &expected_pin);
    let json = guard(String::new(), || {
        match continuum_network::sftp::download(
            &host,
            port.max(0) as u16,
            &user,
            &pass,
            &remote,
            &dest,
            &pin,
        ) {
            Ok(hk) => sftp_header(&hk),
            Err(_) => String::new(),
        }
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSftpUpload<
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
    expected_pin: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let src = read_string(&mut env, &src);
    let remote = read_string(&mut env, &remote);
    let pin = read_string(&mut env, &expected_pin);
    let json = guard(String::new(), || {
        match continuum_network::sftp::upload(
            &host,
            port.max(0) as u16,
            &user,
            &pass,
            &src,
            &remote,
            &pin,
        ) {
            Ok(hk) => sftp_header(&hk),
            Err(_) => String::new(),
        }
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSftpRemove<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    path: JString<'local>,
    is_dir: jboolean,
    expected_pin: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    let pin = read_string(&mut env, &expected_pin);
    let json = guard(String::new(), || {
        match continuum_network::sftp::remove(
            &host,
            port.max(0) as u16,
            &user,
            &pass,
            &path,
            is_dir != 0,
            &pin,
        ) {
            Ok(hk) => sftp_header(&hk),
            Err(_) => String::new(),
        }
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSftpMkdir<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    path: JString<'local>,
    expected_pin: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let path = read_string(&mut env, &path);
    let pin = read_string(&mut env, &expected_pin);
    let json = guard(String::new(), || {
        match continuum_network::sftp::make_dir(
            &host,
            port.max(0) as u16,
            &user,
            &pass,
            &path,
            &pin,
        ) {
            Ok(hk) => sftp_header(&hk),
            Err(_) => String::new(),
        }
    });
    out_string(&mut env, &json)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSftpRename<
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
    expected_pin: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let from = read_string(&mut env, &from);
    let to = read_string(&mut env, &to);
    let pin = read_string(&mut env, &expected_pin);
    let json = guard(String::new(), || {
        match continuum_network::sftp::rename(
            &host,
            port.max(0) as u16,
            &user,
            &pass,
            &from,
            &to,
            &pin,
        ) {
            Ok(hk) => sftp_header(&hk),
            Err(_) => String::new(),
        }
    });
    out_string(&mut env, &json)
}


/// In-app updater decision (wave 3): parse+validate a version.json
/// manifest in Rust and decide update availability. Returns decision
/// JSON (with updateAvailable flag) or "" when invalid/untrusted —
/// Kotlin then tries its fallback parser or treats it as no-result.
#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeUpdateDecision<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    manifest_json: JString<'local>,
    current_code: jlong,
    current_name: JString<'local>,
) -> JString<'local> {
    let manifest_json = read_string(&mut env, &manifest_json);
    let current_name = read_string(&mut env, &current_name);
    let json = guard(String::new(), || {
        match continuum_core::updater::decide_update(&manifest_json, current_code, &current_name) {
            Some(decision) => serde_json::to_string(&decision).unwrap_or_default(),
            None => String::new(),
        }
    });
    out_string(&mut env, &json)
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

// ---------------------------------------------------------------------------
// Streaming op sessions (wave 4): scan / copy / search / content / dedupe /
// diff. Kotlin owns the Flow; Rust owns the worker threads. Poll-drain
// keeps JNI thread-safe (no upcalls into the VM from Rust threads).
// ---------------------------------------------------------------------------

fn op_event_to_json(event: &continuum_fs::ops::OpEvent) -> serde_json::Value {
    use continuum_fs::ops::OpEvent;
    match event {
        OpEvent::Progress {
            scanned_files,
            scanned_bytes,
            total_files,
            total_bytes,
            skipped,
        } => serde_json::json!({
            "type": "progress",
            "scannedFiles": scanned_files,
            "scannedBytes": scanned_bytes,
            "totalFiles": total_files,
            "totalBytes": total_bytes,
            "skipped": skipped,
        }),
        OpEvent::Hit {
            path,
            name,
            is_dir,
            size,
            mtime_ms,
            score,
        } => serde_json::json!({
            "type": "hit",
            "path": path,
            "name": name,
            "isDir": is_dir,
            "size": size,
            "mtimeMs": mtime_ms,
            "score": score,
        }),
        OpEvent::ContentHit { path, line, snippet } => serde_json::json!({
            "type": "contentHit",
            "path": path,
            "line": line,
            "snippet": snippet,
        }),
        OpEvent::Group { size, files } => serde_json::json!({
            "type": "group",
            "size": size,
            "files": files,
        }),
        OpEvent::DiffEntry { path, kind } => serde_json::json!({
            "type": "diff",
            "path": path,
            "kind": kind,
        }),
        OpEvent::Done { files, bytes } => serde_json::json!({
            "type": "done",
            "files": files,
            "bytes": bytes,
        }),
        OpEvent::Error { message } => serde_json::json!({
            "type": "error",
            "message": message,
        }),
    }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeOpOpen<'local>(
    mut env: JNIEnv<'local>,
    _class: JObject<'local>,
    config_json: JString<'local>,
) -> jlong {
    let config = read_string(&mut env, &config_json);
    let id = std::panic::catch_unwind(|| continuum_fs::ops::open_op(&config));
    match id {
        Ok(v) => v as jlong,
        Err(_) => 0,
    }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeOpPoll<'local>(
    mut env: JNIEnv<'local>,
    _class: JObject<'local>,
    session_id: jlong,
    max_events: jint,
) -> JString<'local> {
    let result = std::panic::catch_unwind(|| {
        let events = continuum_fs::ops::poll_op(session_id as u64, max_events.max(1) as usize);
        let arr: Vec<serde_json::Value> = events.iter().map(op_event_to_json).collect();
        serde_json::Value::Array(arr).to_string()
    });
    let text = result.unwrap_or_else(|_| "[]".to_string());
    out_string(&mut env, &text)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeOpPause<'local>(
    _env: JNIEnv<'local>,
    _class: JObject<'local>,
    session_id: jlong,
) -> jboolean {
    let ok = std::panic::catch_unwind(|| continuum_fs::ops::pause_op(session_id as u64));
    if ok.unwrap_or(false) { 1 as jboolean } else { 0 as jboolean }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeOpResume<'local>(
    _env: JNIEnv<'local>,
    _class: JObject<'local>,
    session_id: jlong,
) -> jboolean {
    let ok = std::panic::catch_unwind(|| continuum_fs::ops::resume_op(session_id as u64));
    if ok.unwrap_or(false) { 1 as jboolean } else { 0 as jboolean }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeOpCancel<'local>(
    _env: JNIEnv<'local>,
    _class: JObject<'local>,
    session_id: jlong,
) -> jboolean {
    let ok = std::panic::catch_unwind(|| continuum_fs::ops::cancel_op(session_id as u64));
    if ok.unwrap_or(false) { 1 as jboolean } else { 0 as jboolean }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeOpEntries<'local>(
    mut env: JNIEnv<'local>,
    _class: JObject<'local>,
    session_id: jlong,
    offset: jint,
    limit: jint,
) -> JString<'local> {
    let result = std::panic::catch_unwind(|| {
        let (total, page) = continuum_fs::ops::op_entries(
            session_id as u64,
            offset.max(0) as usize,
            limit.max(1) as usize,
        );
        let entries: Vec<serde_json::Value> = page
            .iter()
            .map(|e| {
                serde_json::json!({
                    "path": e.path,
                    "name": e.name,
                    "isDir": e.is_dir,
                    "size": e.size,
                    "mtimeMs": e.mtime_ms,
                })
            })
            .collect();
        serde_json::json!({"total": total, "entries": entries}).to_string()
    });
    let text = result.unwrap_or_else(|_| "{\"total\":0,\"entries\":[]}".to_string());
    out_string(&mut env, &text)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeOpResult<'local>(
    mut env: JNIEnv<'local>,
    _class: JObject<'local>,
    session_id: jlong,
) -> JString<'local> {
    let result = std::panic::catch_unwind(|| {
        continuum_fs::ops::op_result(session_id as u64)
            .map(|v| v.to_string())
            .unwrap_or_default()
    });
    let text = result.unwrap_or_default();
    out_string(&mut env, &text)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeOpClose<'local>(
    _env: JNIEnv<'local>,
    _class: JObject<'local>,
    session_id: jlong,
) {
    let _ = std::panic::catch_unwind(|| continuum_fs::ops::close_op(session_id as u64));
}

// ---------------------------------------------------------------------------
// LAN share server (wave 4): tiny blocking HTTP/1.1 server living in
// continuum-network; started/stopped from Kotlin while the share dialog is
// open. Port 0 = let the OS pick; the actual port is returned.
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeLanStart<'local>(
    mut env: JNIEnv<'local>,
    _class: JObject<'local>,
    root: JString<'local>,
    port: jint,
) -> jint {
    let root = read_string(&mut env, &root);
    let result = std::panic::catch_unwind(|| {
        continuum_network::lan::start_server(&root, port.max(0) as u16)
            .map(|actual| actual as jint)
            .unwrap_or(-1)
    });
    result.unwrap_or(-1)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeLanStop<'local>(
    _env: JNIEnv<'local>,
    _class: JObject<'local>,
) {
    let _ = std::panic::catch_unwind(continuum_network::lan::stop_server);
}

// ---------------------------------------------------------------------------
// TAR family (wave 4): .tar / .tar.gz / .tar.zst via continuum-archive.
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeTarList<'local>(
    mut env: JNIEnv<'local>,
    _class: JObject<'local>,
    path: JString<'local>,
) -> JString<'local> {
    let path = read_string(&mut env, &path);
    let result = std::panic::catch_unwind(|| {
        continuum_archive::list_tar(&path)
            .map(|entries| serde_json::to_string(&entries).unwrap_or_default())
            .unwrap_or_default()
    });
    let text = result.unwrap_or_default();
    out_string(&mut env, &text)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeTarExtract<'local>(
    mut env: JNIEnv<'local>,
    _class: JObject<'local>,
    archive: JString<'local>,
    entry: JString<'local>,
    dest: JString<'local>,
) -> jboolean {
    let archive = read_string(&mut env, &archive);
    let entry = read_string(&mut env, &entry);
    let dest = read_string(&mut env, &dest);
    let ok = std::panic::catch_unwind(|| {
        continuum_archive::extract_tar_entry(&archive, &entry, &dest).is_ok()
    });
    if ok.unwrap_or(false) { 1 as jboolean } else { 0 as jboolean }
}

// ---------------------------------------------------------------------------
// SMB (wave 5): continuum-network::smb over the pure-Rust `smb` crate.
// Failure sentinels (empty/false) keep the Kotlin smbj path in charge.
// ---------------------------------------------------------------------------

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSmbProbe<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    share: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let share = read_string(&mut env, &share);
    let text = guard(String::new(), || {
        continuum_network::smb::probe(&host, port.max(0) as u16, &user, &pass, &share)
    });
    out_string(&mut env, &text)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSmbList<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    share: JString<'local>,
    path: JString<'local>,
) -> JString<'local> {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let share = read_string(&mut env, &share);
    let path = read_string(&mut env, &path);
    let text = guard(String::new(), || {
        continuum_network::smb::list(&host, port.max(0) as u16, &user, &pass, &share, &path)
            .unwrap_or_default()
    });
    out_string(&mut env, &text)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSmbDownload<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    share: JString<'local>,
    remote: JString<'local>,
    dest: JString<'local>,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let share = read_string(&mut env, &share);
    let remote = read_string(&mut env, &remote);
    let dest = read_string(&mut env, &dest);
    let ok = guard(false, || {
        continuum_network::smb::download(
            &host,
            port.max(0) as u16,
            &user,
            &pass,
            &share,
            &remote,
            &dest,
        )
        .is_ok()
    });
    if ok { 1 as jboolean } else { 0 as jboolean }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSmbUpload<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    share: JString<'local>,
    src: JString<'local>,
    remote: JString<'local>,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let share = read_string(&mut env, &share);
    let src = read_string(&mut env, &src);
    let remote = read_string(&mut env, &remote);
    let ok = guard(false, || {
        continuum_network::smb::upload(&host, port.max(0) as u16, &user, &pass, &share, &src, &remote)
            .is_ok()
    });
    if ok { 1 as jboolean } else { 0 as jboolean }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSmbRemove<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    share: JString<'local>,
    path: JString<'local>,
    is_dir: jboolean,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let share = read_string(&mut env, &share);
    let path = read_string(&mut env, &path);
    let ok = guard(false, || {
        continuum_network::smb::remove(
            &host,
            port.max(0) as u16,
            &user,
            &pass,
            &share,
            &path,
            is_dir != 0,
        )
        .is_ok()
    });
    if ok { 1 as jboolean } else { 0 as jboolean }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSmbMkdir<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    host: JString<'local>,
    port: jint,
    user: JString<'local>,
    pass: JString<'local>,
    share: JString<'local>,
    path: JString<'local>,
) -> jboolean {
    let host = read_string(&mut env, &host);
    let user = read_string(&mut env, &user);
    let pass = read_string(&mut env, &pass);
    let share = read_string(&mut env, &share);
    let path = read_string(&mut env, &path);
    let ok = guard(false, || {
        continuum_network::smb::mkdir(&host, port.max(0) as u16, &user, &pass, &share, &path)
            .is_ok()
    });
    if ok { 1 as jboolean } else { 0 as jboolean }
}

// ---------------------------------------------------------------------------
// Archive creation (wave 5): items JSON = [["entryName","sourcePath"],...]
// ---------------------------------------------------------------------------

fn parse_archive_items(json: &str) -> Vec<(String, String)> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|it| {
            let a = it.as_array()?;
            Some((
                a.first()?.as_str()?.to_string(),
                a.get(1)?.as_str()?.to_string(),
            ))
        })
        .collect()
}

fn items_jni_call(
    env: &mut JNIEnv,
    dest: JString,
    items_json: JString,
    f: impl Fn(&str, &[(String, String)]) -> continuum_core::Result<()>,
) -> jboolean {
    let dest = read_string(env, &dest);
    let items_json = read_string(env, &items_json);
    let items = parse_archive_items(&items_json);
    let ok = guard(false, || f(&dest, &items).is_ok());
    if ok { 1 as jboolean } else { 0 as jboolean }
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeZipCreate<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    dest: JString<'local>,
    items_json: JString<'local>,
) -> jboolean {
    items_jni_call(&mut env, dest, items_json, continuum_archive::create_zip)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeZipAppend<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    dest: JString<'local>,
    items_json: JString<'local>,
) -> jboolean {
    items_jni_call(&mut env, dest, items_json, continuum_archive::append_zip)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeSevenZipCreate<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    dest: JString<'local>,
    items_json: JString<'local>,
) -> jboolean {
    items_jni_call(&mut env, dest, items_json, continuum_archive::create_7z)
}

#[no_mangle]
pub extern "system" fn Java_com_troikoss_continuum_1explorer_managers_RustBridge_nativeTarZstCreate<
    'local,
>(
    mut env: JNIEnv<'local>,
    _this: JObject<'local>,
    dest: JString<'local>,
    items_json: JString<'local>,
) -> jboolean {
    items_jni_call(&mut env, dest, items_json, continuum_archive::create_tar_zst)
}
