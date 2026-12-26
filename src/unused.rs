//! Unused Files & Dormant Folders Discovery Engine.
//!
//! Combines recursive subtree activity tracking (`Node::last_activity` across all files, including
//! folded small files) with macOS LaunchServices / Finder `com.apple.lastuseddate#PS` and `.app`
//! `ATTR_CMN_ADDEDTIME` metadata so recently opened apps or files are never falsely flagged.
//!
//! Uses top-down **Subtree Consolidation**: when an entire project, folder, or `.app` bundle has
//! had zero file modifications or opens since the cutoff date, it is surfaced as a single high-impact
//! dormant entry rather than flooding the user with hundreds of internal sub-files; when a folder
//! *has* recent activity (e.g. `~/Downloads`), the engine descends inside it to pinpoint old
//! forgotten `.dmg`/`.iso`/`.zip` installers, stale media, or dormant sub-projects.

use crate::model::{unix_now_secs, FileTree, NodeId, NodeKind};
use crate::platform;
use crate::safety::{normalize_path_str, SafetyPolicy, SafetyVerdict};
use std::path::{Path, PathBuf};

const SECS_PER_DAY: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnusedCategory {
    DormantProject,
    DormantFolder,
    UnusedApp,
    InstallerOrArchive,
    DormantMedia,
    AiModelOrDiskImage,
    UnusedLargeFile,
}

