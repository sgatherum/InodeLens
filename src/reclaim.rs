//! Smart Reclaimable & Dev/AI Bloat detector.
//! Scans a `FileTree` for rebuildable build artifacts, oversized caches, logs, crash dumps, Trash,
//! and heavy AI/model stores that are prime candidates for **Move & Leave Symlink** or cleanup.

use crate::model::{FileTree, NodeId, NodeKind};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ReclaimCategory {
    BuildArtifacts,
    AiAndModels,
    PackageAndAppCaches,
    LogsAndTrash,
}

impl ReclaimCategory {
    pub const ALL: [ReclaimCategory; 4] = [
        ReclaimCategory::BuildArtifacts,
        ReclaimCategory::AiAndModels,
        ReclaimCategory::PackageAndAppCaches,
        ReclaimCategory::LogsAndTrash,
    ];

    pub fn title(self) -> &'static str {
        match self {
            ReclaimCategory::BuildArtifacts => "Dev & Build Artifacts",
            ReclaimCategory::AiAndModels => "AI Models & Heavy Stores",
            ReclaimCategory::PackageAndAppCaches => "App & Package Caches",
            ReclaimCategory::LogsAndTrash => "Logs, Crash Dumps & Trash",
        }
    }

    pub fn guidance(self) -> &'static str {
        match self {
            ReclaimCategory::BuildArtifacts => "Recreated automatically by compilers & package managers",
            ReclaimCategory::AiAndModels => "Great candidates for Move & Leave Symlink to an external drive",
            ReclaimCategory::PackageAndAppCaches => "Safe to clear; apps re-download or rebuild as needed",
            ReclaimCategory::LogsAndTrash => "Old diagnostics, logs, and trashed items",
        }
    }

    pub fn prefers_move_symlink(self) -> bool {
        matches!(self, ReclaimCategory::AiAndModels)
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ReclaimHit {
    pub node_id: NodeId,
    pub path: PathBuf,
    pub label: String,
    pub rule_name: &'static str,
    pub category: ReclaimCategory,
    pub size: u64,
    pub file_count: u32,
    pub review_recommended: bool,
}

const MIN_RECLAIM_BYTES: u64 = 4 * 1024 * 1024; // Only surface items >= 4 MB to avoid noise

/// Analyzes `tree` and returns non-overlapping reclaimable/relocatable storage hits, largest first.
pub fn detect_reclaimable(tree: &FileTree) -> Vec<ReclaimHit> {
    let mut hits = Vec::new();
    collect_reclaim_dfs(tree, tree.root, &mut hits);
    hits.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    hits
}

fn collect_reclaim_dfs(tree: &FileTree, node_id: NodeId, out: &mut Vec<ReclaimHit>) {
    if !tree.is_alive(node_id) {
        return;
    }
    let node = tree.get(node_id);
    if !matches!(node.kind, NodeKind::Directory | NodeKind::VolumeRoot | NodeKind::SystemRoot) {
        return;
    }

    if node.kind == NodeKind::Directory && node.size >= MIN_RECLAIM_BYTES {
        if let Some(path) = tree.node_path(node_id) {
            if let Some((rule_name, category, review_recommended)) =
                classify_directory(tree, node.parent, &node.name, &path)
            {
                out.push(ReclaimHit {
                    node_id,
                    label: node.name.to_string(),
                    path,
                    rule_name,
                    category,
                    size: node.size,
                    file_count: node.file_count,
                    review_recommended,
                });
                // Do not descend into an already-matched directory (avoids nested `node_modules` duplicates).
                return;
            }
        }
    }

    for child in tree.children(node_id) {
        collect_reclaim_dfs(tree, child, out);
    }
}

fn has_sibling(tree: &FileTree, parent_id: NodeId, dir_path: &Path, marker_file: &str) -> bool {
    (parent_id != crate::model::NO_NODE
        && tree.find_child_by_name(parent_id, marker_file).is_some())
        || dir_path
            .parent()
            .is_some_and(|parent| parent.join(marker_file).exists())
}

fn classify_directory(
    tree: &FileTree,
    parent_id: NodeId,
    name: &str,
    path: &Path,
) -> Option<(&'static str, ReclaimCategory, bool)> {
    let path_str = path.to_string_lossy();
    let lower_name = name.to_ascii_lowercase();

    // 1. Project-local Build Artifacts (verified with sibling project manifests)
    match name {
        "node_modules" if has_sibling(tree, parent_id, path, "package.json") => {
            return Some(("Node.js dependencies (node_modules)", ReclaimCategory::BuildArtifacts, false));
        }
        "target" if has_sibling(tree, parent_id, path, "Cargo.toml") => {
            return Some(("Rust Cargo build output (target/)", ReclaimCategory::BuildArtifacts, false));
        }
        ".build" if has_sibling(tree, parent_id, path, "Package.swift") => {
            return Some(("SwiftPM build artifacts (.build/)", ReclaimCategory::BuildArtifacts, false));
        }
        ".next" if has_sibling(tree, parent_id, path, "package.json") => {
            return Some(("Next.js build cache (.next/)", ReclaimCategory::BuildArtifacts, false));
        }
        ".nuxt" | ".turbo" | ".parcel-cache" if has_sibling(tree, parent_id, path, "package.json") => {
            return Some(("Frontend bundler cache", ReclaimCategory::BuildArtifacts, false));
        }
        "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" => {
            return Some(("Python bytecode/tool cache", ReclaimCategory::BuildArtifacts, false));
        }
        ".venv" | "venv"
            if has_sibling(tree, parent_id, path, "pyproject.toml")
                || has_sibling(tree, parent_id, path, "requirements.txt") =>
        {
            return Some(("Python virtual environment", ReclaimCategory::BuildArtifacts, true));
        }
        "DerivedData" if path_str.contains("/Library/Developer/Xcode/") => {
            return Some(("Xcode DerivedData", ReclaimCategory::BuildArtifacts, false));
        }
        "Archives" if path_str.contains("/Library/Developer/Xcode/") => {
            return Some(("Xcode App Archives", ReclaimCategory::BuildArtifacts, true));
        }
        "CoreSimulator" if path_str.contains("/Library/Developer/") => {
            return Some(("Xcode iOS/watchOS Simulators", ReclaimCategory::BuildArtifacts, true));
        }
        _ => {}
    }

    // 2. AI Models & Heavy Data Stores (Prime candidates for Move & Leave Symlink!)
    if lower_name == ".ollama" || path_str.ends_with("/.ollama/models") {
        return Some(("Ollama Local LLM Store", ReclaimCategory::AiAndModels, true));
    }
    if lower_name == "huggingface" && (path_str.contains("/.cache/") || path_str.contains("/Library/Caches/")) {
        return Some(("Hugging Face Model Cache", ReclaimCategory::AiAndModels, true));
    }
    if lower_name == ".lmstudio" || path_str.ends_with("/.lmstudio/models") {
        return Some(("LM Studio Models", ReclaimCategory::AiAndModels, true));
    }
    if (lower_name == "torch" || lower_name == "whisper" || lower_name == "mlx")
        && path_str.contains("/.cache/")
    {
        return Some(("Local ML Weight Cache", ReclaimCategory::AiAndModels, true));
    }

    // 3. Package Manager & Application Caches
    if let Some(parent) = path.parent() {
        let parent_str = parent.to_string_lossy();
        if parent_str.ends_with("/Library/Caches") {
            return Some(("macOS Application Cache", ReclaimCategory::PackageAndAppCaches, false));
        }
        if parent_str.ends_with("/.cache") && lower_name == "uv" {
            return Some(("Astral uv Python Wheel & Venv Cache", ReclaimCategory::PackageAndAppCaches, false));
        }
        if parent_str.ends_with("/.cargo") && (name == "registry" || name == "git") {
            return Some(("Rust Cargo Package Cache", ReclaimCategory::PackageAndAppCaches, false));
        }
        if parent_str.ends_with("/Library/Logs") || parent_str == "/Library/Logs" {
            return Some(("Application / System Logs", ReclaimCategory::LogsAndTrash, false));
        }
    }

    if lower_name == ".npm" || path_str.ends_with("/Library/pnpm/store") {
        return Some(("Node Package Manager Cache", ReclaimCategory::PackageAndAppCaches, false));
    }
    if lower_name == ".gradle" && path_str.contains("/Users/") {
        return Some(("Gradle Wrapper & Build Cache", ReclaimCategory::PackageAndAppCaches, false));
    }

    // 4. Trash, Recycle Bins & Crash Reports
    if name == ".Trash"
        || name == ".Trashes"
        || lower_name == "#recycle"
        || lower_name == "$recycle.bin"
    {
        return Some(("Trash / Recycle Bin", ReclaimCategory::LogsAndTrash, true));
    }
    if name == "DiagnosticReports" && path_str.contains("/Logs/") {
        return Some(("macOS Crash & Diagnostic Reports", ReclaimCategory::LogsAndTrash, false));
    }

    None
}
