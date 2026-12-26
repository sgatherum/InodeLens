//! Storage Action Queue & asynchronous execution engine:
//! - Direct Move / Relocate (atomic same-volume rename or verified cross-volume streaming copy + cleanup)
//! - Move & Leave Symlink (transparently offload heavy folders to external volumes without breaking app paths)
//! - Move to Trash (macOS `NSFileManager` native trash)
//! - Permanent Delete
//! - OS Finder / Terminal integration

use crate::model::{NodeId, NO_NODE};
use crate::platform;
use crate::safety::{SafetyPolicy, SafetyVerdict};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const STREAM_CHUNK_BYTES: usize = 1024 * 1024; // 1 MiB streaming copy chunks

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPolicy {
    /// Automatically renames conflicting destination items (`name (2).ext`).
    Rename,
    /// Skips items that already exist at the destination.
    Skip,
    /// Replaces an existing destination item (checked against SafetyPolicy first).
    Overwrite,
}

impl ConflictPolicy {
    pub fn label(self) -> &'static str {
        match self {
            ConflictPolicy::Rename => "Auto-Rename on Conflict",
            ConflictPolicy::Skip => "Skip Existing",
            ConflictPolicy::Overwrite => "Overwrite Existing",
        }
    }
}

#[derive(Clone, Debug)]
pub enum StorageOperation {
    MoveToTrash,
    PermanentDelete,
    Move {
        dest_dir: PathBuf,
        leave_symlink: bool,
        conflict: ConflictPolicy,
    },
}

