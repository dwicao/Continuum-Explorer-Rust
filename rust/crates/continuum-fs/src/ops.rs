//! Streaming operation sessions (wave-4 foundation).
//!
//! Long-running local engines (index scan, copy queue, search, content
//! grep, duplicate hashing, folder diff) run on worker threads and
//! report through an event queue that Kotlin drains via poll — the JNI
//! boundary stays synchronous/coarse (no upcalls into the JVM), while
//! the Kotlin side exposes the stream as a `Flow`. Every session
//! supports pause/resume/cancel through shared atomic flags checked
//! between work items, which is what makes Transfer-Center style UIs
//! possible without blocking the UI thread.
//!
//! Wire shapes (all JSON):
//! - open: `{"kind":"scan"|"index"|"copy"|"search"|"content"|"dedupe"|"diff", ...}`
//! - poll events: tagged objects (`type`: progress/hit/contentHit/
//!   group/diffEntry/done/error)
//! - scan payload paging and dedupe/diff results via dedicated calls.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum OpEvent {
    Progress {
        scanned_files: u64,
        scanned_bytes: u64,
        total_files: Option<u64>,
        total_bytes: Option<u64>,
        skipped: u64,
    },
    Hit {
        path: String,
        name: String,
        is_dir: bool,
        size: i64,
        mtime_ms: i64,
        score: f32,
    },
    ContentHit {
        path: String,
        line: u64,
        snippet: String,
    },
    Group {
        size: i64,
        files: Vec<String>,
    },
    DiffEntry {
        path: String,
        kind: String,
    },
    Done {
        files: u64,
        bytes: u64,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanEntry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: i64,
    pub mtime_ms: i64,
}

struct IndexedEntry {
    entry: ScanEntry,
    name_lower: String,
    path_lower: String,
    ext_lower: String,
    parent_lower: String,
}

impl Clone for IndexedEntry {
    fn clone(&self) -> Self {
        Self {
            entry: self.entry.clone(),
            name_lower: self.name_lower.clone(),
            path_lower: self.path_lower.clone(),
            ext_lower: self.ext_lower.clone(),
            parent_lower: self.parent_lower.clone(),
        }
    }
}

impl IndexedEntry {
    fn new(entry: ScanEntry) -> Self {
        let name_lower = entry.name.to_lowercase();
        let path_lower = entry.path.to_lowercase();
        let ext_lower = if entry.is_dir {
            String::new()
        } else {
            name_lower
                .rsplit_once('.')
                .map(|(_, e)| e.to_string())
                .unwrap_or_default()
        };
        let parent_lower = Path::new(&entry.path)
            .parent()
            .map(|p| normalize_root(&p.to_string_lossy()).to_lowercase())
            .unwrap_or_default();
        Self {
            entry,
            name_lower,
            path_lower,
            ext_lower,
            parent_lower,
        }
    }
}

struct IndexState {
    entries: Arc<Vec<IndexedEntry>>,
    path_to_idx: HashMap<String, usize>,
}

impl IndexState {
    fn empty() -> Self {
        Self {
            entries: Arc::new(Vec::new()),
            path_to_idx: HashMap::new(),
        }
    }

    fn from_scan_entries(raw: Vec<ScanEntry>) -> Self {
        let mut path_to_idx = HashMap::with_capacity(raw.len());
        let mut items = Vec::with_capacity(raw.len());
        for (i, e) in raw.into_iter().enumerate() {
            path_to_idx.insert(e.path.clone(), i);
            items.push(IndexedEntry::new(e));
        }
        Self {
            entries: Arc::new(items),
            path_to_idx,
        }
    }

    fn rebuild_map(&mut self) {
        self.path_to_idx.clear();
        self.path_to_idx.reserve(self.entries.len());
        for (i, item) in self.entries.iter().enumerate() {
            self.path_to_idx.insert(item.entry.path.clone(), i);
        }
    }

    fn upsert(&mut self, item: IndexedEntry) {
        if let Some(&idx) = self.path_to_idx.get(&item.entry.path) {
            if let Some(slot) = Arc::make_mut(&mut self.entries).get_mut(idx) {
                *slot = item;
                return;
            }
        }
        let path = item.entry.path.clone();
        let vec = Arc::make_mut(&mut self.entries);
        let idx = vec.len();
        vec.push(item);
        self.path_to_idx.insert(path, idx);
    }

    fn remove_subtree(&mut self, path: &str) -> bool {
        let prefix = format!("{path}/");
        let has_hit = self.path_to_idx.contains_key(path)
            || self.entries.iter().any(|x| x.entry.path.starts_with(&prefix));
        if !has_hit {
            return false;
        }
        let before = self.entries.len();
        Arc::make_mut(&mut self.entries)
            .retain(|x| x.entry.path != path && !x.entry.path.starts_with(&prefix));
        if self.entries.len() != before {
            self.rebuild_map();
            true
        } else {
            false
        }
    }
}

struct Session {
    paused: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<VecDeque<OpEvent>>>,
    entries: Arc<Mutex<Vec<ScanEntry>>>,
    index: Arc<Mutex<Option<IndexState>>>,
    result: Arc<Mutex<Option<Value>>>,
}

impl Session {
    fn new() -> Arc<Self> {
        Arc::new(Session {
            paused: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
            finished: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
            events: Arc::new(Mutex::new(VecDeque::new())),
            entries: Arc::new(Mutex::new(Vec::new())),
            index: Arc::new(Mutex::new(None)),
            result: Arc::new(Mutex::new(None)),
        })
    }
    fn emit(&self, event: OpEvent) {
        if let Ok(mut q) = self.events.lock() {
            q.push_back(event);
        }
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    /// Blocks while paused; returns false when cancelled.
    fn wait_if_paused(&self) -> bool {
        while self.paused.load(Ordering::Relaxed) {
            if self.cancelled() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        !self.cancelled()
    }
    fn finish(&self) {
        self.finished.store(true, Ordering::Relaxed);
    }
    fn fail(&self, message: String) {
        self.emit(OpEvent::Error { message });
        self.finish();
    }
}

struct Registry {
    next_id: AtomicU64,
    sessions: Mutex<HashMap<u64, Arc<Session>>>,
}

fn registry() -> &'static Registry {
    static REG: OnceLock<Registry> = OnceLock::new();
    REG.get_or_init(|| Registry {
        next_id: AtomicU64::new(1),
        sessions: Mutex::new(HashMap::new()),
    })
}

fn get_session(id: u64) -> Option<Arc<Session>> {
    registry().sessions.lock().ok()?.get(&id).cloned()
}

fn register(session: Arc<Session>) -> u64 {
    let id = registry().next_id.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut map) = registry().sessions.lock() {
        map.insert(id, session);
    }
    id
}

fn spawn(session: Arc<Session>, body: impl FnOnce() + Send + 'static) {
    let runner = session.clone();
    let _ = std::thread::Builder::new()
        .name("continuum-op".to_string())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
            if result.is_err() {
                runner.fail("operation panicked".to_string());
            }
        });
}

/// Open a new operation session from a JSON parameter object.
/// Returns the session handle (0 on invalid parameters).
pub fn open_op(params_json: &str) -> u64 {
    let Ok(params) = serde_json::from_str::<Value>(params_json.trim()) else {
        return 0;
    };
    let Some(kind) = params.get("kind").and_then(Value::as_str) else {
        return 0;
    };
    let session = Session::new();
    let handle = register(session.clone());
    match kind {
        "index" => {
            let root = params["root"].as_str().unwrap_or("").to_string();
            let file = params["file"].as_str().unwrap_or("").to_string();
            if root.is_empty() || file.is_empty() {
                session.fail("missing root/file".into());
                return handle;
            }
            let session_arc = session.clone();
            spawn(session.clone(), move || {
                run_index(&session, &session_arc, &root, &file)
            });
        }
        "scan" => {
            let roots = string_array(&params, "roots");
            if roots.is_empty() {
                session.fail("missing roots".into());
                return handle;
            }
            spawn(session.clone(), move || run_scan(&session, &roots));
        }
        "copy" => {
            let src = params["src"].as_str().unwrap_or("").to_string();
            let dst_dir = params["dstDir"].as_str().unwrap_or("").to_string();
            let conflict = params["conflict"]
                .as_str()
                .unwrap_or("skip")
                .to_string();
            if src.is_empty() || dst_dir.is_empty() {
                session.fail("missing src/dstDir".into());
                return handle;
            }
            spawn(session.clone(), move || {
                run_copy(&session, &src, &dst_dir, &conflict)
            });
        }
        "search" => {
            let scan_id = params["scanSession"].as_u64().unwrap_or(0);
            let query = params["query"].as_str().unwrap_or("").to_string();
            let mode = params["mode"].as_str().unwrap_or("fuzzy").to_string();
            let limit = params["limit"].as_u64().unwrap_or(100) as usize;
            let opts = SearchOptions {
                scope_path: params
                    .get("scopePath")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| normalize_root(s).to_lowercase()),
                scope_recursive: params
                    .get("scopeRecursive")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                match_path: params
                    .get("matchPath")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                show_hidden: params
                    .get("showHidden")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                root_path: params
                    .get("rootPath")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| normalize_root(s).to_lowercase()),
            };
            spawn(session.clone(), move || {
                run_search(&session, scan_id, &query, &mode, limit, &opts)
            });
        }
        "content" => {
            let roots = string_array(&params, "roots");
            let needle = params["needle"].as_str().unwrap_or("").to_string();
            let limit = params["limit"].as_u64().unwrap_or(100) as usize;
            let case_sensitive = params["caseSensitive"].as_bool().unwrap_or(false);
            let max_bytes = params["maxFileBytes"].as_u64().unwrap_or(1_048_576);
            if roots.is_empty() || needle.is_empty() {
                session.fail("missing roots/needle".into());
                return handle;
            }
            spawn(session.clone(), move || {
                run_content(&session, &roots, &needle, limit, case_sensitive, max_bytes)
            });
        }
        "dedupe" => {
            let scan_id = params["scanSession"].as_u64().unwrap_or(0);
            let roots = string_array(&params, "roots");
            spawn(session.clone(), move || {
                run_dedupe(&session, scan_id, &roots)
            });
        }
        "diff" => {
            let left = params["left"].as_str().unwrap_or("").to_string();
            let right = params["right"].as_str().unwrap_or("").to_string();
            let use_hash = params["hash"].as_bool().unwrap_or(false);
            if left.is_empty() || right.is_empty() {
                session.fail("missing left/right".into());
                return handle;
            }
            spawn(session.clone(), move || {
                run_diff(&session, &left, &right, use_hash)
            });
        }
        _ => {
            session.fail(format!("unknown kind: {kind}"));
        }
    }
    handle
}

