//! Multi-threaded work-stealing BFS filesystem scanner supporting:
//! 1. Unified **Whole File System** scans across all mounted volumes simultaneously,
//! 2. Individual **Volume** scans (with APFS hidden/system space reconciliation), and
//! 3. Custom **Folder** scans.

use crate::model::{
    FileTree, NodeId, NodeKind, VolumeMetrics, FLAG_DENIED, FLAG_EXPANDABLE, FLAG_SCANNED,
};
use crate::platform::{self, DiscoveredVolume};
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Instant;

pub type SharedTree = Arc<RwLock<FileTree>>;

#[derive(Clone, Debug)]
pub enum ScanTarget {
    /// Scans all mounted storage volumes into a single unified `FileTree`.
    WholeSystem(Vec<DiscoveredVolume>),
    /// Scans one mounted volume.
    Volume(DiscoveredVolume),
    /// Scans an arbitrary directory on disk.
    Folder(PathBuf),
}

impl ScanTarget {
    pub fn title(&self) -> String {
        match self {
            ScanTarget::WholeSystem(vols) => format!("Whole File System ({} Volumes)", vols.len()),
            ScanTarget::Volume(v) => v.name.clone(),
            ScanTarget::Folder(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.to_string_lossy().into_owned()),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct FoldPolicy {
    pub max_individual_files_per_dir: usize,
    pub min_individual_file_bytes: u64,
}

impl FoldPolicy {
    pub fn for_capacity(expected_bytes: u64) -> Self {
        if expected_bytes >= 1_000_000_000_000 {
            Self { max_individual_files_per_dir: 48, min_individual_file_bytes: 256 * 1024 }
        } else if expected_bytes >= 100_000_000_000 {
            Self { max_individual_files_per_dir: 64, min_individual_file_bytes: 64 * 1024 }
        } else {
            Self { max_individual_files_per_dir: 100, min_individual_file_bytes: 16 * 1024 }
        }
    }
}

#[derive(Default)]
pub struct ScanProgress {
    pub files_scanned: AtomicU64,
    pub dirs_scanned: AtomicU64,
    pub bytes_scanned: AtomicU64,
    pub expected_bytes: AtomicU64,
    pub errors: AtomicU64,
    pub finished: AtomicBool,
    pub cancelled: AtomicBool,
    pub status_text: Mutex<String>,
    pub current_path: Mutex<String>,
}

impl ScanProgress {
    pub fn set_status(&self, msg: impl Into<String>) {
        *self.status_text.lock().unwrap() = msg.into();
    }

    pub fn status(&self) -> String {
        self.status_text.lock().unwrap().clone()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }

    #[allow(dead_code)]
    pub fn fraction(&self) -> Option<f32> {
        if self.is_finished() {
            return Some(1.0);
        }
        let exp = self.expected_bytes.load(Ordering::Relaxed);
        if exp == 0 {
            return None;
        }
        let seen = self.bytes_scanned.load(Ordering::Relaxed);
        Some(((seen as f64 / exp as f64).clamp(0.01, 0.99)) as f32)
    }
}

pub struct ScanSession {
    pub target: ScanTarget,
    pub tree: SharedTree,
    pub progress: Arc<ScanProgress>,
}

#[derive(Clone)]
struct VolumeScope {
    vol_node: NodeId,
    root_path: PathBuf,
    allowed_devs: Vec<u64>,
    skip_paths: Vec<PathBuf>,
    policy: FoldPolicy,
    is_volume_root: bool,
    volume_space: Option<(u64, u64)>,
}

struct WorkItem {
    node_id: NodeId,
    dir_path: PathBuf,
    scope_idx: usize,
}

struct WorkQueue {
    state: Mutex<(VecDeque<WorkItem>, usize)>,
    cv: Condvar,
}

struct ScanSharedState {
    scopes: Vec<VolumeScope>,
    seen_hardlinks: Mutex<HashSet<(u64, u64)>>,
    #[allow(dead_code)]
    seen_clones: Mutex<HashSet<(u64, u64)>>,
    progress: Arc<ScanProgress>,
}

#[derive(Default)]
struct DirBatch {
    subdirs: Vec<(String, u64, i64)>,
    mounts: Vec<String>,
    symlinks: Vec<String>,
    kept_files: Vec<(String, u64, i64)>,
    folded_bytes: u64,
    folded_count: u32,
    folded_latest_mtime: i64,
    denied: bool,
}

fn worker_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(4, 10))
        .unwrap_or(6)
}

/// Starts a background multi-threaded scan and returns a live `ScanSession` immediately.
pub fn start_scan(target: ScanTarget) -> ScanSession {
    let progress = Arc::new(ScanProgress::default());
    progress.set_status("Preparing scan…");

    let (tree, scopes) = build_initial_tree_and_scopes(&target, &progress);
    let shared_tree = Arc::new(RwLock::new(tree));

    let t_clone = shared_tree.clone();
    let p_clone = progress.clone();
    std::thread::Builder::new()
        .name("inodelens-scanner".into())
        .spawn(move || {
            let started = Instant::now();
            p_clone.set_status("Scanning storage…");
            execute_parallel_scan(&t_clone, scopes, &p_clone);
            let elapsed = started.elapsed().as_secs_f32();
            if p_clone.is_cancelled() {
                p_clone.set_status(format!("Scan stopped ({elapsed:.1}s)"));
            } else {
                p_clone.set_status(format!("Scanned in {elapsed:.1}s"));
            }
            p_clone.finished.store(true, Ordering::Relaxed);
        })
        .expect("failed to spawn scanner thread");

    ScanSession {
        target,
        tree: shared_tree,
        progress,
    }
}

/// Synchronous scan helper used by the CLI (`inodelens scan`, `inodelens reclaim`, etc.).
pub fn run_scan_blocking(target: ScanTarget) -> (FileTree, Arc<ScanProgress>) {
    let progress = Arc::new(ScanProgress::default());
    let (tree, scopes) = build_initial_tree_and_scopes(&target, &progress);
    let shared = Arc::new(RwLock::new(tree));
    execute_parallel_scan(&shared, scopes, &progress);
    progress.finished.store(true, Ordering::Relaxed);
    let final_tree = Arc::try_unwrap(shared)
        .ok()
        .expect("scanner threads completed")
        .into_inner()
        .unwrap();
    (final_tree, progress)
}

fn build_initial_tree_and_scopes(
    target: &ScanTarget,
    progress: &Arc<ScanProgress>,
) -> (FileTree, Vec<VolumeScope>) {
    match target {
        ScanTarget::WholeSystem(volumes) => {
            let mut tree = FileTree::new_whole_system("Whole File System");
            let mut scopes = Vec::with_capacity(volumes.len());
            let mut total_expected = 0u64;
            for v in volumes {
                let used = v.used_bytes();
                total_expected = total_expected.saturating_add(used);
                let label = if v.is_boot {
                    format!("{} (/)", v.name)
                } else {
                    format!("{} ({})", v.name, v.mount_point.display())
                };
                let vol_node = tree.add_volume_root(
                    &label,
                    VolumeMetrics {
                        mount_point: v.mount_point.clone(),
                        fs_type: v.fs_type.clone(),
                        total_bytes: v.total_bytes,
                        free_bytes: v.available_bytes,
                        is_removable: v.is_removable,
                        is_boot: v.is_boot,
                    },
                );
                scopes.push(VolumeScope {
                    vol_node,
                    root_path: v.mount_point.clone(),
                    allowed_devs: platform::allowed_devices_for_root(&v.mount_point),
                    skip_paths: platform::skip_subpaths_for_root(&v.mount_point),
                    policy: FoldPolicy::for_capacity(used),
                    is_volume_root: true,
                    volume_space: Some((v.total_bytes, v.available_bytes)),
                });
            }
            progress.expected_bytes.store(total_expected, Ordering::Relaxed);
            (tree, scopes)
        }
        ScanTarget::Volume(v) => {
            let mut tree =
                FileTree::new_single_root(v.mount_point.clone(), &v.name, NodeKind::VolumeRoot);
            tree.volume_metrics.insert(
                tree.root,
                VolumeMetrics {
                    mount_point: v.mount_point.clone(),
                    fs_type: v.fs_type.clone(),
                    total_bytes: v.total_bytes,
                    free_bytes: v.available_bytes,
                    is_removable: v.is_removable,
                    is_boot: v.is_boot,
                },
            );
            let used = v.used_bytes();
            progress.expected_bytes.store(used, Ordering::Relaxed);
            let scope = VolumeScope {
                vol_node: tree.root,
                root_path: v.mount_point.clone(),
                allowed_devs: platform::allowed_devices_for_root(&v.mount_point),
                skip_paths: platform::skip_subpaths_for_root(&v.mount_point),
                policy: FoldPolicy::for_capacity(used),
                is_volume_root: true,
                volume_space: Some((v.total_bytes, v.available_bytes)),
            };
            (tree, vec![scope])
        }
        ScanTarget::Folder(path) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            let is_vol = platform::is_volume_root(path);
            let kind = if is_vol { NodeKind::VolumeRoot } else { NodeKind::Directory };
            let mut tree = FileTree::new_single_root(path.clone(), &name, kind);
            let space = platform::query_volume_space(path);
            let mut expected = 0u64;
            if let (true, Some((tot, avail))) = (is_vol, space) {
                expected = tot.saturating_sub(avail);
                progress.expected_bytes.store(expected, Ordering::Relaxed);
                tree.volume_metrics.insert(
                    tree.root,
                    VolumeMetrics {
                        mount_point: path.clone(),
                        fs_type: "local".into(),
                        total_bytes: tot,
                        free_bytes: avail,
                        is_removable: path != Path::new("/"),
                        is_boot: path == Path::new("/"),
                    },
                );
            }
            let scope = VolumeScope {
                vol_node: tree.root,
                root_path: path.clone(),
                allowed_devs: platform::allowed_devices_for_root(path),
                skip_paths: platform::skip_subpaths_for_root(path),
                policy: FoldPolicy::for_capacity(expected),
                is_volume_root: is_vol,
                volume_space: space,
            };
            (tree, vec![scope])
        }
    }
}