impl StorageOperation {
    pub fn verb(&self) -> &'static str {
        match self {
            StorageOperation::MoveToTrash => "Moving to Trash",
            StorageOperation::PermanentDelete => "Permanently deleting",
            StorageOperation::Move { leave_symlink: true, .. } => "Moving & symlinking",
            StorageOperation::Move { leave_symlink: false, .. } => "Moving storage",
        }
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct QueuedItem {
    pub node_id: NodeId,
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub verdict: SafetyVerdict,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum CompletedEffect {
    Removed {
        node_id: NodeId,
        path: PathBuf,
        bytes: u64,
    },
    Relocated {
        node_id: NodeId,
        src_path: PathBuf,
        dest_path: PathBuf,
        bytes: u64,
        left_symlink: bool,
    },
}

#[derive(Default, Debug)]
pub struct ActionJobProgress {
    pub total_bytes: AtomicU64,
    pub processed_bytes: AtomicU64,
    pub total_items: AtomicU64,
    pub completed_items: AtomicU64,
    pub bytes_affected: AtomicU64,
    pub current_item: Mutex<String>,
    pub phase_label: Mutex<String>,
    pub errors: Mutex<Vec<String>>,
    pub effects: Mutex<Vec<CompletedEffect>>,
    pub finished: AtomicBool,
    pub cancelled: AtomicBool,
}

impl ActionJobProgress {
    pub fn fraction(&self) -> f32 {
        if self.finished.load(Ordering::Relaxed) {
            return 1.0;
        }
        let tot = self.total_bytes.load(Ordering::Relaxed).max(1);
        let done = self.processed_bytes.load(Ordering::Relaxed);
        (done as f64 / tot as f64).clamp(0.0, 0.99) as f32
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

    pub fn drain_effects(&self) -> Vec<CompletedEffect> {
        let mut g = self.effects.lock().unwrap();
        std::mem::take(&mut *g)
    }

    fn set_phase(&self, phase: impl Into<String>) {
        *self.phase_label.lock().unwrap() = phase.into();
    }

    fn set_current(&self, path: impl Into<String>) {
        *self.current_item.lock().unwrap() = path.into();
    }

    fn push_error(&self, err: impl Into<String>) {
        self.errors.lock().unwrap().push(err.into());
    }
}

/// Spawns a background worker thread executing `op` over `items`, streaming progress and live tree effects.
pub fn start_action_job(items: Vec<QueuedItem>, op: StorageOperation) -> Arc<ActionJobProgress> {
    let progress = Arc::new(ActionJobProgress::default());
    let total_bytes: u64 = items.iter().map(|i| i.size).sum();
    progress.total_bytes.store(total_bytes.max(1), Ordering::Relaxed);
    progress.total_items.store(items.len() as u64, Ordering::Relaxed);
    progress.set_phase(op.verb());

    let p_clone = progress.clone();
    std::thread::Builder::new()
        .name("inodelens-action".into())
        .spawn(move || {
            run_action_batch(&items, &op, &p_clone);
            p_clone.set_current("");
            p_clone.finished.store(true, Ordering::Relaxed);
        })
        .expect("failed to spawn action thread");

    progress
}

/// Synchronous wrapper used by CLI commands (`inodelens move`, `inodelens trash`, `inodelens delete`).
pub fn run_action_blocking(items: Vec<QueuedItem>, op: StorageOperation) -> Arc<ActionJobProgress> {
    let progress = Arc::new(ActionJobProgress::default());
    let total_bytes: u64 = items.iter().map(|i| i.size).sum();
    progress.total_bytes.store(total_bytes.max(1), Ordering::Relaxed);
    progress.total_items.store(items.len() as u64, Ordering::Relaxed);
    progress.set_phase(op.verb());
    run_action_batch(&items, &op, &progress);
    progress.finished.store(true, Ordering::Relaxed);
    progress
}

fn run_action_batch(items: &[QueuedItem], op: &StorageOperation, progress: &ActionJobProgress) {
    let policy = SafetyPolicy::system_default();

    // Pre-flight destination creation & free-space check for Move jobs
    if let StorageOperation::Move { dest_dir, .. } = op {
        if let Err(e) = std::fs::create_dir_all(dest_dir) {
            progress.push_error(format!(
                "Failed to create destination folder '{}': {e}",
                dest_dir.display()
            ));
            return;
        }
        let dst_dev = platform::device_id_of(dest_dir);
        let cross_dev_bytes: u64 = items
            .iter()
            .filter(|it| platform::device_id_of(&it.path) != dst_dev)
            .map(|it| it.size)
            .sum();
        if cross_dev_bytes > 0 {
            if let Some((_, avail)) = platform::query_volume_space(dest_dir) {
                // Keep a 64 MiB safety headroom on destination volume
                if avail < cross_dev_bytes.saturating_add(64 * 1024 * 1024) {
                    progress.push_error(format!(
                        "Insufficient free space on '{}': requires {}, available {}",
                        dest_dir.display(),
                        crate::model::format_bytes(cross_dev_bytes),
                        crate::model::format_bytes(avail)
                    ));
                    return;
                }
            }
        }
    }

    for item in items {
        if progress.is_cancelled() {
            progress.push_error("Operation cancelled by user.".to_string());
            break;
        }

        progress.set_current(item.path.to_string_lossy());
        let item_start_bytes = progress.processed_bytes.load(Ordering::Relaxed);

        // Final safety gate immediately before touching the filesystem
        if let SafetyVerdict::Forbidden(reason) = policy.evaluate(&item.path) {
            progress.push_error(format!("{}: refused ({reason})", item.path.display()));
            progress
                .processed_bytes
                .store(item_start_bytes + item.size, Ordering::Relaxed);
            progress.completed_items.fetch_add(1, Ordering::Relaxed);
            continue;
        }

        let res: Result<Option<CompletedEffect>, String> = match op {
            StorageOperation::MoveToTrash => {
                move_path_to_trash(&item.path).map(|()| {
                    Some(CompletedEffect::Removed {
                        node_id: item.node_id,
                        path: item.path.clone(),
                        bytes: item.size,
                    })
                })
            }
            StorageOperation::PermanentDelete => {
                delete_path_permanently(&item.path, progress).map(|()| {
                    Some(CompletedEffect::Removed {
                        node_id: item.node_id,
                        path: item.path.clone(),
                        bytes: item.size,
                    })
                })
            }
            StorageOperation::Move {
                dest_dir,
                leave_symlink,
                conflict,
            } => execute_single_move(item, dest_dir, *leave_symlink, *conflict, &policy, progress),
        };

        match res {
            Ok(Some(effect)) => {
                progress.bytes_affected.fetch_add(item.size, Ordering::Relaxed);
                progress.effects.lock().unwrap().push(effect);
            }
            Ok(None) => {
                // Skipped cleanly due to ConflictPolicy::Skip
            }
            Err(err_msg) => {
                progress.push_error(format!("{}: {err_msg}", item.path.display()));
            }
        }

        progress
            .processed_bytes
            .store(item_start_bytes + item.size, Ordering::Relaxed);
        progress.completed_items.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn move_path_to_trash(path: &Path) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut ctx = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx.delete(path).map_err(|e| e.to_string())
}

pub fn delete_path_permanently(path: &Path, progress: &ActionJobProgress) -> Result<(), String> {
    let md = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    let ft = md.file_type();
    if ft.is_dir() && !ft.is_symlink() {
        let rd = std::fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
        for entry in rd {
            if progress.is_cancelled() {
                return Err("cancelled".into());
            }
            let entry = entry.map_err(|e| e.to_string())?;
            delete_path_permanently(&entry.path(), progress)?;
        }
        std::fs::remove_dir(path).map_err(|e| format!("{}: {e}", path.display()))
    } else {
        let alloc = platform::summarize_metadata(&md).allocated_bytes;
        if let Err(e) = std::fs::remove_file(path) {
            #[allow(clippy::permissions_set_readonly_false)]
            {
                let mut perms = md.permissions();
                if perms.readonly() {
                    perms.set_readonly(false);
                    let _ = std::fs::set_permissions(path, perms);
                    std::fs::remove_file(path).map_err(|e2| format!("{}: {e2}", path.display()))?;
                } else {
                    return Err(format!("{}: {e}", path.display()));
                }
            }
        }
        progress.processed_bytes.fetch_add(alloc, Ordering::Relaxed);
        Ok(())
    }
}

fn resolve_destination_path(
    src: &Path,
    dest_dir: &Path,
    conflict: ConflictPolicy,
    policy: &SafetyPolicy,
    progress: &ActionJobProgress,
) -> Result<Option<PathBuf>, String> {
    let file_name = src
        .file_name()
        .ok_or_else(|| format!("Cannot determine filename for '{}'", src.display()))?;
    let candidate = dest_dir.join(file_name);

    if std::fs::symlink_metadata(&candidate).is_err() {
        return Ok(Some(candidate));
    }

    match conflict {
        ConflictPolicy::Skip => Ok(None),
        ConflictPolicy::Overwrite => {
            if let SafetyVerdict::Forbidden(why) = policy.evaluate(&candidate) {
                return Err(format!("Refusing to overwrite protected target '{}': {why}", candidate.display()));
            }
            delete_path_permanently(&candidate, progress)?;
            Ok(Some(candidate))
        }
        ConflictPolicy::Rename => {
            let stem = src
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| file_name.to_string_lossy().into_owned());
            let ext = src.extension().map(|e| e.to_string_lossy().into_owned());
            for n in 2..10_000u32 {
                let next_name = match &ext {
                    Some(e) if !src.is_dir() => format!("{stem} ({n}).{e}"),
                    _ => format!("{} ({n})", file_name.to_string_lossy()),
                };
                let next_path = dest_dir.join(next_name);
                if std::fs::symlink_metadata(&next_path).is_err() {
                    return Ok(Some(next_path));
                }
            }
            Err("Too many conflicting filenames in destination".into())
        }
    }
}

fn execute_single_move(
    item: &QueuedItem,
    dest_dir: &Path,
    leave_symlink: bool,
    conflict: ConflictPolicy,
    policy: &SafetyPolicy,
    progress: &ActionJobProgress,
) -> Result<Option<CompletedEffect>, String> {
    policy.validate_move(&item.path, dest_dir)?;

    if !item.path.exists() && std::fs::symlink_metadata(&item.path).is_err() {
        return Err("Source path no longer exists".into());
    }

    let Some(final_dest) =
        resolve_destination_path(&item.path, dest_dir, conflict, policy, progress)?
    else {
        return Ok(None);
    };

    // 1. Try instant same-filesystem atomic `rename` first.
    progress.set_phase(if leave_symlink {
        "Relocating & linking"
    } else {
        "Moving (same volume)"
    });

    match std::fs::rename(&item.path, &final_dest) {
        Ok(()) => {
            progress.processed_bytes.fetch_add(item.size, Ordering::Relaxed);
        }
        Err(rename_err) => {
            // Cross-device move (`EXDEV`, raw error 18 on macOS/Linux) or filesystem boundary:
            // perform verified streaming copy to a staging path in `dest_dir`, rename into place, then remove source.
            let is_cross_device = rename_err.raw_os_error() == Some(libc::EXDEV)
                || platform::device_id_of(&item.path) != platform::device_id_of(dest_dir);
            if !is_cross_device {
                return Err(format!("Rename failed: {rename_err}"));
            }

            progress.set_phase("Copying across volumes…");
            let staging_name = format!(
                ".inodelens-staging-{}-{}",
                std::process::id(),
                final_dest
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "item".into())
            );
            let staging_dest = dest_dir.join(staging_name);
            if std::fs::symlink_metadata(&staging_dest).is_ok() {
                let _ = delete_path_permanently(&staging_dest, progress);
            }

            if let Err(copy_err) = copy_tree_verified(&item.path, &staging_dest, progress) {
                // Clean up partial staging tree and leave original source 100% intact!
                let cleanup_dummy = ActionJobProgress::default();
                let _ = delete_path_permanently(&staging_dest, &cleanup_dummy);
                return Err(copy_err);
            }

            std::fs::rename(&staging_dest, &final_dest).map_err(|e| {
                let cleanup_dummy = ActionJobProgress::default();
                let _ = delete_path_permanently(&staging_dest, &cleanup_dummy);
                format!("Failed finalizing moved target '{}': {e}", final_dest.display())
            })?;

            progress.set_phase("Removing original after verification…");
            let dummy_delete_prog = ActionJobProgress::default();
            delete_path_permanently(&item.path, &dummy_delete_prog)?;
        }
    }

    // 2. Optionally place a symbolic link at the original source path pointing to `final_dest`.
    if leave_symlink {
        #[cfg(unix)]
        {
            if let Err(sym_err) = std::os::unix::fs::symlink(&final_dest, &item.path) {
                return Err(format!(
                    "Moved to '{}', but failed creating symlink at '{}': {sym_err}",
                    final_dest.display(),
                    item.path.display()
                ));
            }
        }
    }

    Ok(Some(CompletedEffect::Relocated {
        node_id: item.node_id,
        src_path: item.path.clone(),
        dest_path: final_dest,
        bytes: item.size,
        left_symlink: leave_symlink,
    }))
}

fn copy_tree_verified(
    src: &Path,
    dst: &Path,
    progress: &ActionJobProgress,
) -> Result<(), String> {
    if progress.is_cancelled() {
        return Err("cancelled".into());
    }
    let md = std::fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let ft = md.file_type();

    if ft.is_symlink() {
        #[cfg(unix)]
        {
            let target = std::fs::read_link(src).map_err(|e| format!("{}: {e}", src.display()))?;
            std::os::unix::fs::symlink(&target, dst)
                .map_err(|e| format!("symlink {}: {e}", dst.display()))?;
            return Ok(());
        }
    }

    if ft.is_dir() {
        std::fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {e}", dst.display()))?;
        let rd = std::fs::read_dir(src).map_err(|e| format!("readdir {}: {e}", src.display()))?;
        for entry in rd {
            if progress.is_cancelled() {
                return Err("cancelled".into());
            }
            let entry = entry.map_err(|e| e.to_string())?;
            let child_src = entry.path();
            let child_dst = dst.join(entry.file_name());
            copy_tree_verified(&child_src, &child_dst, progress)?;
        }
        let _ = std::fs::set_permissions(dst, md.permissions());
        preserve_mtime(dst, &md);
        Ok(())
    } else if ft.is_file() {
        let expected_len = md.len();
        let mut reader =
            std::fs::File::open(src).map_err(|e| format!("open {}: {e}", src.display()))?;
        let mut writer =
            std::fs::File::create(dst).map_err(|e| format!("create {}: {e}", dst.display()))?;

        let mut buf = vec![0u8; STREAM_CHUNK_BYTES];
        let mut copied: u64 = 0;
        loop {
            if progress.is_cancelled() {
                return Err("cancelled".into());
            }
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("read {}: {e}", src.display()))?;
            if n == 0 {
                break;
            }
            writer
                .write_all(&buf[..n])
                .map_err(|e| format!("write {}: {e}", dst.display()))?;
            copied += n as u64;
            progress
                .processed_bytes
                .fetch_add(n as u64, Ordering::Relaxed);
        }
        writer
            .sync_data()
            .map_err(|e| format!("fsync {}: {e}", dst.display()))?;
        drop(writer);

        if copied != expected_len {
            return Err(format!(
                "Verification mismatch for '{}': expected {expected_len} bytes, copied {copied} bytes",
                src.display()
            ));
        }
        let _ = std::fs::set_permissions(dst, md.permissions());
        preserve_mtime(dst, &md);
        Ok(())
    } else {
        // Ignore FIFOs / sockets / device specials during folder moves
        Ok(())
    }
}

fn preserve_mtime(dst: &Path, src_md: &std::fs::Metadata) {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::MetadataExt;
        if let Ok(c_dst) = CString::new(dst.as_os_str().as_bytes()) {
            let times = [
                libc::timespec {
                    tv_sec: src_md.atime() as libc::time_t,
                    tv_nsec: src_md.atime_nsec() as libc::c_long,
                },
                libc::timespec {
                    tv_sec: src_md.mtime() as libc::time_t,
                    tv_nsec: src_md.mtime_nsec() as libc::c_long,
                },
            ];
            unsafe {
                libc::utimensat(libc::AT_FDCWD, c_dst.as_ptr(), times.as_ptr(), libc::AT_SYMLINK_NOFOLLOW);
            }
        }
    }
}

