//! Exact 3-stage Duplicate File Finder:
//! 1. Parallel filesystem walk grouping regular files `>= min_size` by exact byte size (0 disk reads),
//! 2. Fast `xxh3_64` edge pre-filter (first 64 KiB + last 64 KiB) sorted largest-savings-first,
//! 3. 100% full-file streaming `xxh3_128` content verification (eliminating sampled-hash false positives),
//! with macOS APFS clone (`CLONEID`) / hardlink `(dev, ino)` zero-gain detection and app-library protection.

use crate::platform;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use xxhash_rust::xxh3::{xxh3_64_with_seed, Xxh3};

const EDGE_SAMPLE_BYTES: usize = 64 * 1024; // 64 KiB head + 64 KiB tail
const FULL_HASH_BUF_BYTES: usize = 256 * 1024; // 256 KiB streaming buffer

#[derive(Clone, Copy, Debug)]
pub struct DupeScanOptions {
    pub min_file_bytes: u64,
}

impl Default for DupeScanOptions {
    fn default() -> Self {
        Self {
            min_file_bytes: 1024 * 1024, // 1 MB default threshold for fast high-impact results
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoSelectStrategy {
    KeepNewest,
    KeepOldest,
    KeepShortestPath,
    ClearAll,
}

#[derive(Clone, Debug)]
pub struct DuplicateCopy {
    pub path: PathBuf,
    pub mtime: i64,
    pub dev: u64,
    pub ino: u64,
    pub apfs_clone_id: Option<u64>,
    /// True if this file shares physical blocks (hardlink or APFS clone) with an earlier kept copy.
    pub shares_physical_blocks: bool,
    /// True if inside an app-managed library bundle (`.photoslibrary`, `.fcpbundle`, `.logicx`, `.app`, etc.).
    pub locked_in_library: bool,
    /// Marked by user/rule for staging into Trash, Delete, or Move.
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct DuplicateGroup {
    pub file_size: u64,
    pub digest_hex: String,
    pub copies: Vec<DuplicateCopy>,
}

impl DuplicateGroup {
    /// Potential physical bytes freed if all non-locked, non-clone redundant copies are removed.
    pub fn potential_savings(&self) -> u64 {
        if self.copies.len() <= 1 {
            return 0;
        }
        let removable_physical = self
            .copies
            .iter()
            .skip(1)
            .filter(|c| !c.shares_physical_blocks && !c.locked_in_library)
            .count() as u64;
        self.file_size.saturating_mul(removable_physical)
    }

    /// Physical bytes freed by the currently `selected` copies in this group.
    pub fn selected_savings(&self) -> u64 {
        let count = self
            .copies
            .iter()
            .filter(|c| c.selected && !c.shares_physical_blocks && !c.locked_in_library)
            .count() as u64;
        self.file_size.saturating_mul(count)
    }

    pub fn apply_strategy(&mut self, strategy: AutoSelectStrategy) {
        if self.copies.len() <= 1 {
            return;
        }
        if strategy == AutoSelectStrategy::ClearAll {
            for c in &mut self.copies {
                c.selected = false;
            }
            return;
        }

        // Determine the single index to keep (locked library copies are always kept as well).
        let keeper_idx = if let Some(locked_idx) = self.copies.iter().position(|c| c.locked_in_library) {
            locked_idx
        } else {
            match strategy {
                AutoSelectStrategy::KeepNewest => self
                    .copies
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, c)| c.mtime)
                    .map(|(i, _)| i)
                    .unwrap_or(0),
                AutoSelectStrategy::KeepOldest => self
                    .copies
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, c)| c.mtime)
                    .map(|(i, _)| i)
                    .unwrap_or(0),
                AutoSelectStrategy::KeepShortestPath => self
                    .copies
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, c)| c.path.as_os_str().len())
                    .map(|(i, _)| i)
                    .unwrap_or(0),
                AutoSelectStrategy::ClearAll => 0,
            }
        };

        // Recompute `shares_physical_blocks` relative to kept items so we don't mark zero-gain clones!
        let mut kept_inodes: Vec<(u64, u64)> = Vec::new();
        let mut kept_clones: Vec<(u64, u64)> = Vec::new();
        for (i, c) in self.copies.iter().enumerate() {
            if i == keeper_idx || c.locked_in_library {
                if c.ino != 0 && !kept_inodes.contains(&(c.dev, c.ino)) {
                    kept_inodes.push((c.dev, c.ino));
                }
                if let Some(cid) = c.apfs_clone_id {
                    if !kept_clones.contains(&(c.dev, cid)) {
                        kept_clones.push((c.dev, cid));
                    }
                }
            }
        }

        for (i, c) in self.copies.iter_mut().enumerate() {
            if i == keeper_idx || c.locked_in_library {
                c.selected = false;
                c.shares_physical_blocks = false;
            } else {
                let shares_ino = c.ino != 0 && kept_inodes.contains(&(c.dev, c.ino));
                let shares_clone = c.apfs_clone_id.is_some_and(|cid| kept_clones.contains(&(c.dev, cid)));
                c.shares_physical_blocks = shares_ino || shares_clone;
                c.selected = !c.shares_physical_blocks;
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
#[allow(dead_code)]
pub struct DupeStatus {
    pub phase: String,
    pub files_walked: u64,
    pub candidate_files: u64,
    pub bytes_hashed: u64,
    pub bytes_to_hash: u64,
    pub groups_found: usize,
    pub finished: bool,
    pub elapsed: Duration,
}

impl DupeStatus {
    pub fn fraction(&self) -> Option<f32> {
        if self.finished {
            Some(1.0)
        } else if self.bytes_to_hash == 0 {
            None
        } else {
            Some(((self.bytes_hashed as f64 / self.bytes_to_hash as f64).clamp(0.01, 0.99)) as f32)
        }
    }
}

pub struct DuplicateScanHandle {
    cancel: Arc<AtomicBool>,
    finished: Arc<AtomicBool>,
    phase: Arc<Mutex<String>>,
    files_walked: Arc<AtomicU64>,
    candidate_files: Arc<AtomicU64>,
    bytes_hashed: Arc<AtomicU64>,
    bytes_to_hash: Arc<AtomicU64>,
    groups: Arc<Mutex<Vec<DuplicateGroup>>>,
    version: Arc<AtomicU64>,
    started: Instant,
    elapsed_done: Arc<Mutex<Option<Duration>>>,
}

impl DuplicateScanHandle {
    pub fn start(roots: Vec<PathBuf>, opts: DupeScanOptions) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let phase = Arc::new(Mutex::new("Enumerating files…".to_string()));
        let files_walked = Arc::new(AtomicU64::new(0));
        let candidate_files = Arc::new(AtomicU64::new(0));
        let bytes_hashed = Arc::new(AtomicU64::new(0));
        let bytes_to_hash = Arc::new(AtomicU64::new(0));
        let groups = Arc::new(Mutex::new(Vec::new()));
        let version = Arc::new(AtomicU64::new(0));
        let started = Instant::now();
        let elapsed_done = Arc::new(Mutex::new(None));

        let c_cancel = cancel.clone();
        let c_fin = finished.clone();
        let c_phase = phase.clone();
        let c_walk = files_walked.clone();
        let c_cand = candidate_files.clone();
        let c_hashed = bytes_hashed.clone();
        let c_to_hash = bytes_to_hash.clone();
        let c_groups = groups.clone();
        let c_ver = version.clone();
        let c_elapsed = elapsed_done.clone();

        std::thread::Builder::new()
            .name("inodelens-dupes".into())
            .spawn(move || {
                run_duplicate_pipeline(
                    roots,
                    opts,
                    &c_cancel,
                    &c_phase,
                    &c_walk,
                    &c_cand,
                    &c_hashed,
                    &c_to_hash,
                    &c_groups,
                    &c_ver,
                );
                *c_elapsed.lock().unwrap() = Some(started.elapsed());
                c_fin.store(true, Ordering::Relaxed);
            })
            .expect("failed to spawn duplicate finder");

        Self {
            cancel,
            finished,
            phase,
            files_walked,
            candidate_files,
            bytes_hashed,
            bytes_to_hash,
            groups,
            version,
            started,
            elapsed_done,
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn status(&self) -> DupeStatus {
        let g_count = self.groups.lock().unwrap().len();
        DupeStatus {
            phase: self.phase.lock().unwrap().clone(),
            files_walked: self.files_walked.load(Ordering::Relaxed),
            candidate_files: self.candidate_files.load(Ordering::Relaxed),
            bytes_hashed: self.bytes_hashed.load(Ordering::Relaxed),
            bytes_to_hash: self.bytes_to_hash.load(Ordering::Relaxed),
            groups_found: g_count,
            finished: self.finished.load(Ordering::Relaxed),
            elapsed: self
                .elapsed_done
                .lock()
                .unwrap()
                .unwrap_or_else(|| self.started.elapsed()),
        }
    }

    pub fn snapshot_if_changed(&self, seen_version: &mut u64) -> Option<Vec<DuplicateGroup>> {
        let cur = self.version.load(Ordering::Relaxed);
        if cur == *seen_version {
            return None;
        }
        *seen_version = cur;
        Some(self.groups.lock().unwrap().clone())
    }
}

#[derive(Clone)]
struct RawCandidate {
    path: PathBuf,
    mtime: i64,
    dev: u64,
    ino: u64,
    apfs_clone_id: Option<u64>,
}

fn is_protected_app_bundle(path: &Path) -> bool {
    const PROTECTED_SUFFIXES: &[&str] = &[
        ".photoslibrary",
        ".fcpbundle",
        ".imovielibrary",
        ".musiclibrary",
        ".tvlibrary",
        ".lrdata",
        ".cocatalog",
        ".logicx",
        ".band",
        ".app",
    ];
    path.components().any(|comp| {
        let s = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
        PROTECTED_SUFFIXES.iter().any(|suf| s.ends_with(suf))
    })
}

fn should_skip_dupe_dir(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s == "/System"
        || s.starts_with("/System/")
        || s == "/dev"
        || s == "/proc"
        || s == "/sys"
        || s.starts_with("/private/var/vm")
        || s.ends_with("/.git")
}

#[allow(clippy::too_many_arguments)]
fn run_duplicate_pipeline(
    roots: Vec<PathBuf>,
    opts: DupeScanOptions,
    cancel: &AtomicBool,
    phase: &Mutex<String>,
    files_walked: &AtomicU64,
    candidate_files: &AtomicU64,
    bytes_hashed: &AtomicU64,
    bytes_to_hash: &AtomicU64,
    groups_out: &Mutex<Vec<DuplicateGroup>>,
    version_out: &AtomicU64,
) {
    // Deduplicate overlapping roots
    let mut clean_roots: Vec<PathBuf> = Vec::new();
    for r in roots {
        if !clean_roots.iter().any(|existing| r.starts_with(existing)) {
            clean_roots.retain(|existing| !existing.starts_with(&r));
            clean_roots.push(r);
        }
    }

    // Stage 1: Walk directories and bucket files >= min_file_bytes by exact logical byte size.
    let mut by_size: HashMap<u64, Vec<RawCandidate>> = HashMap::new();
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();

    for root in clean_roots {
        let allowed_devs = platform::allowed_devices_for_root(&root);
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            if cancel.load(Ordering::Relaxed) {
                *phase.lock().unwrap() = "Cancelled".into();
                return;
            }
            if should_skip_dupe_dir(&dir) {
                continue;
            }

            #[cfg(target_os = "macos")]
            if let Ok(entries) = platform::read_dir_bulk_macos(&dir) {
                for e in entries {
                    match e.kind {
                        platform::BulkEntryKind::Directory => {
                            if allowed_devs.is_empty() || allowed_devs.contains(&e.dev) {
                                stack.push(dir.join(e.name));
                            }
                        }
                        platform::BulkEntryKind::File => {
                            files_walked.fetch_add(1, Ordering::Relaxed);
                            if !e.dataless && e.logical_bytes >= opts.min_file_bytes && e.allocated_bytes > 0 {
                                let full = dir.join(e.name);
                                if seen_paths.insert(full.clone()) {
                                    by_size.entry(e.logical_bytes).or_default().push(RawCandidate {
                                        path: full,
                                        mtime: e.mtime,
                                        dev: e.dev,
                                        ino: e.ino,
                                        apfs_clone_id: e.apfs_clone_id,
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
                continue;
            }

            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_symlink() {
                    continue;
                }
                let p = entry.path();
                let Ok(md) = entry.metadata() else { continue };
                let s = platform::summarize_metadata(&md);
                if ft.is_dir() {
                    if !s.dataless && (allowed_devs.is_empty() || allowed_devs.contains(&s.dev)) {
                        stack.push(p);
                    }
                } else if ft.is_file() {
                    files_walked.fetch_add(1, Ordering::Relaxed);
                    if !s.dataless && s.logical_bytes >= opts.min_file_bytes && s.allocated_bytes > 0 {
                        if seen_paths.insert(p.clone()) {
                            by_size.entry(s.logical_bytes).or_default().push(RawCandidate {
                                path: p,
                                mtime: s.mtime,
                                dev: s.dev,
                                ino: s.ino,
                                apfs_clone_id: None,
                            });
                        }
                    }
                }
            }
        }
    }

    // Keep only size buckets with >= 2 files, sorted by largest potential savings first!
    let mut size_buckets: Vec<(u64, Vec<RawCandidate>)> =
        by_size.into_iter().filter(|(_, v)| v.len() >= 2).collect();
    size_buckets.sort_unstable_by(|a, b| {
        let sav_a = a.0.saturating_mul((a.1.len() - 1) as u64);
        let sav_b = b.0.saturating_mul((b.1.len() - 1) as u64);
        sav_b.cmp(&sav_a)
    });

    let total_cands: u64 = size_buckets.iter().map(|(_, v)| v.len() as u64).sum();
    let est_bytes: u64 = size_buckets
        .iter()
        .map(|(sz, v)| sz.saturating_mul(v.len() as u64))
        .sum();
    candidate_files.store(total_cands, Ordering::Relaxed);
    bytes_to_hash.store(est_bytes.max(1), Ordering::Relaxed);

    *phase.lock().unwrap() = format!("Verifying {} size-matched candidates…", total_cands);

    // Stage 2 & 3: Edge hash -> Full exact `xxh3_128` verification, publishing groups incrementally!
    for (file_size, cands) in size_buckets {
        if cancel.load(Ordering::Relaxed) {
            *phase.lock().unwrap() = "Cancelled".into();
            return;
        }

        // Stage 2: Fast 64 KiB head + 64 KiB tail hash
        let mut by_edge: HashMap<u64, Vec<RawCandidate>> = HashMap::new();
        for c in cands {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if let Ok(edge_h) = compute_edge_hash(&c.path, file_size) {
                by_edge.entry(edge_h).or_default().push(c);
            } else {
                bytes_hashed.fetch_add(file_size, Ordering::Relaxed);
            }
        }

        // Account skipped unique-edge candidates toward progress
        for (_, edge_group) in &by_edge {
            if edge_group.len() < 2 {
                bytes_hashed.fetch_add(file_size * edge_group.len() as u64, Ordering::Relaxed);
            }
        }

        // Stage 3: Full streaming `xxh3_128` exact hash on edge collisions
        for (_, edge_group) in by_edge.into_iter().filter(|(_, g)| g.len() >= 2) {
            let mut by_full: HashMap<u128, Vec<RawCandidate>> = HashMap::new();
            for c in edge_group {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(full_digest) = compute_full_xxh3_128(&c.path, bytes_hashed, cancel) {
                    by_full.entry(full_digest).or_default().push(c);
                }
            }

            let mut published_any = false;
            for (digest, mut matches) in by_full.into_iter().filter(|(_, m)| m.len() >= 2) {
                // Sort copies deterministically: protected libraries first, then shortest path, then oldest
                matches.sort_by(|a, b| {
                    is_protected_app_bundle(&b.path)
                        .cmp(&is_protected_app_bundle(&a.path))
                        .then_with(|| a.path.as_os_str().len().cmp(&b.path.as_os_str().len()))
                        .then_with(|| a.mtime.cmp(&b.mtime))
                });

                let mut seen_inodes = HashSet::new();
                let mut seen_clones = HashSet::new();
                let mut copies = Vec::with_capacity(matches.len());

                for (idx, m) in matches.into_iter().enumerate() {
                    let locked = is_protected_app_bundle(&m.path);
                    let shares_ino = m.ino != 0 && !seen_inodes.insert((m.dev, m.ino));
                    let shares_clone = m
                        .apfs_clone_id
                        .is_some_and(|cid| !seen_clones.insert((m.dev, cid)));
                    let shares_physical = shares_ino || shares_clone;
                    let selected = idx > 0 && !locked && !shares_physical;
                    copies.push(DuplicateCopy {
                        path: m.path,
                        mtime: m.mtime,
                        dev: m.dev,
                        ino: m.ino,
                        apfs_clone_id: m.apfs_clone_id,
                        shares_physical_blocks: shares_physical,
                        locked_in_library: locked,
                        selected,
                    });
                }

                let group = DuplicateGroup {
                    file_size,
                    digest_hex: format!("{digest:032x}"),
                    copies,
                };
                groups_out.lock().unwrap().push(group);
                published_any = true;
            }

            if published_any {
                let mut g = groups_out.lock().unwrap();
                g.sort_unstable_by(|a, b| b.potential_savings().cmp(&a.potential_savings()));
                drop(g);
                version_out.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    let final_count = groups_out.lock().unwrap().len();
    *phase.lock().unwrap() = format!("Completed — {final_count} exact duplicate groups");
}

fn compute_edge_hash(path: &Path, size: u64) -> std::io::Result<u64> {
    let mut f = std::fs::File::open(path)?;
    if size <= (EDGE_SAMPLE_BYTES * 2) as u64 {
        let mut buf = Vec::with_capacity(size as usize);
        f.read_to_end(&mut buf)?;
        Ok(xxh3_64_with_seed(&buf, size))
    } else {
        let mut buf = vec![0u8; EDGE_SAMPLE_BYTES * 2];
        f.read_exact(&mut buf[..EDGE_SAMPLE_BYTES])?;
        f.seek(SeekFrom::End(-(EDGE_SAMPLE_BYTES as i64)))?;
        f.read_exact(&mut buf[EDGE_SAMPLE_BYTES..])?;
        Ok(xxh3_64_with_seed(&buf, size))
    }
}

fn compute_full_xxh3_128(
    path: &Path,
    bytes_hashed: &AtomicU64,
    cancel: &AtomicBool,
) -> std::io::Result<u128> {
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Xxh3::new();
    let mut buf = vec![0u8; FULL_HASH_BUF_BYTES];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        bytes_hashed.fetch_add(n as u64, Ordering::Relaxed);
    }
    Ok(hasher.digest128())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_duplicate_finder_rejects_same_edge_different_middle() {
        let base = std::env::temp_dir().join(format!("inodelens_dupes_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        // Two 256 KiB files with identical 64 KiB head & tail, differing ONLY in the middle byte!
        // Sampled-only duplicate finders can misclassify files that differ between sample offsets;
        // InodeLens's Stage 3 exact full-file xxh3_128 must separate them while catching true duplicates.
        let mut data_a = vec![7u8; 256 * 1024];
        data_a[128 * 1024] = 0xAA;
        let mut data_b = data_a.clone();
        data_b[128 * 1024] = 0xBB;

        std::fs::write(base.join("a1.bin"), &data_a).unwrap();
        std::fs::write(base.join("a2_copy.bin"), &data_a).unwrap();
        std::fs::write(base.join("b_different_middle.bin"), &data_b).unwrap();

        let handle = DuplicateScanHandle::start(
            vec![base.clone()],
            DupeScanOptions { min_file_bytes: 1024 },
        );
        while !handle.status().finished {
            std::thread::sleep(Duration::from_millis(10));
        }

        let mut ver = 0;
        let groups = handle.snapshot_if_changed(&mut ver).unwrap_or_default();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].copies.len(), 2);

        let _ = std::fs::remove_dir_all(&base);
    }
}