fn execute_parallel_scan(
    tree: &SharedTree,
    scopes: Vec<VolumeScope>,
    progress: &Arc<ScanProgress>,
) {
    let mut initial_queue = VecDeque::with_capacity(scopes.len());
    for (idx, sc) in scopes.iter().enumerate() {
        initial_queue.push_back(WorkItem {
            node_id: sc.vol_node,
            dir_path: sc.root_path.clone(),
            scope_idx: idx,
        });
    }

    let state = ScanSharedState {
        scopes,
        seen_hardlinks: Mutex::new(HashSet::new()),
        seen_clones: Mutex::new(HashSet::new()),
        progress: progress.clone(),
    };

    let queue = WorkQueue {
        state: Mutex::new((initial_queue, 0)),
        cv: Condvar::new(),
    };

    let n_threads = worker_count();
    std::thread::scope(|s| {
        for _ in 0..n_threads {
            s.spawn(|| worker_loop(tree, &queue, &state));
        }
    });

    // Reconcile unattributed/hidden container space on each completed volume root.
    if !progress.is_cancelled() {
        let mut t = tree.write().unwrap();
        for sc in &state.scopes {
            if sc.is_volume_root {
                if let Some((tot, avail)) = sc.volume_space {
                    let reported_used = tot.saturating_sub(avail);
                    let scanned_used = t.get(sc.vol_node).size;
                    if reported_used > scanned_used + 64 * 1024 * 1024 {
                        let diff = reported_used - scanned_used;
                        let parts = platform::query_hidden_volume_parts(&sc.root_path);
                        t.attach_hidden_space(sc.vol_node, diff, parts);
                    }
                }
            }
        }
    }
}

