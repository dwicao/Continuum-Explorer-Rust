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

struct Session {
    paused: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<VecDeque<OpEvent>>>,
    entries: Arc<Mutex<Vec<ScanEntry>>>,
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
            spawn(session.clone(), move || {
                run_search(&session, scan_id, &query, &mode, limit)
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
        return Vec::new();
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

/// Page through a scan session's collected entries (analyzer/index UI).
pub fn op_entries(id: u64, offset: usize, limit: usize) -> (usize, Vec<ScanEntry>) {
    let Some(session) = get_session(id) else {
        return (0, Vec::new());
    };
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

/// Recursive walk with progress events. Symlinked directories are
/// visited once (canonical set); `.metadata` entries are skipped
/// (mirrors the local search rules). Returns false when cancelled.
fn walk_into(
    roots: &[String],
    session: &Session,
    emit_progress: bool,
    mut on_entry: impl FnMut(&ScanEntry) -> bool,
) -> bool {
    let mut visited: HashSet<PathBuf> = HashSet::new();
    let mut stack: Vec<PathBuf> = roots.iter().map(PathBuf::from).collect();
    let mut scanned_files: u64 = 0;
    let mut scanned_bytes: u64 = 0;
    while let Some(dir) = stack.pop() {
        if !session.wait_if_paused() {
            return false;
        }
        if let Ok(canon) = std::fs::canonicalize(&dir) {
            if !visited.insert(canon) {
                continue;
            }
        }
        let read = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let mut children: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
        children.sort();
        // Push subdirs first (reversed) so files process in a stable order.
        for child in children.iter().rev() {
            let is_dir = child.is_dir();
            if is_dir {
                stack.push(child.clone());
            }
        }
        for child in &children {
            if child.file_name().map(|n| n.to_string_lossy() == ".metadata").unwrap_or(false) {
                continue;
            }
            let Ok(md) = std::fs::metadata(child) else {
                continue;
            };
            let entry = entry_from_metadata(child, &md);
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

fn upsert_entry(entries: &mut Vec<ScanEntry>, entry: ScanEntry) {
    if let Some(slot) = entries.iter_mut().find(|x| x.path == entry.path) {
        *slot = entry;
    } else {
        entries.push(entry);
    }
}

fn remove_path_entries(entries: &mut Vec<ScanEntry>, path: &str) {
    let prefix = format!("{path}/");
    entries.retain(|x| x.path != path && !x.path.starts_with(&prefix));
}

fn apply_watched_path(session: &Session, entries: &mut Vec<ScanEntry>, path: &Path, root: &Path) {
    let path_str = path.to_string_lossy().into_owned();
    if normalize_root(&path_str) == normalize_root(&root.to_string_lossy()) {
        return;
    }
    if path.exists() {
        if let Ok(md) = std::fs::metadata(path) {
            let entry = entry_from_metadata(path, &md);
            upsert_entry(entries, entry.clone());
            if entry.is_dir {
                // New directory: index its whole subtree.
                let mut added: Vec<ScanEntry> = Vec::new();
                let _ = walk_into(&[path_str.clone()], session, false, |e| {
                    added.push(e.clone());
                    true
                });
                for e in added {
                    upsert_entry(entries, e);
                }
            }
        }
    } else {
        remove_path_entries(entries, &path_str);
    }
}

fn run_index_watcher(session: Arc<Session>, root: String, file: String) {
    use notify::{RecursiveMode, Watcher};
    let (tx, rx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = match notify::recommended_watcher(tx) {
        Ok(w) => w,
        Err(_) => return, // watcher unavailable: index still works statically
    };
    if watcher.watch(Path::new(&root), RecursiveMode::Recursive).is_err() {
        return;
    }
    let root_path = PathBuf::from(&root);
    while !session.stop.load(Ordering::Relaxed) && !session.cancelled() {
        // Batch events until a short quiet window, then apply + persist.
        let first = match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(ev) => ev,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let mut batch: Vec<PathBuf> = Vec::new();
        let mut push_event = |ev: notify::Result<notify::Event>, batch: &mut Vec<PathBuf>| {
            if let Ok(ev) = ev {
                batch.extend(ev.paths);
            }
        };
        push_event(first, &mut batch);
        loop {
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(ev) => push_event(ev, &mut batch),
                Err(_) => break,
            }
        }
        if batch.is_empty() {
            continue;
        }
        let mut entries = match session.entries.lock() {
            Ok(g) => g,
            Err(_) => break,
        };
        for p in &batch {
            apply_watched_path(&session, &mut entries, p, &root_path);
        }
        let snapshot: Vec<ScanEntry> = entries.clone();
        drop(entries);
        let _ = save_index_file(&file, &root, &snapshot);
    }
}

fn run_index(session: &Session, session_arc: &Arc<Session>, root: &str, file: &str) {
    let root_norm = normalize_root(root);
    let loaded = load_index_file(file, &root_norm);
    let entries: Vec<ScanEntry> = match loaded {
        Some(entries) => entries,
        None => {
            // First run (or stale root): full scan, then persist. Entries
            // land directly in the session slot as the walk finds them, so
            // searches already work over the partial index while the first
            // scan is still running.
            let p = Path::new(root);
            if p.is_file() {
                if let Ok(md) = std::fs::metadata(p) {
                    let entry = entry_from_metadata(p, &md);
                    if let Ok(mut slot) = session.entries.lock() {
                        slot.push(entry);
                    }
                }
            } else if p.is_dir() {
                // Batched slot writes (wave 8): entries accumulate locally
                // and flush into the session slot every 1024, keeping the
                // partial index searchable during the first scan without a
                // mutex lock + clone per entry on whole-storage walks.
                let walk_session = session_arc.clone();
                let mut pending: Vec<ScanEntry> = Vec::with_capacity(1024);
                let ok = walk_into(&[root.to_string()], session, true, |e| {
                    pending.push(e.clone());
                    if pending.len() >= 1024 {
                        if let Ok(mut slot) = walk_session.entries.lock() {
                            slot.append(&mut pending);
                        }
                    }
                    true
                });
                if !ok {
                    session.fail("cancelled".into());
                    return;
                }
                if !pending.is_empty() {
                    if let Ok(mut slot) = session_arc.entries.lock() {
                        slot.append(&mut pending);
                    }
                }
            }
            let snapshot: Vec<ScanEntry> = session
                .entries
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let _ = save_index_file(file, &root_norm, &snapshot);
            snapshot
        }
    };
    let files = entries.iter().filter(|e| !e.is_dir).count() as u64;
    let bytes: u64 = entries.iter().map(|e| e.size.max(0) as u64).sum();
    if let Ok(mut slot) = session.entries.lock() {
        *slot = entries;
    }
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
        let term = parse_query_term(t, now_ms);
        if let Some(group) = groups.last_mut() {
            group.push(term);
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

fn parse_query_term(raw: &str, now_ms: i64) -> QueryTerm {
    let (negated, body) = match raw.strip_prefix('!') {
        Some(rest) if !rest.is_empty() => (true, rest),
        _ => (false, raw),
    };
    let lower = body.to_lowercase();
    let mk = |kind: TermKind| QueryTerm { negated, kind };

    if let Some(rest) = lower.strip_prefix("ext:") {
        let exts: Vec<String> = rest
            .split([',', ';'])
            .map(|e| e.trim().trim_start_matches('.').to_string())
            .filter(|e| !e.is_empty())
            .collect();
        if !exts.is_empty() {
            return mk(TermKind::Ext(exts));
        }
    }
    if let Some(rest) = lower.strip_prefix("path:") {
        let rest = rest.trim();
        if !rest.is_empty() {
            return mk(TermKind::Path(rest.to_string()));
        }
    }
    if let Some(rest) = lower.strip_prefix("size:") {
        if let Some(cond) = parse_size_cond(rest) {
            return mk(TermKind::Size(cond));
        }
    }
    if let Some(rest) = lower.strip_prefix("dm:") {
        if let Some(cond) = parse_dm_cond(rest, now_ms) {
            return mk(TermKind::Dm(cond));
        }
    }
    if let Some(rest) = lower.strip_prefix("type:") {
        return match rest.trim() {
            "folder" | "dir" | "directory" => mk(TermKind::TypeDir(true)),
            "file" => mk(TermKind::TypeDir(false)),
            _ => mk(TermKind::Text(lower)),
        };
    }
    if let Some(rest) = body.strip_prefix("*.") {
        let ext = rest.trim().to_lowercase();
        if !ext.is_empty() && !ext.contains('*') && !ext.contains('?') {
            return mk(TermKind::Ext(vec![ext]));
        }
    }
    mk(TermKind::Text(lower))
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
    let s = s.trim();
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
        ("=", s)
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

fn eval_query_term(
    kind: &TermKind,
    entry: &ScanEntry,
    name_lower: &str,
    path_lower: &str,
) -> Option<f32> {
    match kind {
        TermKind::Text(term) => {
            if term.contains('*') || term.contains('?') {
                if glob_match(term, name_lower) {
                    Some(0.9)
                } else if glob_match(term, path_lower) {
                    Some(0.5)
                } else {
                    None
                }
            } else if name_lower.contains(term.as_str()) {
                Some(1.0)
            } else if path_lower.contains(term.as_str()) {
                Some(0.6)
            } else {
                None
            }
        }
        TermKind::Ext(exts) => {
            let ext = name_lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
            if !ext.is_empty() && exts.iter().any(|e| e == ext) {
                Some(0.5)
            } else {
                None
            }
        }
        TermKind::Path(needle) => {
            if path_lower.contains(needle.as_str()) {
                Some(0.5)
            } else {
                None
            }
        }
        TermKind::TypeDir(is_dir) => {
            if entry.is_dir == *is_dir {
                Some(0.3)
            } else {
                None
            }
        }
        TermKind::Size(cond) => {
            if entry.size < 0 {
                return None;
            }
            let size = entry.size as u64;
            let ok = match cond {
                SizeCond::Gt(v) => size > *v,
                SizeCond::Ge(v) => size >= *v,
                SizeCond::Lt(v) => size < *v,
                SizeCond::Le(v) => size <= *v,
                SizeCond::Eq(v) => size == *v,
                SizeCond::Range(lo, hi) => size >= *lo && size <= *hi,
            };
            if ok { Some(0.3) } else { None }
        }
        TermKind::Dm(cond) => {
            let m = entry.mtime_ms;
            let ok = match cond {
                DmCond::Day(start) => m >= *start && m < start + DAY_MS,
                DmCond::GtDay(start) => m >= start + DAY_MS,
                DmCond::GeDay(start) => m >= *start,
                DmCond::LtDay(start) => m < *start,
                DmCond::LeDay(start) => m < start + DAY_MS,
                DmCond::WithinLast(after) => m > *after,
                DmCond::Range(lo, hi) => m >= *lo && m < *hi,
            };
            if ok { Some(0.3) } else { None }
        }
    }
}

/// Score for one entry against the parsed query; None when no OR group
/// matches (all positive terms present, no negated term present).
fn entry_score(groups: &[Vec<QueryTerm>], entry: &ScanEntry) -> Option<f32> {
    let name_lower = entry.name.to_lowercase();
    let path_lower = entry.path.to_lowercase();
    let mut best: Option<f32> = None;
    for group in groups {
        let mut score = 0.0f32;
        let mut ok = true;
        for term in group {
            let hit = eval_query_term(&term.kind, entry, &name_lower, &path_lower);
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

fn run_search(session: &Session, scan_id: u64, query: &str, mode: &str, limit: usize) {
    let Some(source) = get_session(scan_id) else {
        session.fail("search source session missing".into());
        return;
    };
    let entries: Vec<ScanEntry> = source
        .entries
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let mut hits: Vec<(f32, ScanEntry)> = Vec::new();
    if mode == "everything" {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let groups = parse_everything_query(query, now_ms);
        for entry in &entries {
            if !session.wait_if_paused() {
                session.fail("cancelled".into());
                return;
            }
            if let Some(score) = entry_score(&groups, entry) {
                hits.push((score, entry.clone()));
            }
        }
    } else {
        let q = query.to_lowercase();
        for entry in &entries {
            if !session.wait_if_paused() {
                session.fail("cancelled".into());
                return;
            }
            let score = if mode == "substring" {
                if entry.name.to_lowercase().contains(&q) {
                    Some(1.0)
                } else if entry.path.to_lowercase().contains(&q) {
                    Some(0.6)
                } else {
                    None
                }
            } else {
                fuzzy_score(query, &entry.name).map(|s| {
                    let path_bonus = fuzzy_score(query, &entry.path).unwrap_or(0.0) * 0.15;
                    (s + path_bonus).min(1.0)
                })
            };
            if let Some(score) = score {
                hits.push((score, entry.clone()));
            }
        }
    }
    hits.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
            .then_with(|| a.1.path.cmp(&b.1.path))
    });
    let mut emitted: u64 = 0;
    for (score, entry) in hits.iter().take(limit.max(1)) {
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
            Some(s) => s.entries.lock().map(|g| g.clone()).unwrap_or_default(),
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
        // Unknown size value degrades to a text term (no crash, no match).
        assert!(!qwins("size:huge", &big, now));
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

}