impl UnusedCategory {
    pub fn label(self) -> &'static str {
        match self {
            UnusedCategory::DormantProject => "Dormant Project",
            UnusedCategory::DormantFolder => "Dormant Folder",
            UnusedCategory::UnusedApp => "Unused Application",
            UnusedCategory::InstallerOrArchive => "Old Installer / Archive",
            UnusedCategory::DormantMedia => "Unused Media",
            UnusedCategory::AiModelOrDiskImage => "Unused Model / VM / Data",
            UnusedCategory::UnusedLargeFile => "Unused Large File",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            UnusedCategory::DormantProject => "🛠",
            UnusedCategory::DormantFolder => "📂",
            UnusedCategory::UnusedApp => "🚀",
            UnusedCategory::InstallerOrArchive => "📦",
            UnusedCategory::DormantMedia => "🎬",
            UnusedCategory::AiModelOrDiskImage => "◈",
            UnusedCategory::UnusedLargeFile => "▤",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnusedFilter {
    AllConsolidated,
    FoldersAndProjects,
    FilesOnly,
    InstallersAndArchives,
    Applications,
    MediaAndModels,
}

impl UnusedFilter {
    pub fn label(self) -> &'static str {
        match self {
            UnusedFilter::AllConsolidated => "All Unused (Consolidated)",
            UnusedFilter::FoldersAndProjects => "Dormant Folders & Projects",
            UnusedFilter::FilesOnly => "Individual Large Files",
            UnusedFilter::InstallersAndArchives => "Installers & Archives",
            UnusedFilter::Applications => "Unused Apps (.app)",
            UnusedFilter::MediaAndModels => "Media, Models & VMs",
        }
    }

    pub fn matches(self, cat: UnusedCategory, is_dir: bool) -> bool {
        match self {
            UnusedFilter::AllConsolidated => true,
            UnusedFilter::FoldersAndProjects => {
                is_dir && matches!(cat, UnusedCategory::DormantFolder | UnusedCategory::DormantProject)
            }
            UnusedFilter::FilesOnly => !is_dir,
            UnusedFilter::InstallersAndArchives => cat == UnusedCategory::InstallerOrArchive,
            UnusedFilter::Applications => cat == UnusedCategory::UnusedApp,
            UnusedFilter::MediaAndModels => {
                matches!(cat, UnusedCategory::DormantMedia | UnusedCategory::AiModelOrDiskImage)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnusedSort {
    /// Ranks by `size_bytes * clamped_age_days` so massive, long-untouched hogs rise to the top.
    SmartImpact,
    LargestFirst,
    OldestFirst,
}

impl UnusedSort {
    pub fn label(self) -> &'static str {
        match self {
            UnusedSort::SmartImpact => "Smart Impact (Size × Age)",
            UnusedSort::LargestFirst => "Largest Size First",
            UnusedSort::OldestFirst => "Oldest Unused First",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivitySignal {
    Modified,
    SubtreeModified,
    OpenedInMacOs,
}

impl ActivitySignal {
    pub fn label(self) -> &'static str {
        match self {
            ActivitySignal::Modified => "Last modified",
            ActivitySignal::SubtreeModified => "Newest file inside",
            ActivitySignal::OpenedInMacOs => "Last opened",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnusedQuery {
    pub min_age_days: u32,
    pub min_size_bytes: u64,
    pub filter: UnusedFilter,
    pub sort: UnusedSort,
    pub limit: usize,
}

impl Default for UnusedQuery {
    fn default() -> Self {
        Self {
            min_age_days: 180,               // 6 months untouched
            min_size_bytes: 100 * 1_000_000, // 100 MB+
            filter: UnusedFilter::AllConsolidated,
            sort: UnusedSort::SmartImpact,
            limit: 300,
        }
    }
}

#[derive(Clone, Debug)]
pub struct UnusedEntry {
    pub node_id: NodeId,
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub file_count: u32,
    pub is_dir: bool,
    pub category: UnusedCategory,
    pub last_used_ts: i64,
    pub age_days: u32,
    pub signal: ActivitySignal,
}

impl UnusedEntry {
    /// Weighted impact score (`bytes * clamped_days`, capping age weight at 5 years so corrupt 1970 dates don't skew).
    pub fn impact_score(&self) -> u128 {
        let clamped_days = (self.age_days as u128).clamp(1, 365 * 5);
        (self.size as u128).saturating_mul(clamped_days)
    }
}

/// Five-bucket storage age breakdown across all user-actionable storage in the scanned tree.
#[derive(Clone, Debug, Default)]
pub struct AgeDistribution {
    /// Active within last 30 days
    pub active_under_30d: u64,
    /// 30 – 90 days
    pub days_30_to_90: u64,
    /// 90 – 180 days (3 – 6 months)
    pub days_90_to_180: u64,
    /// 180 – 365 days (6 – 12 months)
    pub days_180_to_365: u64,
    /// Over 365 days (1+ years)
    pub over_365d: u64,
}

impl AgeDistribution {
    pub fn total(&self) -> u64 {
        self.active_under_30d
            .saturating_add(self.days_30_to_90)
            .saturating_add(self.days_90_to_180)
            .saturating_add(self.days_180_to_365)
            .saturating_add(self.over_365d)
    }
}

pub struct UnusedReport {
    pub entries: Vec<UnusedEntry>,
    pub total_matching_bytes: u64,
    pub total_matching_count: usize,
    pub age_distribution: AgeDistribution,
    pub now_ts: i64,
}

/// Discovers large unused files and dormant folders across `tree` according to `query`.
pub fn discover_unused(tree: &FileTree, query: UnusedQuery) -> UnusedReport {
    discover_unused_at_time(tree, query, unix_now_secs())
}

pub fn discover_unused_at_time(tree: &FileTree, query: UnusedQuery, now_ts: i64) -> UnusedReport {
    let policy = SafetyPolicy::system_default();
    let home_norm = platform::home_dir().map(|h| normalize_path_str(&h.to_string_lossy()));
    let cutoff_ts = now_ts - (query.min_age_days as i64) * SECS_PER_DAY;

    let mut dist = AgeDistribution::default();
    accumulate_age_distribution(tree, tree.root, now_ts, &policy, home_norm.as_deref(), &mut dist);

    let mut hits: Vec<UnusedEntry> = Vec::new();
    let force_file_descent = query.filter == UnusedFilter::FilesOnly
        || query.filter == UnusedFilter::InstallersAndArchives
        || query.filter == UnusedFilter::MediaAndModels;

    let ctx = WalkCtx {
        tree,
        policy: &policy,
        home_norm: home_norm.as_deref(),
        query,
        now_ts,
        cutoff_ts,
        force_file_descent,
    };

    collect_unused_top_down(&ctx, tree.root, &mut hits);

    match query.sort {
        UnusedSort::SmartImpact => {
            hits.sort_unstable_by(|a, b| {
                b.impact_score()
                    .cmp(&a.impact_score())
                    .then_with(|| b.size.cmp(&a.size))
            });
        }
        UnusedSort::LargestFirst => {
            hits.sort_unstable_by(|a, b| {
                b.size
                    .cmp(&a.size)
                    .then_with(|| b.age_days.cmp(&a.age_days))
            });
        }
        UnusedSort::OldestFirst => {
            hits.sort_unstable_by(|a, b| {
                b.age_days
                    .cmp(&a.age_days)
                    .then_with(|| b.size.cmp(&a.size))
            });
        }
    }

    let total_matching_bytes: u64 = hits.iter().map(|e| e.size).sum();
    let total_matching_count = hits.len();
    hits.truncate(query.limit);

    UnusedReport {
        entries: hits,
        total_matching_bytes,
        total_matching_count,
        age_distribution: dist,
        now_ts,
    }
}

struct WalkCtx<'a> {
    tree: &'a FileTree,
    policy: &'a SafetyPolicy,
    home_norm: Option<&'a str>,
    query: UnusedQuery,
    now_ts: i64,
    cutoff_ts: i64,
    force_file_descent: bool,
}

fn collect_unused_top_down(ctx: &WalkCtx<'_>, node_id: NodeId, out: &mut Vec<UnusedEntry>) {
    if !ctx.tree.is_alive(node_id) {
        return;
    }
    let node = ctx.tree.get(node_id);

    // Virtual / non-actionable / sub-threshold subtrees can be pruned immediately!
    if matches!(
        node.kind,
        NodeKind::HiddenSpace | NodeKind::ExternalMount | NodeKind::Symlink | NodeKind::SmallFiles
    ) {
        return;
    }
    if node_id != ctx.tree.root && node.size < ctx.query.min_size_bytes {
        return;
    }

    if matches!(node.kind, NodeKind::SystemRoot | NodeKind::VolumeRoot) {
        for child in ctx.tree.children(node_id) {
            collect_unused_top_down(ctx, child, out);
        }
        return;
    }

    let Some(path) = ctx.tree.node_path(node_id) else {
        return;
    };
    let path_norm = normalize_path_str(&path.to_string_lossy());

    // Skip OS-protected trees and internal macOS daemon state containers
    if should_skip_subtree_for_unused(&path_norm, ctx.home_norm) {
        return;
    }

    match node.kind {
        NodeKind::Directory => {
            let is_app_bundle = node.name.to_ascii_lowercase().ends_with(".app");

            // Structural umbrella directories (`/Users`, `~`, `~/Downloads`, `/Applications`, etc.)
            // are never reported as a single unused item — always descend into their children.
            if !is_app_bundle
                && (ctx.policy.evaluate(&path).is_forbidden()
                    || is_structural_umbrella_dir(&path_norm, ctx.home_norm))
            {
                for child in ctx.tree.children(node_id) {
                    collect_unused_top_down(ctx, child, out);
                }
                return;
            }

            // Check whether this entire directory / `.app` bundle is dormant!
            if is_app_bundle || !ctx.force_file_descent {
                if node.last_activity > 0 && node.last_activity <= ctx.cutoff_ts {
                    let (eff_ts, signal) = resolve_effective_timestamp(
                        &path,
                        node.last_activity,
                        true,
                        is_app_bundle,
                    );
                    if eff_ts > 0 && eff_ts <= ctx.cutoff_ts {
                        let cat = classify_directory_unused(&node.name, &path, is_app_bundle);
                        if ctx.query.filter.matches(cat, true) {
                            let age_days = ((ctx.now_ts - eff_ts).max(0) / SECS_PER_DAY) as u32;
                            out.push(UnusedEntry {
                                node_id,
                                path,
                                name: node.name.to_string(),
                                size: node.size,
                                file_count: node.file_count,
                                is_dir: true,
                                category: cat,
                                last_used_ts: eff_ts,
                                age_days,
                                signal,
                            });
                        }
                        // Consolidated! Do not flood the report with hundreds of files inside this dormant folder/app.
                        return;
                    }
                }
            }

            // Do not descend inside `.app` bundles looking for internal `.dylib`/resource files
            if is_app_bundle {
                return;
            }

            // Otherwise, this directory has some recent activity (or user asked for file-level breakdown):
            // descend to discover stale subfolders or forgotten large files inside it!
            for child in ctx.tree.children(node_id) {
                collect_unused_top_down(ctx, child, out);
            }
        }

        NodeKind::File => {
            if matches!(ctx.policy.evaluate(&path), SafetyVerdict::Forbidden(_)) {
                return;
            }
            if node.last_activity <= 0 || node.last_activity > ctx.cutoff_ts {
                return;
            }
            let (eff_ts, signal) =
                resolve_effective_timestamp(&path, node.last_activity, false, false);
            if eff_ts <= 0 || eff_ts > ctx.cutoff_ts {
                return;
            }
            let cat = classify_file_unused(&node.name);
            if ctx.query.filter.matches(cat, false) {
                let age_days = ((ctx.now_ts - eff_ts).max(0) / SECS_PER_DAY) as u32;
                out.push(UnusedEntry {
                    node_id,
                    path,
                    name: node.name.to_string(),
                    size: node.size,
                    file_count: 1,
                    is_dir: false,
                    category: cat,
                    last_used_ts: eff_ts,
                    age_days,
                    signal,
                });
            }
        }

        _ => {}
    }
}

fn accumulate_age_distribution(
    tree: &FileTree,
    node_id: NodeId,
    now_ts: i64,
    policy: &SafetyPolicy,
    home_norm: Option<&str>,
    dist: &mut AgeDistribution,
) {
    if !tree.is_alive(node_id) {
        return;
    }
    let node = tree.get(node_id);
    match node.kind {
        NodeKind::File | NodeKind::SmallFiles => {
            if node.last_activity <= 0 || node.size == 0 {
                return;
            }
            let days = ((now_ts - node.last_activity).max(0)) / SECS_PER_DAY;
            if days < 30 {
                dist.active_under_30d += node.size;
            } else if days < 90 {
                dist.days_30_to_90 += node.size;
            } else if days < 180 {
                dist.days_90_to_180 += node.size;
            } else if days < 365 {
                dist.days_180_to_365 += node.size;
            } else {
                dist.over_365d += node.size;
            }
        }
        NodeKind::SystemRoot | NodeKind::VolumeRoot | NodeKind::Directory => {
            if node.kind == NodeKind::Directory {
                if let Some(p) = tree.node_path(node_id) {
                    let norm = normalize_path_str(&p.to_string_lossy());
                    if should_skip_subtree_for_unused(&norm, home_norm) {
                        return;
                    }
                    let _ = policy;
                }
            }
            for c in tree.children(node_id) {
                accumulate_age_distribution(tree, c, now_ts, policy, home_norm, dist);
            }
        }
        _ => {}
    }
}

fn resolve_effective_timestamp(
    path: &Path,
    tree_ts: i64,
    is_dir: bool,
    is_app_bundle: bool,
) -> (i64, ActivitySignal) {
    let default_sig = if is_dir && !is_app_bundle {
        ActivitySignal::SubtreeModified
    } else {
        ActivitySignal::Modified
    };
    if let Some(macos_used) = platform::query_macos_last_used_timestamp(path, is_app_bundle) {
        if macos_used > tree_ts {
            return (macos_used, ActivitySignal::OpenedInMacOs);
        }
    }
    (tree_ts, default_sig)
}

fn should_skip_subtree_for_unused(path_norm: &str, home_norm: Option<&str>) -> bool {
    for sys in [
        "/System",
        "/bin",
        "/sbin",
        "/usr",
        "/etc",
        "/private",
        "/var",
        "/dev",
        "/proc",
        "/sys",
        "/Library/Apple",
        "/Library/Keychains",
        "/Library/Caches",
        "/Library/Logs",
    ] {
        if path_norm == sys || path_norm.starts_with(&format!("{sys}/")) {
            return true;
        }
    }
    if let Some(h) = home_norm {
        for sub in [
            ".ssh",
            ".gnupg",
            ".Trash",
            ".cache",
            "Library/Keychains",
            "Library/Caches",
            "Library/Logs",
            "Library/Preferences",
            "Library/Saved Application State",
            "Library/Containers",
            "Library/Group Containers",
            "Library/Metadata",
            "Library/Mobile Documents",
        ] {
            let full = format!("{h}/{sub}");
            if path_norm == full || path_norm.starts_with(&format!("{full}/")) {
                return true;
            }
        }
    }
    // Skip internal `.git` object folders and dependency caches (handled by Reclaimable & Bloat)
    let leaf = path_norm.rsplit('/').next().unwrap_or("");
    matches!(leaf, ".git" | "node_modules" | ".Trashes" | "#recycle" | "$RECYCLE.BIN")
}

fn is_structural_umbrella_dir(path_norm: &str, home_norm: Option<&str>) -> bool {
    if matches!(
        path_norm,
        "/" | "/Users" | "/home" | "/Applications" | "/Library" | "/Volumes" | "/opt"
    ) {
        return true;
    }
    // Volume root `/Volumes/<Disk>`
    if path_norm.starts_with("/Volumes/")
        && path_norm.trim_matches('/').split('/').count() == 2
    {
        return true;
    }
    if let Some(h) = home_norm {
        if path_norm == h {
            return true;
        }
        for umbrella in [
            "Desktop",
            "Documents",
            "Downloads",
            "Movies",
            "Music",
            "Pictures",
            "Applications",
            "Library",
            "Library/Application Support",
            "Library/Developer",
            "Public",
            "Projects",
            "Code",
            "Developer",
        ] {
            if path_norm == format!("{h}/{umbrella}") {
                return true;
            }
        }
    }
    false
}

fn classify_directory_unused(name: &str, path: &Path, is_app_bundle: bool) -> UnusedCategory {
    if is_app_bundle {
        return UnusedCategory::UnusedApp;
    }
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".fcpbundle")
        || lower.ends_with(".imovielibrary")
        || lower.ends_with(".logicx")
        || lower.ends_with(".photoslibrary")
    {
        return UnusedCategory::DormantMedia;
    }
    if lower.ends_with(".utm") || lower.ends_with(".vmwarevm") || lower.ends_with(".pvm") {
        return UnusedCategory::AiModelOrDiskImage;
    }
    for marker in [
        "Cargo.toml",
        "package.json",
        "Package.swift",
        "pyproject.toml",
        "go.mod",
        ".git",
    ] {
        if path.join(marker).exists() {
            return UnusedCategory::DormantProject;
        }
    }
    UnusedCategory::DormantFolder
}

fn classify_file_unused(name: &str) -> UnusedCategory {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".tar.gz") || lower.ends_with(".tar.xz") || lower.ends_with(".tar.zst") {
        return UnusedCategory::InstallerOrArchive;
    }

    match ext.as_str() {
        "dmg" | "pkg" | "iso" | "ipsw" | "zip" | "tgz" | "7z" | "rar" | "gz" | "xz" | "zst"
        | "tar" | "msi" | "exe" => UnusedCategory::InstallerOrArchive,
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "m4v" | "m4b" | "mp3" | "wav" | "flac"
        | "aiff" | "psd" | "prproj" | "braw" => UnusedCategory::DormantMedia,
        "gguf" | "safetensors" | "pt" | "pth" | "onnx" | "ckpt" | "litertlm" | "tflite"
        | "bin" | "vmdk" | "vdi" | "qcow2" | "img" | "raw" | "parquet" => {
            UnusedCategory::AiModelOrDiskImage
        }
        _ => UnusedCategory::UnusedLargeFile,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::VolumeMetrics;

    #[test]
    fn consolidates_dormant_folders_and_descends_into_active_folders() {
        let now = 1_800_000_000i64;
        let old_ts = now - 400 * SECS_PER_DAY; // 400 days ago
        let recent_ts = now - 5 * SECS_PER_DAY; // 5 days ago

        let mut tree = FileTree::new_single_root(
            PathBuf::from("/Volumes/TestDrive"),
            "TestDrive",
            NodeKind::VolumeRoot,
        );
        tree.volume_metrics.insert(
            tree.root,
            VolumeMetrics {
                mount_point: PathBuf::from("/Volumes/TestDrive"),
                fs_type: "apfs".into(),
                total_bytes: 1_000_000_000_000,
                free_bytes: 500_000_000_000,
                is_removable: true,
                is_boot: false,
            },
        );

        // 1) Wholly dormant 8 GB folder with two internal files (both 400 days old)
        let dormant_dir = tree.add_child_with_time(
            tree.root,
            "OldArchiveFolder",
            NodeKind::Directory,
            0,
            0,
            old_ts,
        );
        let f1 = tree.add_child_with_time(
            dormant_dir,
            "part1.bin",
            NodeKind::File,
            0,
            0,
            old_ts,
        );
        tree.propagate_delta(f1, 5_000_000_000, 1);
        let f2 = tree.add_child_with_time(
            dormant_dir,
            "part2.bin",
            NodeKind::File,
            0,
            0,
            old_ts,
        );
        tree.propagate_delta(f2, 3_000_000_000, 1);

        // 2) Active folder containing one recent file (5 days old) AND one forgotten 4 GB `.dmg` (400 days old)
        let mixed_dir = tree.add_child_with_time(
            tree.root,
            "ActiveWorkspace",
            NodeKind::Directory,
            0,
            0,
            old_ts,
        );
        let recent_file = tree.add_child_with_time(
            mixed_dir,
            "current_notes.md",
            NodeKind::File,
            0,
            0,
            recent_ts,
        );
        tree.propagate_delta(recent_file, 2_000_000, 1);
        let forgotten_dmg = tree.add_child_with_time(
            mixed_dir,
            "macOS_Old_Installer.dmg",
            NodeKind::File,
            0,
            0,
            old_ts,
        );
        tree.propagate_delta(forgotten_dmg, 4_000_000_000, 1);

        let report = discover_unused_at_time(&tree, UnusedQuery::default(), now);

        // Expect ONLY 2 consolidated results: `OldArchiveFolder` (8 GB) and `macOS_Old_Installer.dmg` (4 GB)!
        assert_eq!(report.entries.len(), 2);
        assert_eq!(report.entries[0].name, "OldArchiveFolder");
        assert!(report.entries[0].is_dir);
        assert_eq!(report.entries[0].size, 8_000_000_000);

        assert_eq!(report.entries[1].name, "macOS_Old_Installer.dmg");
        assert!(!report.entries[1].is_dir);
        assert_eq!(report.entries[1].category, UnusedCategory::InstallerOrArchive);
        assert_eq!(report.entries[1].size, 4_000_000_000);
    }
}