fn worker_loop(tree: &SharedTree, queue: &WorkQueue, state: &ScanSharedState) {
    loop {
        let item = {
            let mut guard = queue.state.lock().unwrap();
            loop {
                if state.progress.is_cancelled() {
                    queue.cv.notify_all();
                    return;
                }
                if let Some(work) = guard.0.pop_front() {
                    guard.1 += 1;
                    break work;
                }
                if guard.1 == 0 {
                    queue.cv.notify_all();
                    return;
                }
                guard = queue.cv.wait(guard).unwrap();
            }
        };

        let scope = &state.scopes[item.scope_idx];
        if let Ok(mut cur) = state.progress.current_path.try_lock() {
            *cur = item.dir_path.to_string_lossy().into_owned();
        }

        let batch = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            scan_single_directory(&item.dir_path, scope, state)
        }))
        .unwrap_or_else(|_| DirBatch {
            denied: true,
            ..Default::default()
        });

        state.progress.dirs_scanned.fetch_add(1, Ordering::Relaxed);

        let spawned_subdirs = {
            let mut t = tree.write().unwrap();
            if t.is_alive(item.node_id) {
                commit_dir_batch(&mut t, item.node_id, &batch)
            } else {
                Vec::new()
            }
        };

        let mut guard = queue.state.lock().unwrap();
        for (child_id, child_name) in spawned_subdirs {
            guard.0.push_back(WorkItem {
                node_id: child_id,
                dir_path: item.dir_path.join(child_name),
                scope_idx: item.scope_idx,
            });
        }
        guard.1 -= 1;
        drop(guard);
        queue.cv.notify_all();
    }
}