/// Builds a `QueuedItem` directly from a filesystem path (used by Duplicate Finder and CLI).
pub fn queued_item_from_path(path: PathBuf, node_id: NodeId, known_size: Option<u64>) -> Option<QueuedItem> {
    let md = std::fs::symlink_metadata(&path).ok()?;
    let is_dir = md.file_type().is_dir() && !md.file_type().is_symlink();
    let size = known_size.unwrap_or_else(|| {
        if is_dir {
            compute_dir_size_quick(&path)
        } else {
            platform::summarize_metadata(&md).allocated_bytes
        }
    });
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let verdict = SafetyPolicy::system_default().evaluate(&path);
    Some(QueuedItem {
        node_id,
        path,
        name,
        size,
        is_dir,
        verdict,
    })
}

fn compute_dir_size_quick(dir: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&cur) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                stack.push(e.path());
            } else if let Ok(md) = e.metadata() {
                total += platform::summarize_metadata(&md).allocated_bytes;
            }
        }
    }
    total
}

pub fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg("-R").arg(path).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        let _ = Command::new("xdg-open").arg(dir).spawn();
    }
}

pub fn open_in_terminal(path: &Path) {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg("-a").arg("Terminal").arg(dir).spawn();
    }
    let _ = (dir, NO_NODE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_and_symlink_roundtrip() {
        let base = std::env::temp_dir().join(format!("inodelens_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src_root = base.join("src_area");
        let dst_root = base.join("dst_area");
        std::fs::create_dir_all(src_root.join("HeavyModels")).unwrap();
        std::fs::create_dir_all(&dst_root).unwrap();

        let payload = vec![42u8; 128 * 1024];
        std::fs::write(src_root.join("HeavyModels/weights.bin"), &payload).unwrap();

        let item = QueuedItem {
            node_id: NO_NODE,
            path: src_root.join("HeavyModels"),
            name: "HeavyModels".into(),
            size: payload.len() as u64,
            is_dir: true,
            verdict: SafetyVerdict::Safe,
        };

        let prog = run_action_blocking(
            vec![item],
            StorageOperation::Move {
                dest_dir: dst_root.clone(),
                leave_symlink: true,
                conflict: ConflictPolicy::Rename,
            },
        );

        assert!(prog.errors.lock().unwrap().is_empty(), "errors: {:?}", prog.errors.lock().unwrap());
        // Destination now holds the real files
        let moved_weights = dst_root.join("HeavyModels/weights.bin");
        assert!(moved_weights.is_file());
        assert_eq!(std::fs::read(&moved_weights).unwrap(), payload);

        // Original path is now a symlink that transparently resolves to the moved weights!
        let orig_link = src_root.join("HeavyModels");
        assert!(std::fs::symlink_metadata(&orig_link).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(orig_link.join("weights.bin")).unwrap(), payload);

        let _ = std::fs::remove_dir_all(&base);
    }
}