fn string_array(params: &Value, key: &str) -> Vec<String> {
    params
        .get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Drain up to `max` pending events. Empty when the queue is momentarily
/// empty; Kotlin loops until a Done/Error event or `is_finished`.
pub fn poll_op(id: u64, max: usize) -> Vec<OpEvent> {
    let Some(session) = get_session(id) else {
        return vec![OpEvent::Error {
            message: "session missing".into(),
        }];
    };
    let Ok(mut q) = session.events.lock() else {
        return Vec::new();
    };
    let n = max.min(q.len());
    q.drain(..n).collect()
}

pub fn pause_op(id: u64) -> bool {
    match get_session(id) {
        Some(s) => {
            s.paused.store(true, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

pub fn resume_op(id: u64) -> bool {
    match get_session(id) {
        Some(s) => {
            s.paused.store(false, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

pub fn cancel_op(id: u64) -> bool {
    match get_session(id) {
        Some(s) => {
            s.cancel.store(true, Ordering::Relaxed);
            s.paused.store(false, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

pub fn is_finished(id: u64) -> bool {
    match get_session(id) {
        Some(s) => s.finished.load(Ordering::Relaxed),
        None => true,
    }
}

pub fn close_op(id: u64) -> bool {
    if let Some(session) = get_session(id) {
        session.stop.store(true, Ordering::Relaxed);
    }
    registry()
        .sessions
        .lock()
        .map(|mut m| m.remove(&id).is_some())
        .unwrap_or(false)
}

/// Page through a scan or index session's collected entries (analyzer/index UI).
pub fn op_entries(id: u64, offset: usize, limit: usize) -> (usize, Vec<ScanEntry>) {
    let Some(session) = get_session(id) else {
        return (0, Vec::new());
    };
    if let Ok(guard) = session.index.lock() {
        if let Some(state) = guard.as_ref() {
            let total = state.entries.len();
            let slice = state
                .entries
                .iter()
                .skip(offset)
                .take(limit.max(1))
                .map(|ie| ie.entry.clone())
                .collect();
            return (total, slice);
        }
    }
    let Ok(entries) = session.entries.lock() else {
        return (0, Vec::new());
    };
    let total = entries.len();
    let slice = entries
        .iter()
        .skip(offset)
        .take(limit.max(1))
        .cloned()
        .collect();
    (total, slice)
}

/// Final structured result for dedupe/diff sessions (JSON value).
pub fn op_result(id: u64) -> Option<Value> {
    let session = get_session(id)?;
    session.result.lock().ok().and_then(|g| g.clone())
}

fn entry_from_metadata(path: &Path, md: &std::fs::Metadata) -> ScanEntry {
    let mtime_ms = md
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    ScanEntry {
        path: path.to_string_lossy().into_owned(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        is_dir: md.is_dir(),
        size: if md.is_file() { md.len() as i64 } else { 0 },
        mtime_ms,
    }
}

/// Recursive walk with progress events. Uses DirEntry::file_type() and
/// a single metadata() call per entry (avoiding triple-stat + canonicalize
/// overhead on Android FUSE); symlinks are skipped for loop safety and
/// `.metadata` entries are skipped (mirrors local search rules).
fn walk_into(
    roots: &[String],
    session: &Session,
    emit_progress: bool,
    mut on_entry: impl FnMut(&ScanEntry) -> bool,
) -> bool {
    let mut stack: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
    let mut scanned_files: u64 = 0;
    let mut scanned_bytes: u64 = 0;
    while let Some(dir) = stack.pop() {
        if !session.wait_if_paused() {
            return false;
        }
        let read = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let mut subdirs: Vec<PathBuf> = Vec::new();
        let mut entries_here: Vec<(PathBuf, ScanEntry)> = Vec::new();
        for res in read {
            let Ok(de) = res else {
                continue;
            };
            let child = de.path();
            if child
                .file_name()
                .map(|n| n.to_string_lossy() == ".metadata")
                .unwrap_or(false)
            {
                continue;
            }
            let ft = match de.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            if ft.is_symlink() {
                continue;
            }
            let Ok(md) = de.metadata() else {
                continue;
            };
            let entry = entry_from_metadata(&child, &md);
            if entry.is_dir {
                subdirs.push(child.clone());
            }
            entries_here.push((child, entry));
        }
        entries_here.sort_by(|a, b| a.0.cmp(&b.0));
        subdirs.sort();
        // Push subdirs reversed so traversal order stays deterministic.
        for sub in subdirs.into_iter().rev() {
            stack.push(sub);
        }
        for (_, entry) in entries_here {
            if !entry.is_dir {
                scanned_files += 1;
                scanned_bytes += entry.size.max(0) as u64;
                if emit_progress && scanned_files % 512 == 0 {
                    session.emit(OpEvent::Progress {
                        scanned_files,
                        scanned_bytes,
                        total_files: None,
                        total_bytes: None,
                        skipped: 0,
                    });
                }
            }
            if !on_entry(&entry) {
                return false;
            }
        }
    }
    true
}

fn run_scan(session: &Session, roots: &[String]) {
    // A root that is itself a file yields a single entry.
    let mut entries: Vec<ScanEntry> = Vec::new();
    let mut file_roots: Vec<String> = Vec::new();
    let mut dir_roots: Vec<String> = Vec::new();
    for r in roots {
        let p = Path::new(r);
        if p.is_file() {
            if let Ok(md) = std::fs::metadata(p) {
                entries.push(entry_from_metadata(p, &md));
            }
        } else if p.is_dir() {
            dir_roots.push(r.clone());
        } else {
            file_roots.push(r.clone());
        }
    }
    let _ = file_roots;
    let completed = walk_into(&dir_roots, session, true, |e| {
        entries.push(e.clone());
        true
    });
    if !completed {
        session.fail("cancelled".into());
        return;
    }
    let files = entries.iter().filter(|e| !e.is_dir).count() as u64;
    let bytes: u64 = entries.iter().map(|e| e.size.max(0) as u64).sum();
    if let Ok(mut slot) = session.entries.lock() {
        *slot = entries;
    }
    session.emit(OpEvent::Done { files, bytes });
    session.finish();
}

// ---------------------------------------------------------------------------
// Persistent index (wave 5): bincode file + inotify watcher. The session's
// entry list is loaded from disk when possible, kept fresh by a watcher
// thread, and re-persisted (debounced) after changes — this is what makes
// Ctrl+P instant on launch instead of scan-bound.
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct IndexFile {
    root: String,
    saved_at_ms: i64,
    entries: Vec<ScanEntry>,
}

fn normalize_root(root: &str) -> String {
    let trimmed = root.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

fn load_index_file(file: &str, root: &str) -> Option<Vec<ScanEntry>> {
    let bytes = std::fs::read(file).ok()?;
    let parsed: IndexFile = bincode::deserialize(&bytes).ok()?;
    if normalize_root(&parsed.root) != normalize_root(root) {
        return None;
    }
    Some(parsed.entries)
}

fn save_index_file(file: &str, root: &str, entries: &[ScanEntry]) -> bool {
    if let Some(parent) = Path::new(file).parent() {
        if !parent.as_os_str().is_empty() && std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let saved_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let payload = IndexFile {
        root: normalize_root(root),
        saved_at_ms,
        entries: entries.to_vec(),
    };
    let Ok(bytes) = bincode::serialize(&payload) else {
        return false;
    };
    let tmp = format!("{file}.tmp");
    if std::fs::write(&tmp, &bytes).is_err() {
        return false;
    }
    std::fs::rename(&tmp, file).is_ok()
}

fn should_skip_watch_dir(path: &Path) -> bool {
    let mut prev: Option<&str> = None;
    for comp in path.components() {
        if let Some(s) = comp.as_os_str().to_str() {
            if prev == Some("Android") && (s == "data" || s == "obb") {
                return true;
            }
            prev = Some(s);
        }
    }
    false
}

fn save_indexed_entries(file: &str, root: &str, entries: &[IndexedEntry]) -> bool {
    let raw: Vec<ScanEntry> = entries.iter().map(|ie| ie.entry.clone()).collect();
    save_index_file(file, root, &raw)
}

fn update_index_result(session: &Session, watcher_status: &str) {
    let (files, bytes) = session
        .index
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref().map(|state| {
                let f = state.entries.iter().filter(|e| !e.entry.is_dir).count() as u64;
                let b: u64 = state
                    .entries
                    .iter()
                    .map(|e| e.entry.size.max(0) as u64)
                    .sum();
                (f, b)
            })
        })
        .unwrap_or((0, 0));
    if let Ok(mut slot) = session.result.lock() {
        *slot = Some(json!({
            "files": files,
            "bytes": bytes,
            "watcher": watcher_status,
        }));
    }
}

fn apply_watched_path(session: &Session, state: &mut IndexState, path: &Path, root: &Path) -> bool {
    let path_str = path.to_string_lossy().into_owned();
    if normalize_root(&path_str) == normalize_root(&root.to_string_lossy()) {
        return false;
    }
    if should_skip_watch_dir(path) {
        return false;
    }
    if path.exists() {
        if let Ok(md) = std::fs::symlink_metadata(path) {
            if md.file_type().is_symlink() {
                return false;
            }
            let entry = entry_from_metadata(path, &md);
            let is_dir = entry.is_dir;
            state.upsert(IndexedEntry::new(entry));
            if is_dir {
                // New directory: index its whole subtree.
                let mut added: Vec<ScanEntry> = Vec::new();
                let _ = walk_into(&[path_str], session, false, |e| {
                    added.push(e.clone());
                    true
                });
                for e in added {
                    state.upsert(IndexedEntry::new(e));
                }
            }
            return true;
        }
        false
    } else {
        state.remove_subtree(&path_str)
    }
}

fn run_index_watcher(session: Arc<Session>, root: String, file: String) {
    use notify::{EventKind, RecursiveMode, Watcher};
    let (tx, rx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = match notify::recommended_watcher(tx) {
        Ok(w) => w,
        Err(e) => {
            update_index_result(&session, &format!("unavailable:{e}"));
            return;
        }
    };
    let root_path = PathBuf::from(&root);
    let watcher_status = match watcher.watch(&root_path, RecursiveMode::Recursive) {
        Ok(()) => "recursive".to_string(),
        Err(e) => {
            // Android FUSE can fail RecursiveMode on restricted subdirs
            // (Android/data, Android/obb) or max_user_watches. Fall back to
            // non-recursive root + recursive readable top-level subdirs.
            let mut watched_dirs = 0usize;
            if watcher.watch(&root_path, RecursiveMode::NonRecursive).is_ok() {
                watched_dirs += 1;
            }
            if let Ok(read) = std::fs::read_dir(&root_path) {
                for de in read.flatten() {
                    let p = de.path();
                    if should_skip_watch_dir(&p) {
                        continue;
                    }
                    let Ok(ft) = de.file_type() else {
                        continue;
                    };
                    if ft.is_dir() && !ft.is_symlink() {
                        if watcher.watch(&p, RecursiveMode::Recursive).is_ok() {
                            watched_dirs += 1;
                        }
                    }
                }
            }
            if watched_dirs == 0 {
                update_index_result(&session, &format!("unavailable:{e}"));
                return;
            }
            format!("partial:{watched_dirs}")
        }
    };
    update_index_result(&session, &watcher_status);

    let mut dirty = false;
    let mut last_saved = std::time::Instant::now();
    let persist_interval = Duration::from_secs(3);

    while !session.stop.load(Ordering::Relaxed) && !session.cancelled() {
        let first = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(ev) => Some(ev),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let mut batch: HashSet<PathBuf> = HashSet::new();
        let mut collect_ev = |ev: notify::Result<notify::Event>, batch: &mut HashSet<PathBuf>| {
            if let Ok(ev) = ev {
                match ev.kind {
                    EventKind::Create(_)
                    | EventKind::Modify(_)
                    | EventKind::Remove(_)
                    | EventKind::Any => {
                        for p in ev.paths {
                            batch.insert(p);
                        }
                    }
                    _ => {}
                }
            }
        };
        if let Some(ev) = first {
            collect_ev(ev, &mut batch);
            loop {
                match rx.recv_timeout(Duration::from_millis(120)) {
                    Ok(ev) => collect_ev(ev, &mut batch),
                    Err(_) => break,
                }
            }
        }
        if !batch.is_empty() {
            let mut changed = false;
            if let Ok(mut guard) = session.index.lock() {
                if let Some(state) = guard.as_mut() {
                    for p in &batch {
                        if apply_watched_path(&session, state, p, &root_path) {
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                dirty = true;
                update_index_result(&session, &watcher_status);
            }
        }
        if dirty && last_saved.elapsed() >= persist_interval {
            let snapshot = session
                .index
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| Arc::clone(&s.entries)));
            if let Some(entries) = snapshot {
                if save_indexed_entries(&file, &root, &entries) {
                    dirty = false;
                    last_saved = std::time::Instant::now();
                }
            }
        }
    }
    if dirty {
        let snapshot = session
            .index
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| Arc::clone(&s.entries)));
        if let Some(entries) = snapshot {
            let _ = save_indexed_entries(&file, &root, &entries);
        }
    }
}

fn run_index(session: &Session, session_arc: &Arc<Session>, root: &str, file: &str) {
    let root_norm = normalize_root(root);
    let loaded = load_index_file(file, &root_norm);
    let (files, bytes): (u64, u64) = match loaded {
        Some(raw) => {
            let files = raw.iter().filter(|e| !e.is_dir).count() as u64;
            let bytes: u64 = raw.iter().map(|e| e.size.max(0) as u64).sum();
            let state = IndexState::from_scan_entries(raw);
            if let Ok(mut slot) = session.index.lock() {
                *slot = Some(state);
            }
            (files, bytes)
        }
        None => {
            // Initialize empty index state immediately so concurrent searches
            // see partial batches as they flush during the first scan.
            if let Ok(mut slot) = session.index.lock() {
                *slot = Some(IndexState::empty());
            }
            let p = Path::new(root);
            if p.is_file() {
                if let Ok(md) = std::fs::metadata(p) {
                    let entry = entry_from_metadata(p, &md);
                    if let Ok(mut slot) = session.index.lock() {
                        if let Some(state) = slot.as_mut() {
                            state.upsert(IndexedEntry::new(entry));
                        }
                    }
                }
            } else if p.is_dir() {
                // Flush every 256 entries OR 250ms so partial results show
                // up quickly on slow Android FUSE trees without locking per entry.
                let walk_session = session_arc.clone();
                let mut pending: Vec<IndexedEntry> = Vec::with_capacity(256);
                let mut last_flush = std::time::Instant::now();
                let flush_interval = Duration::from_millis(250);
                let ok = walk_into(&[root.to_string()], session, true, |e| {
                    pending.push(IndexedEntry::new(e.clone()));
                    if pending.len() >= 256 || last_flush.elapsed() >= flush_interval {
                        if let Ok(mut slot) = walk_session.index.lock() {
                            if let Some(state) = slot.as_mut() {
                                for item in pending.drain(..) {
                                    state.upsert(item);
                                }
                            }
                        }
                        last_flush = std::time::Instant::now();
                    }
                    true
                });
                if !ok {
                    session.fail("cancelled".into());
                    return;
                }
                if !pending.is_empty() {
                    if let Ok(mut slot) = session_arc.index.lock() {
                        if let Some(state) = slot.as_mut() {
                            for item in pending.drain(..) {
                                state.upsert(item);
                            }
                        }
                    }
                }
            }
            let snapshot = session
                .index
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|s| Arc::clone(&s.entries)));
            let (files, bytes) = match snapshot {
                Some(entries) => {
                    let f = entries.iter().filter(|e| !e.entry.is_dir).count() as u64;
                    let b: u64 = entries.iter().map(|e| e.entry.size.max(0) as u64).sum();
                    let _ = save_indexed_entries(file, &root_norm, &entries);
                    (f, b)
                }
                None => (0, 0),
            };
            (files, bytes)
        }
    };
    update_index_result(session, "starting");
    session.emit(OpEvent::Done { files, bytes });
    session.finish();
    // Watcher runs for the session lifetime (until close/cancel) so later
    // search sessions over this index see fresh entries.
    let watcher_session = session_arc.clone();
    let watcher_root = root_norm.clone();
    let watcher_file = file.to_string();
    let _ = std::thread::Builder::new()
        .name("continuum-index-watch".to_string())
        .spawn(move || run_index_watcher(watcher_session, watcher_root, watcher_file));
}

fn unique_dest(dst: &Path) -> PathBuf {
    if !dst.exists() {
        return dst.to_path_buf();
    }
    let stem = dst
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = dst
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    let parent = dst.parent().map(Path::to_path_buf).unwrap_or_default();
    for n in 1..10000 {
        let candidate = parent.join(format!("{stem} ({n}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dst.to_path_buf()
}

fn copy_one_file(
    session: &Session,
    src: &Path,
    dst: &Path,
) -> std::result::Result<u64, String> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut input = std::fs::File::open(src).map_err(|e| e.to_string())?;
    let mut output = std::fs::File::create(dst).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total: u64 = 0;
    loop {
        if !session.wait_if_paused() {
            return Err("cancelled".into());
        }
        let n = input.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut output, &buf[..n]).map_err(|e| e.to_string())?;
        total += n as u64;
    }
    Ok(total)
}

fn run_copy(session: &Session, src: &str, dst_dir: &str, conflict: &str) {
    let src_path = PathBuf::from(src);
    let dst_base = PathBuf::from(dst_dir);
    if !src_path.exists() {
        session.fail(format!("source missing: {src}"));
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&dst_base) {
        session.fail(format!("dst create: {e}"));
        return;
    }
    // Collect the file list first so totals (and ETA) are accurate.
    let mut files: Vec<ScanEntry> = Vec::new();
    let base_name = src_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if src_path.is_file() {
        if let Ok(md) = std::fs::metadata(&src_path) {
            files.push(entry_from_metadata(&src_path, &md));
        }
    } else {
        let ok = walk_into(&[src.to_string()], session, false, |e| {
            if !e.is_dir {
                files.push(e.clone());
            }
            true
        });
        if !ok {
            session.fail("cancelled".into());
            return;
        }
    }
    let total_files = files.len() as u64;
    let total_bytes: u64 = files.iter().map(|e| e.size.max(0) as u64).sum();
    let mut done_files: u64 = 0;
    let mut done_bytes: u64 = 0;
    let mut skipped: u64 = 0;

    for entry in &files {
        if !session.wait_if_paused() {
            session.fail("cancelled".into());
            return;
        }
        let rel = if src_path.is_file() {
            PathBuf::from(&base_name)
        } else {
            // Folder copy creates dst/<folder-name>/... (Explorer semantics).
            let stripped = Path::new(&entry.path)
                .strip_prefix(&src_path)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| PathBuf::from(&entry.name));
            PathBuf::from(&base_name).join(stripped)
        };
        let mut dst = dst_base.join(&rel);
        if dst.exists() {
            match conflict {
                "overwrite" => {}
                "unique" => dst = unique_dest(&dst),
                _ => {
                    skipped += 1;
                    done_files += 1;
                    done_bytes += entry.size.max(0) as u64;
                    session.emit(OpEvent::Progress {
                        scanned_files: done_files,
                        scanned_bytes: done_bytes,
                        total_files: Some(total_files),
                        total_bytes: Some(total_bytes),
                        skipped,
                    });
                    continue;
                }
            }
        }
        match copy_one_file(session, Path::new(&entry.path), &dst) {
            Ok(_) => {
                done_files += 1;
                done_bytes += entry.size.max(0) as u64;
            }
            Err(e) if e == "cancelled" => {
                session.fail("cancelled".into());
                return;
            }
            Err(e) => {
                session.fail(format!("copy {}: {e}", entry.path));
                return;
            }
        }
        session.emit(OpEvent::Progress {
            scanned_files: done_files,
            scanned_bytes: done_bytes,
            total_files: Some(total_files),
            total_bytes: Some(total_bytes),
            skipped,
        });
    }
    session.emit(OpEvent::Done {
        files: done_files,
        bytes: done_bytes,
    });
    session.finish();
}

fn fuzzy_score(query: &str, text: &str) -> Option<f32> {
    if query.is_empty() {
        return Some(0.5);
    }
    let q: Vec<char> = query.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let mut qi = 0usize;
    let mut span_start: Option<usize> = None;
    let mut last = 0usize;
    for (i, ch) in t.iter().enumerate() {
        if qi < q.len() && ch.to_lowercase().eq(q[qi].to_lowercase()) {
            if span_start.is_none() {
                span_start = Some(i);
            }
            last = i;
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    let start = span_start.unwrap_or(0);
    let span = (last - start + 1).max(1) as f32;
    let density = q.len() as f32 / span;
    let prefix_bonus = if start == 0 { 0.3 } else { 0.0 };
    Some((density * 0.7 + prefix_bonus).min(1.0))
}


// ---------------------------------------------------------------------------
// Everything-style query engine (mode = "everything").
//
// Grammar (voidtools Everything compatible subset):
//   query := group ( "|" group )*           // OR
//   group := term ( SPACE term )*           // AND
//   term  := [ "!" ] ( word | "quoted phrase" | func ":" value )
// Function terms: ext:<a,b>, path:<text>, size:<cond>, dm:<cond>,
// type:file|folder. Plain words match substrings of the name (falling back
// to the path) and support `*`/`?` wildcards. Unknown `foo:` prefixes are
// treated as plain text. Dates are evaluated in UTC.
// ---------------------------------------------------------------------------

const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone)]
struct SearchOptions {
    scope_path: Option<String>,
    scope_recursive: bool,
    match_path: bool,
    show_hidden: bool,
    root_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum SizeCond {
    Gt(u64),
    Ge(u64),
    Lt(u64),
    Le(u64),
    Eq(u64),
    Range(u64, u64),
}

#[derive(Debug, Clone, PartialEq)]
enum DmCond {
    Day(i64),
    GtDay(i64),
    GeDay(i64),
    LtDay(i64),
    LeDay(i64),
    WithinLast(i64),
    Range(i64, i64),
}

#[derive(Debug, Clone, PartialEq)]
enum TermKind {
    Text(String),
    Ext(Vec<String>),
    Path(String),
    Size(SizeCond),
    Dm(DmCond),
    TypeDir(bool),
}

#[derive(Debug, Clone, PartialEq)]
struct QueryTerm {
    negated: bool,
    kind: TermKind,
}

fn flush_query_token(
    token: &mut String,
    groups: &mut Vec<Vec<QueryTerm>>,
    now_ms: i64,
) {
    let t = token.trim();
    if !t.is_empty() {
        if let Some(group) = groups.last_mut() {
            parse_query_terms(t, now_ms, group);
        }
    }
    token.clear();
}

/// Parse an Everything-style query into OR groups of AND terms.
fn parse_everything_query(query: &str, now_ms: i64) -> Vec<Vec<QueryTerm>> {
    let mut groups: Vec<Vec<QueryTerm>> = vec![Vec::new()];
    let mut token = String::new();
    let mut in_quotes = false;
    for ch in query.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '|' if !in_quotes => {
                flush_query_token(&mut token, &mut groups, now_ms);
                groups.push(Vec::new());
            }
            c if c.is_whitespace() && !in_quotes => {
                flush_query_token(&mut token, &mut groups, now_ms)
            }
            _ => token.push(ch),
        }
    }
    flush_query_token(&mut token, &mut groups, now_ms);
    groups.retain(|g| !g.is_empty());
    groups
}

fn parse_query_terms(raw: &str, now_ms: i64, out: &mut Vec<QueryTerm>) {
    let (negated, body) = match raw.strip_prefix('!') {
        Some(rest) if !rest.is_empty() => (true, rest),
        _ => (false, raw),
    };
    let lower = body.to_lowercase();
    let mk = |kind: TermKind| QueryTerm { negated, kind };

    if let Some(rest) = lower.strip_prefix("folder:") {
        let rest = rest.trim();
        if rest.is_empty() {
            out.push(mk(TermKind::TypeDir(true)));
            return;
        } else if !negated {
            out.push(QueryTerm {
                negated: false,
                kind: TermKind::TypeDir(true),
            });
            out.push(QueryTerm {
                negated: false,
                kind: TermKind::Text(rest.to_string()),
            });
            return;
        }
    }
    if let Some(rest) = lower.strip_prefix("file:") {
        let rest = rest.trim();
        if rest.is_empty() {
            out.push(mk(TermKind::TypeDir(false)));
            return;
        } else if !negated {
            out.push(QueryTerm {
                negated: false,
                kind: TermKind::TypeDir(false),
            });
            out.push(QueryTerm {
                negated: false,
                kind: TermKind::Text(rest.to_string()),
            });
            return;
        }
    }
    if let Some(rest) = lower.strip_prefix("ext:") {
        let exts: Vec<String> = rest
            .split([',', ';'])
            .map(|e| e.trim().trim_start_matches('.').to_string())
            .filter(|e| !e.is_empty())
            .collect();
        if !exts.is_empty() {
            out.push(mk(TermKind::Ext(exts)));
            return;
        }
    }
    if let Some(rest) = lower.strip_prefix("path:") {
        let rest = rest.trim();
        if !rest.is_empty() {
            out.push(mk(TermKind::Path(rest.to_string())));
            return;
        }
    }
    if let Some(rest) = lower.strip_prefix("size:") {
        if let Some(cond) = parse_size_cond(rest) {
            out.push(mk(TermKind::Size(cond)));
            return;
        }
    }
    if let Some(rest) = lower.strip_prefix("dm:") {
        if let Some(cond) = parse_dm_cond(rest, now_ms) {
            out.push(mk(TermKind::Dm(cond)));
            return;
        }
    }
    if let Some(rest) = lower.strip_prefix("type:") {
        let kind = match rest.trim() {
            "folder" | "dir" | "directory" => TermKind::TypeDir(true),
            "file" => TermKind::TypeDir(false),
            _ => TermKind::Text(lower),
        };
        out.push(mk(kind));
        return;
    }
    if let Some(rest) = body.strip_prefix("*.") {
        let ext = rest.trim().to_lowercase();
        if !ext.is_empty() && !ext.contains('*') && !ext.contains('?') {
            out.push(mk(TermKind::Ext(vec![ext])));
            return;
        }
    }
    out.push(mk(TermKind::Text(lower)));
}

fn parse_size_value(s: &str) -> Option<u64> {
    let s = s.trim().to_lowercase();
    let (num, mult): (&str, u64) = if let Some(n) = s.strip_suffix("tb") {
        (n, 1024u64.pow(4))
    } else if let Some(n) = s.strip_suffix("gb") {
        (n, 1024u64.pow(3))
    } else if let Some(n) = s.strip_suffix("mb") {
        (n, 1024u64.pow(2))
    } else if let Some(n) = s.strip_suffix("kb") {
        (n, 1024)
    } else if let Some(n) = s.strip_suffix('b') {
        (n, 1)
    } else if let Some(n) = s.strip_suffix('t') {
        (n, 1024u64.pow(4))
    } else if let Some(n) = s.strip_suffix('g') {
        (n, 1024u64.pow(3))
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 1024u64.pow(2))
    } else if let Some(n) = s.strip_suffix('k') {
        (n, 1024)
    } else {
        (s.as_str(), 1)
    };
    let v: f64 = num.trim().parse().ok()?;
    if v < 0.0 || !v.is_finite() {
        return None;
    }
    Some((v * mult as f64).round() as u64)
}

fn parse_size_cond(s: &str) -> Option<SizeCond> {
    let s = s.trim().to_lowercase();
    match s.as_str() {
        "empty" => return Some(SizeCond::Eq(0)),
        "tiny" => return Some(SizeCond::Range(1, 10 * 1024)),
        "small" => return Some(SizeCond::Range(10 * 1024 + 1, 100 * 1024)),
        "medium" => return Some(SizeCond::Range(100 * 1024 + 1, 1024 * 1024)),
        "large" => return Some(SizeCond::Range(1024 * 1024 + 1, 16 * 1024 * 1024)),
        "huge" => return Some(SizeCond::Range(16 * 1024 * 1024 + 1, 128 * 1024 * 1024)),
        "gigantic" => return Some(SizeCond::Gt(128 * 1024 * 1024)),
        _ => {}
    }
    if let Some((a, b)) = s.split_once("..") {
        let lo = parse_size_value(a)?;
        let hi = parse_size_value(b)?;
        return Some(SizeCond::Range(lo.min(hi), lo.max(hi)));
    }
    let (op, rest) = if let Some(r) = s.strip_prefix(">=") {
        (">=", r)
    } else if let Some(r) = s.strip_prefix("<=") {
        ("<=", r)
    } else if let Some(r) = s.strip_prefix('>') {
        (">", r)
    } else if let Some(r) = s.strip_prefix('<') {
        ("<", r)
    } else if let Some(r) = s.strip_prefix('=') {
        ("=", r)
    } else {
        ("=", s.as_str())
    };
    let v = parse_size_value(rest)?;
    Some(match op {
        ">=" => SizeCond::Ge(v),
        "<=" => SizeCond::Le(v),
        ">" => SizeCond::Gt(v),
        "<" => SizeCond::Lt(v),
        _ => SizeCond::Eq(v),
    })
}

/// Howard Hinnant's days_from_civil; returns epoch ms at UTC midnight.
fn civil_to_epoch_ms(y: i64, m: u32, d: u32) -> Option<i64> {
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let mp = if m > 2 { (m - 3) as i64 } else { (m + 9) as i64 };
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * DAY_MS)
}

/// Howard Hinnant's civil_from_days (inverse of days_from_civil, UTC).
fn epoch_ms_to_civil(ms: i64) -> (i64, u32, u32) {
    let z = ms.div_euclid(DAY_MS) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

fn parse_dm_day(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() == 4 && s.chars().all(|c| c.is_ascii_digit()) {
        let y: i64 = s.parse().ok()?;
        return civil_to_epoch_ms(y, 1, 1);
    }
    let parts: Vec<&str> = s.split(['-', '/']).collect();
    if parts.len() != 3 {
        return None;
    }
    let y: i64 = parts[0].parse().ok()?;
    let m: u32 = parts[1].parse().ok()?;
    let d: u32 = parts[2].parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    civil_to_epoch_ms(y, m, d)
}

/// End (exclusive) of the period a bare date/year denotes: next day for a
/// full date, next Jan 1 for a bare year.
fn dm_period_end(s: &str, start_ms: i64) -> i64 {
    let s = s.trim();
    if s.len() == 4 {
        if let Ok(y) = s.parse::<i64>() {
            if let Some(next) = civil_to_epoch_ms(y + 1, 1, 1) {
                return next;
            }
        }
    }
    start_ms + DAY_MS
}

fn parse_dm_within(s: &str, now_ms: i64) -> Option<DmCond> {
    let num_end = s.find(|c: char| !c.is_ascii_digit())?;
    if num_end == 0 {
        return None;
    }
    let n: i64 = s[..num_end].parse().ok()?;
    let unit_ms: i64 = match s[num_end..].trim() {
        "second" | "seconds" | "sec" | "secs" | "s" => 1_000,
        "minute" | "minutes" | "min" | "mins" | "m" => 60_000,
        "hour" | "hours" | "h" => 3_600_000,
        "day" | "days" | "d" => DAY_MS,
        "week" | "weeks" | "w" => 604_800_000,
        "month" | "months" => 2_592_000_000,
        "year" | "years" | "y" => 31_536_000_000,
        _ => return None,
    };
    Some(DmCond::WithinLast(now_ms - n.checked_mul(unit_ms)?))
}

fn parse_dm_cond(s: &str, now_ms: i64) -> Option<DmCond> {
    let s = s.trim().to_lowercase();
    let today_start = now_ms.div_euclid(DAY_MS) * DAY_MS;
    match s.as_str() {
        "today" => return Some(DmCond::Day(today_start)),
        "yesterday" => return Some(DmCond::Day(today_start - DAY_MS)),
        "thisweek" => {
            let dow = (now_ms.div_euclid(DAY_MS) + 3).rem_euclid(7);
            let start = today_start - dow * DAY_MS;
            return Some(DmCond::Range(start, start + 7 * DAY_MS));
        }
        "lastweek" => {
            let dow = (now_ms.div_euclid(DAY_MS) + 3).rem_euclid(7);
            let start = today_start - (dow + 7) * DAY_MS;
            return Some(DmCond::Range(start, start + 7 * DAY_MS));
        }
        "thismonth" => {
            let (y, m, _) = epoch_ms_to_civil(now_ms);
            let start = civil_to_epoch_ms(y, m, 1)?;
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            let end = civil_to_epoch_ms(ny, nm, 1)?;
            return Some(DmCond::Range(start, end));
        }
        "lastmonth" => {
            let (y, m, _) = epoch_ms_to_civil(now_ms);
            let end = civil_to_epoch_ms(y, m, 1)?;
            let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            let start = civil_to_epoch_ms(py, pm, 1)?;
            return Some(DmCond::Range(start, end));
        }
        "thisyear" => {
            let (y, _, _) = epoch_ms_to_civil(now_ms);
            let start = civil_to_epoch_ms(y, 1, 1)?;
            let end = civil_to_epoch_ms(y + 1, 1, 1)?;
            return Some(DmCond::Range(start, end));
        }
        "lastyear" => {
            let (y, _, _) = epoch_ms_to_civil(now_ms);
            let start = civil_to_epoch_ms(y - 1, 1, 1)?;
            let end = civil_to_epoch_ms(y, 1, 1)?;
            return Some(DmCond::Range(start, end));
        }
        _ => {}
    }
    if let Some(cond) = parse_dm_within(&s, now_ms) {
        return Some(cond);
    }
    if let Some((a, b)) = s.split_once("..") {
        let lo = parse_dm_day(a)?;
        let hi = parse_dm_day(b)?;
        return Some(DmCond::Range(lo, dm_period_end(b, hi)));
    }
    let (op, rest) = if let Some(r) = s.strip_prefix(">=") {
        (">=", r)
    } else if let Some(r) = s.strip_prefix("<=") {
        ("<=", r)
    } else if let Some(r) = s.strip_prefix('>') {
        (">", r)
    } else if let Some(r) = s.strip_prefix('<') {
        ("<", r)
    } else if let Some(r) = s.strip_prefix('=') {
        ("=", r)
    } else {
        ("=", s.as_str())
    };
    let day = parse_dm_day(rest)?;
    Some(match op {
        ">" => DmCond::GtDay(day),
        ">=" => DmCond::GeDay(day),
        "<" => DmCond::LtDay(day),
        "<=" => DmCond::LeDay(day),
        _ => {
            if rest.trim().len() == 4 {
                DmCond::Range(day, dm_period_end(rest, day))
            } else {
                DmCond::Day(day)
            }
        }
    })
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (usize::MAX, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = pi;
            star_ti = ti;
            pi += 1;
        } else if star_pi != usize::MAX {
            pi = star_pi + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn is_word_boundary(ch: char) -> bool {
    matches!(ch, ' ' | '_' | '-' | '.' | '(' | ')' | '[' | ']' | '/')
}

fn text_match_score(name_lower: &str, term: &str) -> Option<f32> {
    let idx = name_lower.find(term)?;
    if name_lower == term {
        return Some(10.0);
    }
    let stem = name_lower
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(name_lower);
    if stem == term {
        return Some(9.0);
    }
    if idx == 0 {
        return Some(7.0);
    }
    if let Some(prev) = name_lower[..idx].chars().next_back() {
        if is_word_boundary(prev) {
            return Some(5.0);
        }
    }
    Some(3.0)
}

fn is_hidden_relative(ie: &IndexedEntry, base_lower: Option<&str>) -> bool {
    if ie.entry.name.starts_with('.') {
        return true;
    }
    let rel = match base_lower {
        Some(base) if base != "/" => ie
            .path_lower
            .strip_prefix(base)
            .and_then(|s| s.strip_prefix('/'))
            .unwrap_or(ie.path_lower.as_str()),
        _ => ie.path_lower.as_str(),
    };
    if let Some((parent_rel, _)) = rel.rsplit_once('/') {
        parent_rel.split('/').any(|seg| seg.starts_with('.'))
    } else {
        false
    }
}

fn eval_query_term(kind: &TermKind, ie: &IndexedEntry, match_path: bool) -> Option<f32> {
    match kind {
        TermKind::Text(term) => {
            let check_path = match_path || term.contains('/');
            if term.contains('*') || term.contains('?') {
                if glob_match(term, &ie.name_lower) {
                    Some(6.0)
                } else if check_path && glob_match(term, &ie.path_lower) {
                    Some(1.0)
                } else {
                    None
                }
            } else if let Some(s) = text_match_score(&ie.name_lower, term) {
                Some(s)
            } else if check_path && ie.path_lower.contains(term.as_str()) {
                Some(1.0)
            } else {
                None
            }
        }
        TermKind::Ext(exts) => {
            if ie.entry.is_dir || ie.ext_lower.is_empty() {
                return None;
            }
            if exts.iter().any(|e| e == &ie.ext_lower) {
                Some(0.5)
            } else {
                None
            }
        }
        TermKind::Path(needle) => {
            if ie.path_lower.contains(needle.as_str()) {
                Some(1.0)
            } else {
                None
            }
        }
        TermKind::TypeDir(is_dir) => {
            if ie.entry.is_dir == *is_dir {
                Some(0.5)
            } else {
                None
            }
        }
        TermKind::Size(cond) => {
            if ie.entry.size < 0 {
                return None;
            }
            let size = ie.entry.size as u64;
            let ok = match cond {
                SizeCond::Gt(v) => size > *v,
                SizeCond::Ge(v) => size >= *v,
                SizeCond::Lt(v) => size < *v,
                SizeCond::Le(v) => size <= *v,
                SizeCond::Eq(v) => size == *v,
                SizeCond::Range(lo, hi) => size >= *lo && size <= *hi,
            };
            if ok { Some(0.5) } else { None }
        }
        TermKind::Dm(cond) => {
            let m = ie.entry.mtime_ms;
            let ok = match cond {
                DmCond::Day(start) => m >= *start && m < start + DAY_MS,
                DmCond::GtDay(start) => m >= start + DAY_MS,
                DmCond::GeDay(start) => m >= *start,
                DmCond::LtDay(start) => m < *start,
                DmCond::LeDay(start) => m < start + DAY_MS,
                DmCond::WithinLast(after) => m > *after,
                DmCond::Range(lo, hi) => m >= *lo && m < *hi,
            };
            if ok { Some(0.5) } else { None }
        }
    }
}

/// Score for one entry against the parsed query; None when no OR group
/// matches (all positive terms present, no negated term present).
fn entry_score_indexed(
    groups: &[Vec<QueryTerm>],
    ie: &IndexedEntry,
    match_path: bool,
) -> Option<f32> {
    let mut best: Option<f32> = None;
    for group in groups {
        let mut score = 0.0f32;
        let mut ok = true;
        for term in group {
            let hit = eval_query_term(&term.kind, ie, match_path);
            match (term.negated, hit) {
                (true, Some(_)) => {
                    ok = false;
                    break;
                }
                (true, None) => {}
                (false, None) => {
                    ok = false;
                    break;
                }
                (false, Some(s)) => score += s,
            }
        }
        if ok {
            best = Some(best.map_or(score, |b| b.max(score)));
        }
    }
    best
}

#[cfg(test)]
fn entry_score(groups: &[Vec<QueryTerm>], entry: &ScanEntry) -> Option<f32> {
    entry_score_indexed(groups, &IndexedEntry::new(entry.clone()), false)
}

fn snapshot_source_entries(source: &Session) -> Arc<Vec<IndexedEntry>> {
    if let Ok(guard) = source.index.lock() {
        if let Some(state) = guard.as_ref() {
            return Arc::clone(&state.entries);
        }
    }
    let raw = source
        .entries
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    Arc::new(raw.into_iter().map(IndexedEntry::new).collect())
}

fn run_search(
    session: &Session,
    scan_id: u64,
    query: &str,
    mode: &str,
    limit: usize,
    opts: &SearchOptions,
) {
    let Some(source) = get_session(scan_id) else {
        session.fail("search source session missing".into());
        return;
    };
    let entries = snapshot_source_entries(&source);
    let scope_prefix = opts.scope_path.as_deref().map(|s| {
        if s == "/" {
            "/".to_string()
        } else {
            format!("{s}/")
        }
    });
    let hidden_base = opts.scope_path.as_deref().or(opts.root_path.as_deref());

    let mut hits: Vec<(f32, usize)> = Vec::new();
    let everything_groups = if mode == "everything" {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Some(parse_everything_query(query, now_ms))
    } else {
        None
    };
    let q_lower = query.to_lowercase();

    for (idx, ie) in entries.iter().enumerate() {
        if idx % 256 == 0 && !session.wait_if_paused() {
            session.fail("cancelled".into());
            return;
        }
        if let Some(scope) = opts.scope_path.as_deref() {
            if opts.scope_recursive {
                let prefix = scope_prefix.as_deref().unwrap_or("");
                if !ie.path_lower.starts_with(prefix) {
                    continue;
                }
            } else if ie.parent_lower != scope {
                continue;
            }
        }
        if !opts.show_hidden && is_hidden_relative(ie, hidden_base) {
            continue;
        }
        let score = if let Some(groups) = everything_groups.as_ref() {
            entry_score_indexed(groups, ie, opts.match_path)
        } else if mode == "substring" {
            if let Some(s) = text_match_score(&ie.name_lower, &q_lower) {
                Some(s)
            } else if opts.match_path && ie.path_lower.contains(&q_lower) {
                Some(1.0)
            } else {
                None
            }
        } else {
            fuzzy_score(query, &ie.entry.name).map(|s| {
                if opts.match_path {
                    let path_bonus = fuzzy_score(query, &ie.entry.path).unwrap_or(0.0) * 0.15;
                    (s + path_bonus).min(1.0)
                } else {
                    s
                }
            })
        };
        if let Some(score) = score {
            hits.push((score, idx));
        }
    }

    let cmp = |a: &(f32, usize), b: &(f32, usize)| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| entries[b.1].entry.is_dir.cmp(&entries[a.1].entry.is_dir))
            .then_with(|| entries[a.1].name_lower.len().cmp(&entries[b.1].name_lower.len()))
            .then_with(|| entries[a.1].name_lower.cmp(&entries[b.1].name_lower))
            .then_with(|| entries[a.1].entry.path.cmp(&entries[b.1].entry.path))
    };
    let cap = limit.max(1);
    if hits.len() > cap {
        hits.select_nth_unstable_by(cap - 1, cmp);
        hits.truncate(cap);
    }
    hits.sort_by(cmp);

    let mut emitted: u64 = 0;
    for (score, idx) in &hits {
        let entry = &entries[*idx].entry;
        emitted += 1;
        session.emit(OpEvent::Hit {
            path: entry.path.clone(),
            name: entry.name.clone(),
            is_dir: entry.is_dir,
            size: entry.size,
            mtime_ms: entry.mtime_ms,
            score: *score,
        });
    }
    session.emit(OpEvent::Done {
        files: emitted,
        bytes: 0,
    });
    session.finish();
}

fn run_content(
    session: &Session,
    roots: &[String],
    needle: &str,
    limit: usize,
    case_sensitive: bool,
    max_bytes: u64,
) {
    let needle_cmp = if case_sensitive {
        needle.to_string()
    } else {
        needle.to_lowercase()
    };
    let mut emitted: usize = 0;
    let mut scanned: u64 = 0;
    let mut limit_hit = false;
    let hit_limit = limit.max(1);
    let done = walk_into(roots, session, false, |entry| {
        if entry.is_dir || entry.size <= 0 || entry.size as u64 > max_bytes {
            return true;
        }
        scanned += 1;
        let Ok(bytes) = std::fs::read(&entry.path) else {
            return true;
        };
        // Binary guard: NUL within the first 8 KiB.
        if bytes.iter().take(8192).any(|b| *b == 0) {
            return true;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (idx, line) in text.lines().enumerate() {
            let hay = if case_sensitive {
                line.to_string()
            } else {
                line.to_lowercase()
            };
            if hay.contains(&needle_cmp) {
                let snippet: String = line.chars().take(200).collect();
                session.emit(OpEvent::ContentHit {
                    path: entry.path.clone(),
                    line: (idx + 1) as u64,
                    snippet,
                });
                emitted += 1;
                if emitted >= hit_limit {
                    limit_hit = true;
                    return false;
                }
            }
        }
        true
    });
    if !done && !limit_hit {
        session.fail("cancelled".into());
        return;
    }
    session.emit(OpEvent::Done {
        files: scanned,
        bytes: emitted as u64,
    });
    session.finish();
}

fn partial_hash(path: &str, size: i64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let head_len = (size.min(4096)).max(0) as usize;
    let mut head = vec![0u8; head_len];
    f.read_exact(&mut head).ok()?;
    hasher.update(&head);
    if size > 4096 {
        let tail_start = (size - 4096).max(0) as u64;
        f.seek(SeekFrom::Start(tail_start)).ok()?;
        let mut tail = vec![0u8; 4096];
        f.read_exact(&mut tail).ok()?;
        hasher.update(&tail);
    }
    hasher.update(&(size as u64).to_le_bytes());
    Some(hasher.finalize().to_hex().to_string())
}

fn full_hash(path: &str) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hasher.finalize().to_hex().to_string())
}

fn run_dedupe(session: &Session, scan_id: u64, roots: &[String]) {
    let entries: Vec<ScanEntry> = if scan_id != 0 {
        match get_session(scan_id) {
            Some(s) => snapshot_source_entries(&s)
                .iter()
                .map(|ie| ie.entry.clone())
                .collect(),
            None => {
                session.fail("dedupe source session missing".into());
                return;
            }
        }
    } else {
        let mut collected = Vec::new();
        let ok = walk_into(roots, session, false, |e| {
            collected.push(e.clone());
            true
        });
        if !ok {
            session.fail("cancelled".into());
            return;
        }
        collected
    };

    // Stage 1: group by exact size (files only).
    let mut by_size: HashMap<i64, Vec<ScanEntry>> = HashMap::new();
    for e in entries.iter().filter(|e| !e.is_dir && e.size > 0) {
        by_size.entry(e.size).or_default().push(e.clone());
    }
    let mut groups: Vec<(i64, Vec<String>)> = Vec::new();
    let mut processed: u64 = 0;
    'outer: for (size, same_size) in by_size {
        if same_size.len() < 2 {
            continue;
        }
        if !session.wait_if_paused() {
            session.fail("cancelled".into());
            return;
        }
        // Stage 2: partial hash (head+tail blake3), in parallel.
        let mut by_partial: HashMap<String, Vec<ScanEntry>> = HashMap::new();
        {
            use rayon::prelude::*;
            let hashed: Vec<(String, ScanEntry)> = same_size
                .par_iter()
                .filter_map(|e| partial_hash(&e.path, e.size).map(|h| (h, e.clone())))
                .collect();
            for (h, e) in hashed {
                by_partial.entry(h).or_default().push(e);
            }
        }
        // Stage 3: full hash confirms true duplicates.
        for (_partial, partial_group) in by_partial {
            if partial_group.len() < 2 {
                continue;
            }
            if !session.wait_if_paused() {
                session.fail("cancelled".into());
                return;
            }
            let mut by_full: HashMap<String, Vec<String>> = HashMap::new();
            {
                use rayon::prelude::*;
                let hashed: Vec<(String, String)> = partial_group
                    .par_iter()
                    .filter_map(|e| full_hash(&e.path).map(|h| (h, e.path.clone())))
                    .collect();
                for (h, path) in hashed {
                    by_full.entry(h).or_default().push(path);
                }
            }
            processed += partial_group.len() as u64;
            for (_h, files) in by_full {
                if files.len() > 1 {
                    groups.push((size, files));
                }
            }
            let _ = &mut processed;
            continue 'outer;
        }
    }
    groups.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
    let result = json!({
        "groups": groups.iter().map(|(size, files)| json!({"size": size, "files": files})).collect::<Vec<_>>(),
        "groupCount": groups.len(),
        "wastedBytes": groups.iter().map(|(s, f)| (*s as u64) * (f.len() as u64 - 1)).sum::<u64>(),
    });
    if let Ok(mut slot) = session.result.lock() {
        *slot = Some(result);
    }
    let mut files: u64 = 0;
    for (size, group_files) in &groups {
        files += group_files.len() as u64;
        session.emit(OpEvent::Group {
            size: *size,
            files: group_files.clone(),
        });
    }
    session.emit(OpEvent::Done { files, bytes: 0 });
    session.finish();
}

fn collect_relative(root: &str, session: &Session) -> Option<HashMap<String, ScanEntry>> {
    let root_path = PathBuf::from(root);
    let mut map: HashMap<String, ScanEntry> = HashMap::new();
    let ok = walk_into(&[root.to_string()], session, false, |e| {
        if let Ok(rel) = Path::new(&e.path).strip_prefix(&root_path) {
            map.insert(rel.to_string_lossy().into_owned(), e.clone());
        }
        true
    });
    if ok {
        Some(map)
    } else {
        None
    }
}

fn run_diff(session: &Session, left_root: &str, right_root: &str, use_hash: bool) {
    let Some(left) = collect_relative(left_root, session) else {
        session.fail("cancelled".into());
        return;
    };
    let Some(right) = collect_relative(right_root, session) else {
        session.fail("cancelled".into());
        return;
    };
    let mut new_files: Vec<String> = Vec::new();
    let mut modified: Vec<String> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut same_files: Vec<String> = Vec::new();
    let mut keys: Vec<&String> = left.keys().chain(right.keys()).collect();
    keys.sort();
    keys.dedup();
    for rel in keys {
        if !session.wait_if_paused() {
            session.fail("cancelled".into());
            return;
        }
        match (left.get(rel), right.get(rel)) {
            (Some(_), None) => {
                missing.push(rel.clone());
                session.emit(OpEvent::DiffEntry {
                    path: rel.clone(),
                    kind: "missing".into(),
                });
            }
            (None, Some(_)) => {
                new_files.push(rel.clone());
                session.emit(OpEvent::DiffEntry {
                    path: rel.clone(),
                    kind: "new".into(),
                });
            }
            (Some(l), Some(r)) => {
                let differs = if l.is_dir || r.is_dir {
                    l.is_dir != r.is_dir
                } else if l.size != r.size {
                    true
                } else if use_hash {
                    full_hash(&l.path) != full_hash(&r.path)
                } else {
                    (l.mtime_ms - r.mtime_ms).abs() > 2000
                };
                if differs {
                    modified.push(rel.clone());
                    session.emit(OpEvent::DiffEntry {
                        path: rel.clone(),
                        kind: "modified".into(),
                    });
                } else if !l.is_dir {
                    same_files.push(rel.clone());
                }
            }
            (None, None) => {}
        }
    }
    let result = json!({
        "new": new_files,
        "modified": modified,
        "missing": missing,
        "same": same_files,
    });
    if let Ok(mut slot) = session.result.lock() {
        *slot = Some(result);
    }
    session.emit(OpEvent::Done {
        files: (new_files.len() + modified.len() + missing.len()) as u64,
        bytes: 0,
    });
    session.finish();
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as IoWrite;

    fn temp_root(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "continuum-ops-test-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(bytes).unwrap();
    }

    fn drain_until_finished(id: u64, timeout_secs: u64) -> Vec<OpEvent> {
        let mut all = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(timeout_secs);
        loop {
            let batch = poll_op(id, 256);
            let terminal = batch.iter().any(|e| matches!(e, OpEvent::Done { .. } | OpEvent::Error { .. }));
            all.extend(batch);
            if terminal || is_finished(id) {
                // final drain
                all.extend(poll_op(id, 256));
                break;
            }
            if std::time::Instant::now() > deadline {
                panic!("session {id} did not finish in time; events so far: {} ", all.len());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        all
    }

    #[test]
    fn scan_search_and_content_roundtrip() {
        let root = temp_root("scan");
        write_file(&root.join("Photos/cat.jpg"), b"jpeg-bytes");
        write_file(&root.join("notes/todo.txt"), b"buy milk\ncall bob\n");
        write_file(&root.join("notes/readme.md"), b"# Todo\ntext here\n");

        let scan = open_op(&json!({"kind":"scan","roots":[root.to_string_lossy()]}).to_string());
        assert_ne!(scan, 0);
        let events = drain_until_finished(scan, 15);
        assert!(events.iter().any(|e| matches!(e, OpEvent::Done { files: 3, .. })), "{events:?}");
        let (total, page) = op_entries(scan, 0, 2);
        assert_eq!(total, 5); // 3 files + 2 dirs
        assert_eq!(page.len(), 2);

        let search = open_op(
            &json!({"kind":"search","scanSession":scan,"query":"todo","mode":"substring","limit":10})
                .to_string(),
        );
        let events = drain_until_finished(search, 15);
        let hits: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                OpEvent::Hit { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(hits.len(), 1, "{events:?}");
        assert!(hits[0].ends_with("todo.txt"));

        let content = open_op(
            &json!({"kind":"content","roots":[root.to_string_lossy()],"needle":"buy milk","limit":10})
                .to_string(),
        );
        let events = drain_until_finished(content, 15);
        let snippets: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                OpEvent::ContentHit { line, snippet, .. } => Some((*line, snippet.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(snippets, vec![(1, "buy milk".to_string())], "{events:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_pause_resume_and_conflicts() {
        let root = temp_root("copy");
        let src = root.join("src");
        for i in 0..40 {
            write_file(&src.join(format!("file{i:02}.bin")), &vec![b'x'; 4096]);
        }
        let dst = root.join("dst");
        let copy = open_op(
            &json!({"kind":"copy","src":src.to_string_lossy(),"dstDir":dst.to_string_lossy(),"conflict":"skip"})
                .to_string(),
        );
        // Pause quickly, verify no terminal event while paused, resume.
        assert!(pause_op(copy));
        std::thread::sleep(Duration::from_millis(120));
        let during = poll_op(copy, 256);
        assert!(
            !during.iter().any(|e| matches!(e, OpEvent::Done { .. })),
            "must not finish while paused: {during:?}"
        );
        assert!(resume_op(copy));
        let events = drain_until_finished(copy, 20);
        assert!(events.iter().any(|e| matches!(e, OpEvent::Done { files: 40, bytes: 163840 })), "{events:?}");
        assert_eq!(std::fs::read_dir(dst.join("src")).unwrap().count(), 40);

        // Second run with skip: everything skipped.
        let copy2 = open_op(
            &json!({"kind":"copy","src":src.to_string_lossy(),"dstDir":dst.to_string_lossy(),"conflict":"skip"})
                .to_string(),
        );
        let events2 = drain_until_finished(copy2, 20);
        let last_progress = events2.iter().rev().find_map(|e| match e {
            OpEvent::Progress { skipped, .. } => Some(*skipped),
            _ => None,
        });
        assert_eq!(last_progress, Some(40), "{events2:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn dedupe_and_diff_classification() {
        let root = temp_root("dedupe");
        write_file(&root.join("a.bin"), b"duplicate-content");
        write_file(&root.join("sub/b.bin"), b"duplicate-content");
        write_file(&root.join("unique.bin"), b"something else entirely!!");
        let scan = open_op(&json!({"kind":"scan","roots":[root.to_string_lossy()]}).to_string());
        drain_until_finished(scan, 15);
        let dedupe = open_op(&json!({"kind":"dedupe","scanSession":scan}).to_string());
        let events = drain_until_finished(dedupe, 20);
        assert!(events.iter().any(|e| matches!(e, OpEvent::Done { .. })), "{events:?}");
        let result = op_result(dedupe).expect("dedupe result");
        let groups = result["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 1, "{result}");
        assert_eq!(groups[0]["files"].as_array().unwrap().len(), 2);

        // Diff: left has a+unique, right has a(modified size)+extra.
        let right = temp_root("diff-right");
        write_file(&right.join("a.bin"), b"duplicate-content-but-longer");
        write_file(&right.join("extra.txt"), b"new");
        let diff = open_op(
            &json!({"kind":"diff","left":root.to_string_lossy(),"right":right.to_string_lossy(),"hash":false})
                .to_string(),
        );
        drain_until_finished(diff, 20);
        let dres = op_result(diff).expect("diff result");
        let contains = |arr: &Value, needle: &str| {
            arr.as_array().unwrap().iter().any(|v| v.as_str() == Some(needle))
        };
        assert!(contains(&dres["new"], "extra.txt"), "{dres}");
        assert!(contains(&dres["modified"], "a.bin"), "{dres}");
        assert!(contains(&dres["missing"], "unique.bin"), "{dres}");
        assert!(contains(&dres["missing"], "sub/b.bin"), "{dres}");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&right);
    }

    #[test]
    fn cancel_stops_session() {
        let root = temp_root("cancel");
        for i in 0..60 {
            for j in 0..30 {
                write_file(&root.join(format!("d{i}")).join(format!("f{j}.txt")), b"data");
            }
        }
        let scan = open_op(&json!({"kind":"scan","roots":[root.to_string_lossy()]}).to_string());
        assert!(cancel_op(scan));
        let events = drain_until_finished(scan, 15);
        assert!(
            events.iter().any(|e| matches!(e, OpEvent::Error { message } if message.contains("cancelled"))),
            "{events:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn index_persists_loads_and_watches() {
        let root = temp_root("index");
        let filedir = temp_root("indexfile");
        let file = filedir.join("idx.bin");
        write_file(&root.join("a.txt"), b"one");
        write_file(&root.join("sub/b.txt"), b"two");

        let open_index = |root: &Path, file: &Path| {
            open_op(
                &json!({"kind":"index","root":root.to_string_lossy(),"file":file.to_string_lossy()})
                    .to_string(),
            )
        };
        let has_path = |id: u64, suffix: &str| -> bool {
            let (_, page) = op_entries(id, 0, 5000);
            page.iter().any(|e| e.path.ends_with(suffix))
        };

        let id = open_index(&root, &file);
        assert_ne!(id, 0);
        let events = drain_until_finished(id, 15);
        assert!(events.iter().any(|e| matches!(e, OpEvent::Done { files: 2, .. })), "{events:?}");
        assert!(has_path(id, "a.txt"));
        assert!(file.exists(), "index file must be persisted");
        assert!(close_op(id));
        std::thread::sleep(Duration::from_millis(300));

        // Reopen: loads from disk (would also pass via rescan, but the
        // watcher assertions below prove the live-index path).
        let id2 = open_index(&root, &file);
        let events2 = drain_until_finished(id2, 15);
        assert!(events2.iter().any(|e| matches!(e, OpEvent::Done { files: 2, .. })), "{events2:?}");
        assert!(has_path(id2, "sub/b.txt"));

        // Watcher picks up creations without a new scan session.
        write_file(&root.join("c.txt"), b"three");
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut appeared = false;
        while std::time::Instant::now() < deadline {
            if has_path(id2, "c.txt") {
                appeared = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(appeared, "watcher did not index c.txt in time");

        // ...and removals.
        std::fs::remove_file(root.join("a.txt")).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut vanished = false;
        while std::time::Instant::now() < deadline {
            if !has_path(id2, "a.txt") {
                vanished = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(vanished, "watcher did not drop a.txt in time");
        assert!(close_op(id2));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&filedir);
    }
    // -- Everything-style query engine -------------------------------------

    fn qentry(name: &str, path: &str, is_dir: bool, size: i64, mtime_ms: i64) -> ScanEntry {
        ScanEntry {
            path: path.to_string(),
            name: name.to_string(),
            is_dir,
            size,
            mtime_ms,
        }
    }

    fn qwins(query: &str, entry: &ScanEntry, now_ms: i64) -> bool {
        let groups = parse_everything_query(query, now_ms);
        entry_score(&groups, entry).is_some()
    }

    #[test]
    fn everything_and_or_not_terms() {
        let now = civil_to_epoch_ms(2024, 6, 15).unwrap() + 12 * 3_600_000;
        let inv = qentry(
            "Invoice 2026.pdf",
            "/sdcard/Documents/Invoice 2026.pdf",
            false,
            100,
            now,
        );
        assert!(qwins("invoice 2026", &inv, now));
        assert!(qwins("INVOICE", &inv, now));
        assert!(!qwins("invoice 2025", &inv, now));
        assert!(qwins("receipt | invoice", &inv, now));
        assert!(!qwins("receipt | bill", &inv, now));
        assert!(qwins("invoice !draft", &inv, now));
        let draft = qentry(
            "invoice draft.pdf",
            "/sdcard/invoice draft.pdf",
            false,
            100,
            now,
        );
        assert!(!qwins("invoice !draft", &draft, now));
        assert!(qwins("!draft", &inv, now));
        assert!(!qwins("!draft", &draft, now));
        // Quoted phrase is one substring term, word order matters.
        let scattered = qentry(
            "report quarterly.txt",
            "/sdcard/report quarterly.txt",
            false,
            1,
            now,
        );
        assert!(qwins("quarterly report", &scattered, now));
        assert!(!qwins("\"quarterly report\"", &scattered, now));
        assert!(qwins("\"report quarterly\"", &scattered, now));
        assert!(!qwins("", &inv, now));
    }

    #[test]
    fn everything_ext_size_type_path_terms() {
        let now = civil_to_epoch_ms(2024, 6, 15).unwrap();
        let mb = 1024 * 1024i64;
        let big = qentry("movie.MP4", "/sdcard/Videos/movie.MP4", false, 20 * mb, now);
        assert!(qwins("ext:mp4", &big, now));
        assert!(qwins("*.mp4", &big, now));
        assert!(qwins("ext:mp4,mkv", &big, now));
        assert!(!qwins("ext:mkv", &big, now));
        assert!(qwins("size:>10mb", &big, now));
        assert!(!qwins("size:>20mb", &big, now));
        assert!(qwins("size:>=20mb", &big, now));
        assert!(qwins("size:10mb..30mb", &big, now));
        assert!(!qwins("size:<1mb", &big, now));
        assert!(qwins("path:videos", &big, now));
        assert!(!qwins("path:music", &big, now));
        assert!(qwins("type:file", &big, now));
        assert!(!qwins("type:folder", &big, now));

        let dir = qentry("Videos", "/sdcard/Videos", true, 0, now);
        assert!(qwins("type:folder", &dir, now));
        assert!(!qwins("ext:mp4", &dir, now));
        // Everything preset: huge = 16 MB..128 MB (20 MB matches).
        assert!(qwins("size:huge", &big, now));
        // Unknown size value degrades to a text term (no crash, no match).
        assert!(!qwins("size:unknownpreset", &big, now));
    }

    #[test]
    fn everything_dm_terms() {
        let day = DAY_MS;
        let now = civil_to_epoch_ms(2024, 6, 15).unwrap() + 12 * 3_600_000;
        let today_early = qentry("a.txt", "/a.txt", false, 1, now - 11 * 3_600_000);
        let yesterday = qentry("b.txt", "/b.txt", false, 1, now - day - 3_600_000);
        let three_days = qentry("c.txt", "/c.txt", false, 1, now - 3 * day);
        let nine_days = qentry("d.txt", "/d.txt", false, 1, now - 9 * day);
        assert!(qwins("dm:today", &today_early, now));
        assert!(!qwins("dm:today", &yesterday, now));
        assert!(qwins("dm:yesterday", &yesterday, now));
        assert!(qwins("dm:7days", &three_days, now));
        assert!(!qwins("dm:7days", &nine_days, now));
        assert!(qwins("dm:>2024-06-14", &today_early, now));
        assert!(!qwins("dm:>2024-06-14", &yesterday, now));
        assert!(qwins("dm:<2024-06-15", &yesterday, now));
        assert!(qwins("dm:2024", &today_early, now));
        let next_year = qentry("e.txt", "/e.txt", false, 1, civil_to_epoch_ms(2025, 1, 1).unwrap());
        assert!(!qwins("dm:2024", &next_year, now));
        assert!(qwins("dm:2024-06-01..2024-06-30", &today_early, now));
        assert!(!qwins("dm:2024-06-01..2024-06-30", &next_year, now));
    }

    #[test]
    fn everything_wildcards_and_unknown_prefix() {
        let now = civil_to_epoch_ms(2024, 6, 15).unwrap();
        let photo = qentry("photo1.jpg", "/sdcard/photo1.jpg", false, 1, now);
        assert!(qwins("photo?.jpg", &photo, now));
        assert!(!qwins("photo?.png", &photo, now));
        assert!(qwins("ph*.jpg", &photo, now));
        assert!(!qwins("ph*.gif", &photo, now));
        let note = qentry("note:todo.txt", "/sdcard/note:todo.txt", false, 1, now);
        assert!(qwins("note:todo", &note, now));
    }

    #[test]
    fn index_search_sees_partial_entries_during_first_scan() {
        // aaa_first.txt sits in the root (walked first); bulk/ holds enough
        // files that the first scan is still running when we search.
        let root = temp_root("indexpartial");
        write_file(&root.join("aaa_first.txt"), b"x");
        let bulk = root.join("bulk");
        for i in 0..20_000 {
            write_file(&bulk.join(format!("f{i:05}.txt")), b"");
        }
        let filedir = temp_root("indexpartial_file");
        let file = filedir.join("index.bin");
        let index = open_op(
            &json!({"kind":"index","root":root.to_string_lossy(),"file":file.to_string_lossy()})
                .to_string(),
        );
        assert_ne!(index, 0);

        // Search repeatedly until a hit lands before the index finished:
        // proves entries were visible mid-scan, not only after Done.
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        let mut saw_partial_hit = false;
        while std::time::Instant::now() < deadline {
            let search = open_op(
                &json!({"kind":"search","scanSession":index,"query":"aaa_first","mode":"everything","limit":5})
                    .to_string(),
            );
            assert_ne!(search, 0);
            let events = drain_until_finished(search, 15);
            let hits = events
                .iter()
                .filter(|e| matches!(e, OpEvent::Hit { .. }))
                .count();
            let _ = close_op(search);
            if hits > 0 && !is_finished(index) {
                saw_partial_hit = true;
                break;
            }
            if is_finished(index) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            saw_partial_hit,
            "search never returned a hit while the first index scan was running"
        );

        let _ = drain_until_finished(index, 20);
        let (total, _) = op_entries(index, 0, 1);
        assert_eq!(total, 20_002, "batched flush lost or duplicated entries");
        assert!(close_op(index));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&filedir);
    }

    #[test]
    fn everything_filename_only_by_default_and_match_path_opt_in() {
        let now = civil_to_epoch_ms(2024, 6, 15).unwrap();
        let ie = IndexedEntry::new(qentry(
            "cat.jpg",
            "/storage/emulated/0/Pictures/cat.jpg",
            false,
            100,
            now,
        ));
        let groups_storage = parse_everything_query("storage", now);
        assert!(entry_score_indexed(&groups_storage, &ie, false).is_none());
        assert!(entry_score_indexed(&groups_storage, &ie, true).is_some());
        let groups_slash = parse_everything_query("pictures/cat", now);
        assert!(entry_score_indexed(&groups_slash, &ie, false).is_some());
        let groups_path = parse_everything_query("path:emulated cat", now);
        assert!(entry_score_indexed(&groups_path, &ie, false).is_some());
    }

    #[test]
    fn everything_ext_ignores_directories_and_aliases_work() {
        let now = civil_to_epoch_ms(2024, 6, 15).unwrap() + 12 * 3_600_000;
        let dir = IndexedEntry::new(qentry("backup.zip", "/root/backup.zip", true, 0, now));
        let file = IndexedEntry::new(qentry("backup.zip", "/root/backup.zip", false, 0, now));
        assert!(entry_score_indexed(&parse_everything_query("ext:zip", now), &dir, false).is_none());
        assert!(entry_score_indexed(&parse_everything_query("ext:zip", now), &file, false).is_some());
        assert!(entry_score_indexed(&parse_everything_query("folder:", now), &dir, false).is_some());
        assert!(entry_score_indexed(&parse_everything_query("folder:", now), &file, false).is_none());
        assert!(entry_score_indexed(&parse_everything_query("file:", now), &file, false).is_some());
        assert!(entry_score_indexed(&parse_everything_query("size:empty", now), &file, false).is_some());
        let big = IndexedEntry::new(qentry("movie.mp4", "/root/movie.mp4", false, 5 * 1024 * 1024, now));
        assert!(entry_score_indexed(&parse_everything_query("size:large", now), &big, false).is_some());
        // 2024-06-15 is Saturday; Monday 2024-06-10 starts thisweek.
        let this_week = IndexedEntry::new(qentry("w.txt", "/root/w.txt", false, 1, civil_to_epoch_ms(2024, 6, 10).unwrap()));
        let last_week = IndexedEntry::new(qentry("lw.txt", "/root/lw.txt", false, 1, civil_to_epoch_ms(2024, 6, 9).unwrap()));
        assert!(entry_score_indexed(&parse_everything_query("dm:thisweek", now), &this_week, false).is_some());
        assert!(entry_score_indexed(&parse_everything_query("dm:thisweek", now), &last_week, false).is_none());
        assert!(entry_score_indexed(&parse_everything_query("dm:lastweek", now), &last_week, false).is_some());
        assert!(entry_score_indexed(&parse_everything_query("dm:thismonth", now), &last_week, false).is_some());
        assert!(entry_score_indexed(&parse_everything_query("dm:thisyear", now), &last_week, false).is_some());
        assert_eq!(epoch_ms_to_civil(civil_to_epoch_ms(2024, 6, 15).unwrap()), (2024, 6, 15));
        assert_eq!(epoch_ms_to_civil(civil_to_epoch_ms(2000, 2, 29).unwrap()), (2000, 2, 29));
    }

    #[test]
    fn everything_scope_hidden_and_ranking() {
        let root = temp_root("scope");
        write_file(&root.join("Download/alpha.txt"), b"1");
        write_file(&root.join("Download/beta.txt"), b"2");
        write_file(&root.join("Download/sub/alpha_nested.txt"), b"3");
        write_file(&root.join("Downloads/alpha_sibling.txt"), b"4");
        for i in 0..10 {
            write_file(&root.join(format!(".thumbnails/alpha_{i}.jpg")), b"x");
        }
        write_file(&root.join("Pictures/alpha_real.jpg"), b"y");

        let scan = open_op(&json!({"kind":"scan","roots":[root.to_string_lossy()]}).to_string());
        drain_until_finished(scan, 15);

        // OR query scoped non-recursively to Download must not leak Downloads or sub/.
        let dl = root.join("Download").to_string_lossy().into_owned();
        let scoped = open_op(
            &json!({
                "kind":"search",
                "scanSession":scan,
                "query":"alpha | beta",
                "mode":"everything",
                "limit":50,
                "scopePath":dl,
                "scopeRecursive":false,
                "showHidden":false,
                "rootPath":root.to_string_lossy()
            })
            .to_string(),
        );
        let hits: Vec<String> = drain_until_finished(scoped, 15)
            .into_iter()
            .filter_map(|e| match e {
                OpEvent::Hit { name, .. } => Some(name),
                _ => None,
            })
            .collect();
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert!(hits.contains(&"alpha.txt".to_string()));
        assert!(hits.contains(&"beta.txt".to_string()));

        // Hidden dot-dir files must not starve visible hits before `limit`.
        let vis = open_op(
            &json!({
                "kind":"search",
                "scanSession":scan,
                "query":"alpha",
                "mode":"everything",
                "limit":5,
                "showHidden":false,
                "rootPath":root.to_string_lossy()
            })
            .to_string(),
        );
        let vis_hits: Vec<String> = drain_until_finished(vis, 15)
            .into_iter()
            .filter_map(|e| match e {
                OpEvent::Hit { name, .. } => Some(name),
                _ => None,
            })
            .collect();
        assert!(vis_hits.contains(&"alpha_real.jpg".to_string()), "{vis_hits:?}");
        assert!(!vis_hits.iter().any(|n| n.ends_with(".jpg") && n.starts_with("alpha_0")), "{vis_hits:?}");
        // Stem match "alpha" -> "alpha.txt" ranks ahead of prefix matches.
        assert_eq!(vis_hits[0], "alpha.txt", "{vis_hits:?}");

        let _ = close_op(scan);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn poll_missing_session_returns_error() {
        let evs = poll_op(999_999_999, 10);
        assert!(matches!(evs.as_slice(), [OpEvent::Error { .. }]), "{evs:?}");
    }

}