fn scan_single_directory(path: &Path, scope: &VolumeScope, state: &ScanSharedState) -> DirBatch {
    let mut batch = DirBatch::default();
    let mut raw_files: Vec<(String, u64, i64)> = Vec::new();
    let mut files_seen = 0u64;
    let mut bytes_seen = 0u64;

    #[cfg(target_os = "macos")]
    let bulk_succeeded = scan_dir_macos_bulk(
        path,
        scope,
        state,
        &mut batch,
        &mut raw_files,
        &mut files_seen,
        &mut bytes_seen,
    );
    #[cfg(not(target_os = "macos"))]
    let bulk_succeeded = false;

    if !bulk_succeeded
        && !scan_dir_portable(
            path,
            scope,
            state,
            &mut batch,
            &mut raw_files,
            &mut files_seen,
            &mut bytes_seen,
        )
    {
        batch.denied = true;
        state.progress.errors.fetch_add(1, Ordering::Relaxed);
        return batch;
    }

    state.progress.files_scanned.fetch_add(files_seen, Ordering::Relaxed);
    state.progress.bytes_scanned.fetch_add(bytes_seen, Ordering::Relaxed);

    // Keep largest files individually; fold smaller tail files into an expandable SmallFiles node
    // while preserving the exact newest `mtime` across all folded files!
    let cap = scope.policy.max_individual_files_per_dir;
    let min_keep = scope.policy.min_individual_file_bytes;
    if raw_files.len() > cap {
        raw_files.select_nth_unstable_by(cap, |a, b| b.1.cmp(&a.1));
    }
    for (idx, (name, sz, mtime)) in raw_files.into_iter().enumerate() {
        if idx < cap && sz >= min_keep {
            batch.kept_files.push((name, sz, mtime));
        } else {
            batch.folded_bytes += sz;
            batch.folded_count += 1;
            if mtime > batch.folded_latest_mtime {
                batch.folded_latest_mtime = mtime;
            }
        }
    }

    batch
}

#[cfg(target_os = "macos")]
fn scan_dir_macos_bulk(
    path: &Path,
    scope: &VolumeScope,
    state: &ScanSharedState,
    batch: &mut DirBatch,
    raw_files: &mut Vec<(String, u64, i64)>,
    files_seen: &mut u64,
    bytes_seen: &mut u64,
) -> bool {
    use platform::BulkEntryKind;
    let Ok(entries) = platform::read_dir_bulk_macos(path) else {
        return false;
    };
    for e in entries {
        match e.kind {
            BulkEntryKind::Skipped => {}
            BulkEntryKind::Symlink => {
                // Keep top-level or user symlinks lightweight (0 bytes, never traversed)
                if batch.symlinks.len() < 32 {
                    batch.symlinks.push(e.name);
                }
            }
            BulkEntryKind::MountPoint => {
                batch.mounts.push(e.name);
            }
            BulkEntryKind::Directory => {
                let candidate = path.join(&e.name);
                if scope.skip_paths.iter().any(|sp| sp == &candidate) {
                    continue;
                }
                if !scope.allowed_devs.is_empty() && !scope.allowed_devs.contains(&e.dev) {
                    batch.mounts.push(e.name);
                } else {
                    batch.subdirs.push((e.name, 0, e.mtime));
                }
            }
            BulkEntryKind::File => {
                let mut alloc = e.allocated_bytes;
                if e.nlink > 1 {
                    if !state.seen_hardlinks.lock().unwrap().insert((e.dev, e.ino)) {
                        alloc = 0;
                    }
                } else if let Some(cid) = e.apfs_clone_id {
                    if !state.seen_clones.lock().unwrap().insert((e.dev, cid)) {
                        alloc = 0;
                    }
                }
                *files_seen += 1;
                *bytes_seen += alloc;
                raw_files.push((e.name, alloc, e.mtime));
            }
        }
    }
    true
}

fn scan_dir_portable(
    path: &Path,
    scope: &VolumeScope,
    state: &ScanSharedState,
    batch: &mut DirBatch,
    raw_files: &mut Vec<(String, u64, i64)>,
    files_seen: &mut u64,
    bytes_seen: &mut u64,
) -> bool {
    let Ok(rd) = std::fs::read_dir(path) else {
        return false;
    };
    for entry_res in rd {
        let Ok(entry) = entry_res else {
            state.progress.errors.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if ft.is_symlink() {
            if batch.symlinks.len() < 32 {
                batch.symlinks.push(name);
            }
            continue;
        }
        let Ok(md) = entry.metadata() else {
            state.progress.errors.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let summary = platform::summarize_metadata(&md);
        if ft.is_dir() {
            if summary.dataless {
                continue;
            }
            let full = entry.path();
            if scope.skip_paths.iter().any(|sp| sp == &full) {
                continue;
            }
            if !scope.allowed_devs.is_empty() && !scope.allowed_devs.contains(&summary.dev) {
                batch.mounts.push(name);
            } else {
                batch.subdirs.push((name, summary.allocated_bytes, summary.mtime));
                *bytes_seen += summary.allocated_bytes;
            }
        } else if ft.is_file() {
            let mut alloc = summary.allocated_bytes;
            if summary.nlink > 1 && !state.seen_hardlinks.lock().unwrap().insert((summary.dev, summary.ino)) {
                alloc = 0;
            }
            *files_seen += 1;
            *bytes_seen += alloc;
            raw_files.push((name, alloc, summary.mtime));
        }
    }
    true
}

fn commit_dir_batch(
    tree: &mut FileTree,
    dir_node: NodeId,
    batch: &DirBatch,
) -> Vec<(NodeId, String)> {
    let mut new_dirs = Vec::with_capacity(batch.subdirs.len());
    let mut added_bytes = 0u64;
    let mut added_files = 0u32;

    for (name, own_bytes, mtime) in &batch.subdirs {
        let cid = tree.add_child_with_time(dir_node, name, NodeKind::Directory, *own_bytes, 0, *mtime);
        added_bytes += *own_bytes;
        new_dirs.push((cid, name.clone()));
    }
    for mnt in &batch.mounts {
        tree.add_child(dir_node, mnt, NodeKind::ExternalMount, 0, 0);
    }
    for sym in &batch.symlinks {
        tree.add_child(dir_node, sym, NodeKind::Symlink, 0, 0);
    }
    for (fname, fsize, mtime) in &batch.kept_files {
        tree.add_child_with_time(dir_node, fname, NodeKind::File, *fsize, 1, *mtime);
        added_bytes += *fsize;
        added_files += 1;
    }
    if batch.folded_count > 0 {
        let label = format!("{} smaller files", crate::model::format_count(batch.folded_count as u64));
        let sid = tree.add_child_with_time(
            dir_node,
            &label,
            NodeKind::SmallFiles,
            batch.folded_bytes,
            batch.folded_count,
            batch.folded_latest_mtime,
        );
        tree.get_mut(sid).flags |= FLAG_EXPANDABLE;
        added_bytes += batch.folded_bytes;
        added_files += batch.folded_count;
    }

    tree.propagate_delta(dir_node, added_bytes as i64, added_files as i64);
    let n = tree.get_mut(dir_node);
    n.flags |= FLAG_SCANNED;
    if batch.denied {
        n.flags |= FLAG_DENIED;
    }
    new_dirs
}

/// Re-reads a directory on disk to expand a folded `SmallFiles` node into individual file nodes.
pub fn expand_small_files_on_disk(tree: &SharedTree, small_node: NodeId) {
    let dir_path = {
        let t = tree.read().unwrap();
        if !t.is_alive(small_node) || t.get(small_node).kind != NodeKind::SmallFiles {
            return;
        }
        let parent = t.get(small_node).parent;
        t.node_path(parent)
    };
    let Some(path) = dir_path else {
        return;
    };

    let mut all_files: Vec<(String, u64, i64)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&path) {
        for entry in rd.flatten() {
            if let Ok(ft) = entry.file_type() {
                if ft.is_file() && !ft.is_symlink() {
                    if let Ok(md) = entry.metadata() {
                        let s = platform::summarize_metadata(&md);
                        let name = entry.file_name().to_string_lossy().into_owned();
                        all_files.push((name, s.allocated_bytes, s.mtime));
                    }
                }
            }
        }
    }

    if !all_files.is_empty() {
        let mut t = tree.write().unwrap();
        t.expand_small_bucket(small_node, all_files);
    }
}
