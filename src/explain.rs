//! Intelligent Storage Block Explainer.
//!
//! Identifies what a hovered chart block, folder, bundle, cache, system volume, or file does,
//! which application or OS subsystem uses it, and whether it is safe to clean, relocate via
//! `Move & Symlink`, or keep untouched. Results that inspect lightweight filesystem markers
//! (such as `.cache/uv/archive-v0/<hash>` wheel metadata or project manifests) are memoized in
//! memory so 60–120 FPS hover rendering remains completely instantaneous.

use crate::model::{FileTree, NodeId, NodeKind};
use crate::safety::{normalize_path_str, SafetyPolicy, SafetyVerdict};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockAdviceKind {
    /// Regenerable cache, build artifact, log, or installer archive safe to clean/trash.
    SafeToClean,
    /// Large model store, archive, or media folder ideal for `Move` or `Move & Symlink`.
    GoodToRelocate,
    /// User documents, project source, or live app state — review before removing.
    ReviewCarefully,
    /// OS volume, credential store, or internal structural space — keep untouched.
    ProtectedKeep,
    /// Informational virtual block (e.g. Free Space or folded visual group).
    Informational,
}

impl BlockAdviceKind {
    pub fn badge(self) -> &'static str {
        match self {
            BlockAdviceKind::SafeToClean => "Safe to Clean / Regenerable",
            BlockAdviceKind::GoodToRelocate => "Good Candidate for Move / Symlink",
            BlockAdviceKind::ReviewCarefully => "User or App Data — Review First",
            BlockAdviceKind::ProtectedKeep => "Protected / Critical — Keep",
            BlockAdviceKind::Informational => "Storage Layout Block",
        }
    }
}

#[derive(Clone, Debug)]
pub struct BlockExplanation {
    pub icon: &'static str,
    pub kind_title: String,
    pub used_by: String,
    pub purpose: String,
    pub advice_kind: BlockAdviceKind,
    pub advice_detail: String,
}

static PATH_EXPLAIN_CACHE: OnceLock<Mutex<HashMap<PathBuf, BlockExplanation>>> = OnceLock::new();

fn explain_cache() -> &'static Mutex<HashMap<PathBuf, BlockExplanation>> {
    PATH_EXPLAIN_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Explains a virtual Free Space block on a volume or unified system view.
pub fn explain_free_space() -> BlockExplanation {
    BlockExplanation {
        icon: "🟢",
        kind_title: "Available Free Disk Space".into(),
        used_by: "Filesystem Allocator (Unallocated Blocks)".into(),
        purpose: "Unused physical capacity on this volume ready for new files, downloads, builds, or cross-volume storage moves.".into(),
        advice_kind: BlockAdviceKind::Informational,
        advice_detail: "You can move heavy folders from fuller drives onto volumes with ample free space.".into(),
    }
}

/// Explains a chart-folded `"N smaller items"` visual slice/tile (`SliceRole::TailGroup`).
pub fn explain_tail_group(count: usize, parent_name: &str) -> BlockExplanation {
    BlockExplanation {
        icon: "🗂",
        kind_title: format!("Visual Group of {count} Smaller Items"),
        used_by: format!("Items inside \"{parent_name}\""),
        purpose: "Combines smaller sibling folders and files whose individual slices would be too narrow to see clearly at this zoom level.".into(),
        advice_kind: BlockAdviceKind::Informational,
        advice_detail: "Left-click this block to zoom exclusively into these smaller items.".into(),
    }
}

/// Explains any `NodeId` inside `tree` (using cached path/structure analysis for zero hover lag).
pub fn explain_tree_node(tree: &FileTree, node_id: NodeId) -> BlockExplanation {
    if !tree.is_alive(node_id) {
        return BlockExplanation {
            icon: "📄",
            kind_title: "Removed Item".into(),
            used_by: "Filesystem".into(),
            purpose: "This item was moved or deleted from the live tree.".into(),
            advice_kind: BlockAdviceKind::Informational,
            advice_detail: String::new(),
        };
    }

    let node = tree.get(node_id);
    match node.kind {
        NodeKind::SystemRoot => BlockExplanation {
            icon: "🌐",
            kind_title: "Unified Whole-Filesystem View".into(),
            used_by: "All Mounted Local & External Volumes".into(),
            purpose: "Aggregates every mounted storage volume on your Mac into one non-overlapping storage map (deduplicating APFS firmlinks, hardlinks, and clones).".into(),
            advice_kind: BlockAdviceKind::Informational,
            advice_detail: "Click any volume ring or tile to drill into that disk.".into(),
        },

        NodeKind::VolumeRoot => {
            let (fs_info, removable) = tree
                .volume_metrics
                .get(&node_id)
                .map(|m| (m.fs_type.to_uppercase(), m.is_removable))
                .unwrap_or_else(|| ("LOCAL".into(), false));
            BlockExplanation {
                icon: "💽",
                kind_title: if removable {
                    format!("External / Network Storage Volume ({fs_info})")
                } else {
                    format!("Primary Startup Disk ({fs_info})")
                },
                used_by: if removable {
                    "Mounted External Drive or Network Share (/Volumes)".into()
                } else {
                    "macOS Operating System, Applications & User Home".into()
                },
                purpose: if removable {
                    "Independent mounted storage volume. Great destination for offloading large AI models, archives, and media libraries.".into()
                } else {
                    "Boot APFS volume hosting macOS, installed apps, developer toolchains, and your user profile.".into()
                },
                advice_kind: BlockAdviceKind::Informational,
                advice_detail: "Left-click to explore folders on this volume.".into(),
            }
        }

        NodeKind::HiddenSpace => explain_hidden_space_node(&node.name),

        NodeKind::SmallFiles => BlockExplanation {
            icon: "⋯",
            kind_title: "Folded Small Files Bucket".into(),
            used_by: "Parent Directory".into(),
            purpose: format!(
                "Groups {} smaller files inside this folder into one compact node so scanning millions of files uses minimal RAM while keeping byte and timestamp totals exact.",
                node.file_count
            ),
            advice_kind: BlockAdviceKind::Informational,
            advice_detail: "Left-click to read the folder on disk and expand all individual small files.".into(),
        },

        NodeKind::ExternalMount => BlockExplanation {
            icon: "↗",
            kind_title: "Mount Point to Another Filesystem".into(),
            used_by: "macOS Virtual Filesystem (VFS)".into(),
            purpose: "Directory where a separate disk partition or network share is attached. Skipped inside this volume's scan so its space is never double-counted.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Switch to the mounted volume directly from Disks or Whole File System view to inspect it.".into(),
        },

        NodeKind::Symlink => BlockExplanation {
            icon: "🔗",
            kind_title: "Symbolic Link (Pointer)".into(),
            used_by: "Apps & Shell Path Resolution".into(),
            purpose: "Lightweight filesystem shortcut pointing to a file or folder stored elsewhere (including folders relocated via Move & Link). Consumes near-zero disk blocks.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Removing a symlink deletes only the shortcut, not the target data, though apps expecting this path may lose access.".into(),
        },

        NodeKind::Directory | NodeKind::File => {
            if let Some(path) = tree.node_path(node_id) {
                explain_filesystem_path(
                    &path,
                    node.kind == NodeKind::Directory,
                    Some((tree, node_id)),
                )
            } else {
                explain_by_name_fallback(&node.name, node.kind == NodeKind::Directory)
            }
        }
    }
}

/// Explains an arbitrary path on disk (used by charts as well as Search, Unused, Reclaim & Dupes rows).
pub fn explain_path_cached(path: &Path, is_dir: bool) -> BlockExplanation {
    explain_filesystem_path(path, is_dir, None)
}

fn explain_hidden_space_node(name: &str) -> BlockExplanation {
    if name.contains("VM volume") {
        BlockExplanation {
            icon: "🔒",
            kind_title: "APFS Virtual Memory (Swap) Volume".into(),
            used_by: "macOS Kernel Memory Manager (/System/Volumes/VM)".into(),
            purpose: "Holds compressed RAM swapfiles and sleep images sharing your APFS container when memory pressure rises.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Managed automatically by macOS; space shrinks automatically after closing heavy apps or rebooting.".into(),
        }
    } else if name.contains("Preboot") || name.contains("Recovery") || name.contains("Update") {
        BlockExplanation {
            icon: "🔒",
            kind_title: "APFS Boot, Recovery & OS Update Container Volume".into(),
            used_by: "Apple Silicon Boot Firmware & macOS Software Update".into(),
            purpose: "Dedicated sibling APFS volume storing Secure Boot firmware, macOS Recovery diagnostics, or staged macOS update payloads.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Required for booting and system recovery — never modify manually.".into(),
        }
    } else {
        BlockExplanation {
            icon: "🔒",
            kind_title: "Hidden System, Snapshot & Protected Space".into(),
            used_by: "APFS Snapshots, Spotlight & Protected macOS Folders".into(),
            purpose: "Volume blocks reported as used by the filesystem that aren't in readable user files — typically local Time Machine APFS snapshots, Spotlight indexes, filesystem metadata, or folders gated by macOS Full Disk Access.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Grant InodeLens Full Disk Access in System Settings to reveal protected folders, or run 'tmutil listlocalsnapshots /' to inspect APFS snapshots.".into(),
        }
    }
}

fn explain_filesystem_path(
    path: &Path,
    is_dir: bool,
    tree_ctx: Option<(&FileTree, NodeId)>,
) -> BlockExplanation {
    if let Ok(cache) = explain_cache().lock() {
        if let Some(found) = cache.get(path) {
            return found.clone();
        }
    }

    let computed = compute_path_explanation(path, is_dir, tree_ctx);

    if let Ok(mut cache) = explain_cache().lock() {
        if cache.len() > 8_192 {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), computed.clone());
    }
    computed
}

fn compute_path_explanation(
    path: &Path,
    is_dir: bool,
    tree_ctx: Option<(&FileTree, NodeId)>,
) -> BlockExplanation {
    let norm = normalize_path_str(&path.to_string_lossy());
    let lower_norm = norm.to_ascii_lowercase();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| norm.clone());
    let lower_name = name.to_ascii_lowercase();
    let parent_lower = path
        .parent()
        .map(|p| normalize_path_str(&p.to_string_lossy()).to_ascii_lowercase())
        .unwrap_or_default();

    // ------------------------------------------------------------------------
    // 1. Astral `uv` Python Cache & Individual `archive-v0/<hash>` Wheel Entries
    // ------------------------------------------------------------------------
    if parent_lower.ends_with("/.cache/uv/archive-v0") && is_dir {
        let inspected = inspect_uv_archive_entry(path);
        return match inspected {
            UvArchiveKind::Wheel(pkg) => BlockExplanation {
                icon: "🐍",
                kind_title: format!("uv Cached Python Wheel ({pkg})"),
                used_by: "Astral uv / uvx Python Package Manager".into(),
                purpose: "Unpacked Python wheel stored in ~/.cache/uv/archive-v0 so uv can populate virtual environments instantaneously using APFS copy-on-write (clonefile) without re-extracting.".into(),
                advice_kind: BlockAdviceKind::SafeToClean,
                advice_detail: "Safe to prune via 'uv cache prune' or Trash; existing .venv environments use independent APFS clones and will not break.".into(),
            },
            UvArchiveKind::EphemeralVenv => BlockExplanation {
                icon: "🐍",
                kind_title: "uv Cached Ephemeral Virtualenv".into(),
                used_by: "Astral uv run / uvx Tool Runner".into(),
                purpose: "Cached isolated Python environment built for an on-the-fly 'uv run --with …' or 'uvx' command invocation so subsequent runs start instantly.".into(),
                advice_kind: BlockAdviceKind::SafeToClean,
                advice_detail: "Safe to prune via 'uv cache prune' or Move to Trash; recreated automatically on next uvx/uv run.".into(),
            },
            UvArchiveKind::Generic => BlockExplanation {
                icon: "🐍",
                kind_title: "uv Unpacked Package Archive Entry".into(),
                used_by: "Astral uv / uvx Python Package Manager".into(),
                purpose: "Extracted Python package files cached in ~/.cache/uv/archive-v0 for instant APFS copy-on-write cloning into virtual environments.".into(),
                advice_kind: BlockAdviceKind::SafeToClean,
                advice_detail: "Safe to clean with 'uv cache prune' or 'uv cache clean' without breaking existing .venv folders.".into(),
            },
        };
    }

    if lower_norm.ends_with("/.cache/uv/archive-v0") {
        return BlockExplanation {
            icon: "🐍",
            kind_title: "uv Unpacked Wheel & Ephemeral Venv Store".into(),
            used_by: "Astral uv / uvx Python Package Manager".into(),
            purpose: "Holds extracted Python wheels (PyTorch, JAX, MLX, OpenCV, etc.) and ephemeral 'uvx'/'uv run' environments, cloned into project .venv folders via APFS copy-on-write.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Run 'uv cache prune' to purge stale/unreferenced packages, or 'uv cache clean' to clear all (existing .venv folders keep working).".into(),
        };
    }

    if lower_norm.ends_with("/.cache/uv") || lower_norm.contains("/.cache/uv/") {
        return BlockExplanation {
            icon: "🐍",
            kind_title: "Astral uv Python Package & Interpreter Cache".into(),
            used_by: "uv / uvx Python Toolchain".into(),
            purpose: "Stores downloaded wheels, source distributions, managed Python interpreters, and unpacked wheel archives used to speed up Python environment creation.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to clean via 'uv cache prune' or 'uv cache clean'; packages re-download on demand.".into(),
        };
    }

    // ------------------------------------------------------------------------
    // 2. AI / LLM Model Stores & On-Device Neural Weights
    // ------------------------------------------------------------------------
    if lower_norm.contains("/.ollama") {
        return BlockExplanation {
            icon: "◈",
            kind_title: "Ollama Local LLM Model Weights & Manifests".into(),
            used_by: "Ollama Local AI Server".into(),
            purpose: "Stores multi-gigabyte quantized GGUF model blobs (SHA-256 content-addressed layers) and model manifests for local LLM inference.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Ideal for 'Move & Link' to an external drive (or set OLLAMA_MODELS), or run 'ollama rm <model>' to remove unused models.".into(),
        };
    }

    if lower_norm.contains("/huggingface") {
        return BlockExplanation {
            icon: "◈",
            kind_title: "Hugging Face Model & Dataset Cache".into(),
            used_by: "Hugging Face Transformers, Diffusers, MLX & Python ML Tools".into(),
            purpose: "Caches downloaded neural network weights (.safetensors, .bin), tokenizers, and datasets fetched from huggingface.co.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Great candidate for 'Move & Link' to external storage, or trash old model repo snapshots you no longer run.".into(),
        };
    }

    if lower_norm.contains("/.lmstudio") || lower_norm.contains("/lm-studio") || lower_norm.contains("/lm studio") {
        return BlockExplanation {
            icon: "🧠",
            kind_title: "LM Studio Models & Inference Engines".into(),
            used_by: "LM Studio Desktop AI App".into(),
            purpose: "Holds downloaded local GGUF/MLX Large Language Models, llama.cpp runtime backends, and chat presets.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Relocate heavy model folders to an external drive via LM Studio's Models Directory setting or 'Move & Link'.".into(),
        };
    }

    if lower_norm.contains("com.google.aiedgeeloquent") || lower_name.ends_with(".litertlm") {
        return BlockExplanation {
            icon: "🧠",
            kind_title: "Google AI Edge / LiteRT On-Device LLM Weights".into(),
            used_by: "Google AI Edge / LiteRT Local Inference Runtime".into(),
            purpose: "Stores on-device language/multimodal neural model weights (.litertlm / .tflite) and compiled Metal GPU weight caches (MLDrift) for offline AI inference.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Can be trashed if you no longer use the associated on-device model, or archived to external storage.".into(),
        };
    }

    if lower_norm.contains("/superwhisper/") {
        return BlockExplanation {
            icon: "🎙",
            kind_title: "Superwhisper Local Speech-to-Text AI Model".into(),
            used_by: "Superwhisper Dictation & Transcription App".into(),
            purpose: "Stores local Whisper / Parakeet CoreML & Metal acoustic neural network weights for offline voice-to-text transcription.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Delete unused voice models inside Superwhisper → Settings → Models, or trash models you switched away from.".into(),
        };
    }

    if lower_norm.contains("/zoom.us/asr") {
        return BlockExplanation {
            icon: "🎙",
            kind_title: "Zoom Local Speech Recognition Model".into(),
            used_by: "Zoom Workplace (Live Captions & Transcription)".into(),
            purpose: "On-device automatic speech recognition bundle downloaded by Zoom to generate live meeting captions locally.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to trash if unused; Zoom re-downloads it automatically if local captions are used again.".into(),
        };
    }

    // ------------------------------------------------------------------------
    // 3. Developer Build Artifacts, Toolchains & Version Control
    // ------------------------------------------------------------------------
    if is_dir && lower_name == "node_modules" {
        return BlockExplanation {
            icon: "📦",
            kind_title: "Node.js Installed Dependencies (node_modules)".into(),
            used_by: "Node.js, npm, pnpm, Yarn & Bun Projects".into(),
            purpose: "Contains thousands of third-party JavaScript/TypeScript packages and native addons installed from package.json.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "100% regenerable for inactive projects — trash freely and run 'npm install' / 'pnpm install' whenever you work on the project again.".into(),
        };
    }

    if is_dir && lower_name == "target" && (path.join("CACHEDIR.TAG").exists() || path.parent().is_some_and(|p| p.join("Cargo.toml").exists())) {
        return BlockExplanation {
            icon: "🦀",
            kind_title: "Rust Cargo Compiler Build Output (target/)".into(),
            used_by: "Rust rustc & Cargo Build System".into(),
            purpose: "Holds compiled intermediate crates (.rlib), debug symbols, incremental caches, and final binaries for a Rust project. Often grows to multiple gigabytes.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "100% safe to delete (equivalent to 'cargo clean'); Cargo rebuilds it from source on the next build.".into(),
        };
    }

    if is_dir && matches!(lower_name.as_str(), ".venv" | "venv" | ".conda") {
        return BlockExplanation {
            icon: "🐍",
            kind_title: "Python Virtual Environment".into(),
            used_by: "Python Interpreter, pip, uv & Poetry".into(),
            purpose: "Project-local Python runtime directory containing installed site-packages, compiled C/GPU extensions, and CLI entrypoints.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to trash for dormant projects if you have pyproject.toml or requirements.txt to recreate it.".into(),
        };
    }

    if is_dir && matches!(lower_name.as_str(), ".next" | ".nuxt" | ".svelte-kit" | ".turbo" | ".parcel-cache" | ".angular") {
        return BlockExplanation {
            icon: "⚡",
            kind_title: "Web Framework Bundler & SSR Build Cache".into(),
            used_by: "Next.js / Nuxt / SvelteKit / Turborepo / Vite".into(),
            purpose: "Stores compiled client/server JS bundles, webpack/turbopack AST caches, and optimized image caches to accelerate dev builds.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to trash at any time; rebuilt automatically on the next 'dev' or 'build' run.".into(),
        };
    }

    if is_dir && lower_name == ".git" {
        return BlockExplanation {
            icon: "🌿",
            kind_title: "Git Version Control Repository History (.git)".into(),
            used_by: "Git Source Control".into(),
            purpose: "Stores every commit, branch, tag, stash, and compressed object packfile for this project's entire revision history.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Do NOT delete unless you want to permanently strip all local Git history and unpushed branches (use 'git gc' to compact instead).".into(),
        };
    }

    if lower_norm.contains("/.cargo/registry") || lower_norm.contains("/.cargo/git") {
        return BlockExplanation {
            icon: "🦀",
            kind_title: "Cargo Global Crate Source & Download Cache".into(),
            used_by: "Rust Cargo Package Manager".into(),
            purpose: "Caches downloaded crates.io `.crate` tarballs and extracted Rust library sources shared across all Rust projects.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to clean; Cargo automatically re-fetches any crates required by future builds.".into(),
        };
    }

    if lower_norm.contains("/.rustup/toolchains") {
        return BlockExplanation {
            icon: "🦀",
            kind_title: "Installed Rust Compiler Toolchains (rustup)".into(),
            used_by: "rustup, rustc, cargo & rust-analyzer".into(),
            purpose: "Holds installed Rust compiler versions (stable, nightly, cross-compilation targets, and standard library sources).".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Remove old unused toolchains cleanly via 'rustup toolchain list' and 'rustup toolchain uninstall <name>'.".into(),
        };
    }

    if lower_norm.contains("/library/developer/xcode/deriveddata") {
        return BlockExplanation {
            icon: "🔨",
            kind_title: "Xcode DerivedData Build & Index Cache".into(),
            used_by: "Apple Xcode & Swift Package Manager".into(),
            purpose: "Stores intermediate build outputs, Swift module caches, precompiled headers, and source-code indexing databases for Xcode projects.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "100% safe to Move to Trash when Xcode is closed — Xcode regenerates DerivedData automatically.".into(),
        };
    }

    if lower_norm.contains("/library/developer/xcode/archives") {
        return BlockExplanation {
            icon: "📦",
            kind_title: "Xcode Release App Archives (.xcarchive)".into(),
            used_by: "Xcode Organizer & Crash Symbolication".into(),
            purpose: "Contains packaged release builds and debug symbol tables (dSYMs) created when archiving apps for distribution or App Store upload.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Keep dSYMs for shipped production releases you still symbolicate; archive old builds to an external drive or trash obsolete versions.".into(),
        };
    }

    if lower_norm.contains("/library/developer/coresimulator") {
        return BlockExplanation {
            icon: "📱",
            kind_title: "Apple Simulator Devices & OS Runtimes".into(),
            used_by: "Xcode Simulator (iOS, watchOS, tvOS, visionOS)".into(),
            purpose: "Stores full simulated Apple OS root filesystems and virtual device sandboxes for testing apps.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Run 'xcrun simctl delete unavailable' or prune old runtimes in Xcode → Settings → Components.".into(),
        };
    }

    if lower_norm.contains("/caches/homebrew") {
        return BlockExplanation {
            icon: "🍺",
            kind_title: "Homebrew Downloaded Package & Cask Cache".into(),
            used_by: "Homebrew Package Manager (brew)".into(),
            purpose: "Caches `.bottle.tar.gz` archives and `.dmg`/`.pkg` installers already installed by Homebrew.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "100% safe to delete or clear via 'brew cleanup --prune=all' without affecting installed tools.".into(),
        };
    }

    if lower_norm.starts_with("/opt/homebrew") || lower_norm.starts_with("/usr/local/cellar") {
        return BlockExplanation {
            icon: "🍺",
            kind_title: "Homebrew Installed CLI Tools & Libraries".into(),
            used_by: "Homebrew Formulae & Terminal Applications".into(),
            purpose: "Live installation prefix (`/opt/homebrew/Cellar`) for command-line tools, compilers, runtimes, and shared libraries installed via `brew`.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Uninstall unneeded packages with 'brew uninstall <pkg>' and 'brew autoremove' rather than deleting files directly.".into(),
        };
    }

    if lower_norm.contains("/.npm") || lower_norm.contains("/pnpm/store") || lower_norm.contains("/.bun/install/cache") || lower_norm.contains("/caches/yarn") {
        return BlockExplanation {
            icon: "📦",
            kind_title: "JavaScript Package Manager Download Store".into(),
            used_by: "npm / pnpm / Bun / Yarn".into(),
            purpose: "Global cache of downloaded npm registry tarballs and content-addressed package files used to speed up JS installs.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to clean ('npm cache clean --force' or 'pnpm store prune'); packages re-download as needed.".into(),
        };
    }

    // ------------------------------------------------------------------------
    // 4. Containers, Virtual Machines & Docker
    // ------------------------------------------------------------------------
    if lower_norm.contains("com.docker.docker") || lower_name == "docker.raw" || lower_norm.contains("/.orbstack") {
        return BlockExplanation {
            icon: "🐳",
            kind_title: "Docker / OrbStack Linux VM Virtual Disk".into(),
            used_by: "Docker Desktop / OrbStack Container Engine".into(),
            purpose: "Sparse virtual disk backing the Linux VM that stores all pulled container images, buildkit caches, stopped containers, and Docker volumes.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Reclaim space safely with 'docker system prune -a' rather than deleting Docker.raw directly (which wipes all Docker volumes).".into(),
        };
    }

    // ------------------------------------------------------------------------
    // 5. macOS System, Applications & ~/Library Hierarchy
    // ------------------------------------------------------------------------
    if is_dir && lower_name.ends_with(".app") {
        let app_label = name.trim_end_matches(".app").trim_end_matches(".APP");
        return BlockExplanation {
            icon: "🚀",
            kind_title: format!("macOS Application Bundle ({app_label})"),
            used_by: "macOS LaunchServices & User".into(),
            purpose: "Self-contained macOS application package holding the compiled native binary, embedded frameworks, icons, and resources.".into(),
            advice_kind: if lower_norm.starts_with("/system/") {
                BlockAdviceKind::ProtectedKeep
            } else {
                BlockAdviceKind::ReviewCarefully
            },
            advice_detail: if lower_norm.starts_with("/system/") {
                "Built-in Apple system application protected by macOS System Integrity Protection.".into()
            } else {
                "Move the entire .app bundle to Trash if you no longer use this application (never delete internal Contents/ files individually).".into()
            },
        };
    }

    if lower_norm.starts_with("/system") || lower_norm.starts_with("/library/apple") || matches!(lower_norm.as_str(), "/bin" | "/sbin" | "/usr" | "/private/var/db") {
        return BlockExplanation {
            icon: "🍎",
            kind_title: "Protected macOS Operating System Component".into(),
            used_by: "macOS Kernel, Darwin Userland & System Frameworks".into(),
            purpose: "Core operating system binaries, frameworks, drivers, and system databases required for macOS to boot and run.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Protected by macOS Sealed System Volume / SIP and InodeLens safety guardrails.".into(),
        };
    }

    if lower_norm.contains("/library/keychains") || lower_norm.ends_with("/.ssh") || lower_norm.ends_with("/.gnupg") {
        return BlockExplanation {
            icon: "🔑",
            kind_title: "Cryptographic Keys, Certificates & Credentials".into(),
            used_by: "macOS Keychain, SSH & GPG Security".into(),
            purpose: "Stores encrypted login passwords, TLS/code-signing certificates, SSH private keys, and GPG keyrings.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Critical security credentials — InodeLens blocks deletion to prevent permanent lockout.".into(),
        };
    }

    if lower_norm.contains("/library/mobile documents") {
        return BlockExplanation {
            icon: "☁️",
            kind_title: "iCloud Drive Local Sync Storage".into(),
            used_by: "macOS File Provider / iCloud Drive (bird)".into(),
            purpose: "Local mirror of your iCloud Drive documents and app-synced iCloud containers currently downloaded on this Mac.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Do NOT delete directly here (deletions sync to iCloud!). Instead right-click items in Finder → 'Remove Download' to evict local blocks.".into(),
        };
    }

    if lower_norm.contains("/library/mail") || lower_norm.contains("/library/messages") {
        return BlockExplanation {
            icon: "✉️",
            kind_title: "Apple Mail / iMessage Local Archive & Attachments".into(),
            used_by: "macOS Mail.app / Messages.app".into(),
            purpose: "Stores offline email bodies, search indexes, and downloaded iMessage photos, videos, and file attachments.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Manage large attachments via System Settings → General → Storage → Messages / Mail rather than deleting raw database folders.".into(),
        };
    }

    if lower_norm.contains("/library/containers/") || lower_norm.ends_with("/library/containers") {
        let app_hint = extract_after_segment(&norm, "Containers").map(humanize_bundle_id);
        return BlockExplanation {
            icon: "📦",
            kind_title: match &app_hint {
                Some(app) => format!("Sandboxed App Container ({app})"),
                None => "macOS App Sandbox Containers".into(),
            },
            used_by: app_hint.unwrap_or_else(|| "App Store & Sandboxed macOS Apps".into()),
            purpose: "Isolated virtual home directory (`Data/Library/...`) where a sandboxed macOS app stores all of its databases, caches, and private documents.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Safe to remove only after uninstalling the owning app (Wait/check Data/Library/Caches inside for regenerable cache subtrees).".into(),
        };
    }

    if lower_norm.contains("/library/group containers/") || lower_norm.ends_with("/library/group containers") {
        let grp_hint = extract_after_segment(&norm, "Group Containers").map(humanize_bundle_id);
        return BlockExplanation {
            icon: "📦",
            kind_title: match &grp_hint {
                Some(g) => format!("Shared App Group Container ({g})"),
                None => "macOS Shared App Group Containers".into(),
            },
            used_by: grp_hint.unwrap_or_else(|| "App Suites & System Extensions".into()),
            purpose: "Shared sandbox storage used by related apps from the same developer (e.g. Microsoft Office, Adobe, browser extensions) to share accounts and databases.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Contains live app databases/profiles; remove only if every app in that suite has been uninstalled.".into(),
        };
    }

    if lower_norm.contains("/library/application support") {
        let app_hint = extract_after_segment(&norm, "Application Support").map(humanize_bundle_id);
        return BlockExplanation {
            icon: "🗂",
            kind_title: match &app_hint {
                Some(app) => format!("Application Data & State ({app})"),
                None => "macOS Application Support Data".into(),
            },
            used_by: app_hint.unwrap_or_else(|| "Installed macOS Applications".into()),
            purpose: "Persistent non-cache storage where desktop apps keep local databases, downloaded AI/media assets, extensions, workspaces, and user state.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "If the owning app was uninstalled long ago, leftover folders here are safe to trash; for active apps, check subfolders before deleting.".into(),
        };
    }

    if lower_norm.contains("/library/caches") || lower_norm.contains("/.cache/") || lower_norm.ends_with("/.cache") {
        let cache_owner = extract_after_segment(&norm, "Caches")
            .or_else(|| extract_after_segment(&norm, ".cache"))
            .map(humanize_bundle_id);
        return BlockExplanation {
            icon: "🧹",
            kind_title: match &cache_owner {
                Some(owner) => format!("Application Cache ({owner})"),
                None => "Regenerable Application & Tool Caches".into(),
            },
            used_by: cache_owner.unwrap_or_else(|| "macOS Apps & CLI Tools".into()),
            purpose: "Temporary performance cache (HTTP responses, thumbnails, compiled shaders, downloaded packages) kept to avoid re-fetching or recomputing data.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to Move to Trash while the owning app is closed; automatically recreated on next launch.".into(),
        };
    }

    if lower_norm.contains("/library/logs") || lower_norm.starts_with("/var/log") || lower_norm.contains("diagnosticreports") {
        return BlockExplanation {
            icon: "📋",
            kind_title: "Diagnostic & Application Log Files".into(),
            used_by: "macOS Console, CrashReporter & Background Services".into(),
            purpose: "Text and structured diagnostic logs recording app activity, errors, and crash stack traces for troubleshooting.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to trash old or oversized log archives when you don't need historical crash diagnostics.".into(),
        };
    }

    if lower_name == ".trash" || lower_name == ".trashes" || lower_norm.contains("/.trash/") {
        return BlockExplanation {
            icon: "🗑",
            kind_title: "macOS Trash Bin".into(),
            used_by: "Finder Trash".into(),
            purpose: "Holds deleted files waiting to be permanently erased. Items here still consume 100% of their physical disk blocks until emptied.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Empty Trash in Finder (or permanently delete staged items) to reclaim this disk space immediately.".into(),
        };
    }

    if matches!(lower_name.as_str(), ".spotlight-v100" | ".fseventsd" | ".temporaryitems") {
        return BlockExplanation {
            icon: "🔍",
            kind_title: "macOS Volume Spotlight Index & Event Journal".into(),
            used_by: "macOS Spotlight (mds) & Time Machine FSEvents".into(),
            purpose: "Hidden volume-root metadata enabling instant Spotlight file/content search and tracking filesystem change events on this drive.".into(),
            advice_kind: BlockAdviceKind::ProtectedKeep,
            advice_detail: "Managed by macOS on every mounted volume; use 'mdutil' if you ever need to rebuild Spotlight indexing.".into(),
        };
    }

    // Managed creative library bundles
    if is_dir
        && [
            ".photoslibrary",
            ".fcpbundle",
            ".imovielibrary",
            ".logicx",
            ".musiclibrary",
            ".tvlibrary",
            ".lrdata",
        ]
        .iter()
        .any(|ext| lower_name.ends_with(ext))
    {
        return BlockExplanation {
            icon: "🎞",
            kind_title: "Managed Creative Media Library Bundle".into(),
            used_by: "Apple Photos / Final Cut Pro / Logic Pro / Lightroom".into(),
            purpose: "Database-backed media package storing original photos, video clips, render caches, and non-destructive edit metadata.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Never delete individual files inside the bundle (which corrupts its database); move the whole library bundle to an external SSD or prune render files inside the app.".into(),
        };
    }

    // ------------------------------------------------------------------------
    // 6. Standard User Home Umbrella Folders
    // ------------------------------------------------------------------------
    if is_dir {
        match lower_name.as_str() {
            "downloads" => {
                return BlockExplanation {
                    icon: "📥",
                    kind_title: "User Downloads Folder".into(),
                    used_by: "Web Browsers, AirDrop & Messaging Apps".into(),
                    purpose: "Default landing folder for downloaded installers (.dmg/.pkg/.zip), archives, PDFs, and exported media. Frequently accumulates forgotten gigabytes.".into(),
                    advice_kind: BlockAdviceKind::ReviewCarefully,
                    advice_detail: "Drill inside or check '🕰 Unused & Stale → Installers & Archives' to clear old .dmg/.zip installers safely.".into(),
                };
            }
            "documents" | "desktop" => {
                return BlockExplanation {
                    icon: "🗂",
                    kind_title: format!("User {name} Folder"),
                    used_by: "Personal Files, Projects & macOS Finder".into(),
                    purpose: "Primary user workspace holding personal documents, screenshots, project directories, and exported files.".into(),
                    advice_kind: BlockAdviceKind::ReviewCarefully,
                    advice_detail: "Click to drill into subfolders, or use 'Move…' to archive older large folders to external storage.".into(),
                };
            }
            "movies" | "music" | "pictures" => {
                return BlockExplanation {
                    icon: "🎬",
                    kind_title: format!("User {name} Media Library"),
                    used_by: "Media Players, Editors & Creative Apps".into(),
                    purpose: "Holds high-bitrate video projects, screen recordings, audio/audiobook collections, and photo libraries.".into(),
                    advice_kind: BlockAdviceKind::GoodToRelocate,
                    advice_detail: "Large inactive media libraries can be moved to external storage with 'Move…' or 'Move & Link…'.".into(),
                };
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------------
    // 7. File-Type Intelligence (for individual files)
    // ------------------------------------------------------------------------
    if !is_dir {
        return explain_file_by_extension(&name, &lower_name, path);
    }

    // ------------------------------------------------------------------------
    // 8. Smart Project & Dominant-Content Inspection for Arbitrary Directories
    // ------------------------------------------------------------------------
    if path.join("Cargo.toml").exists() {
        return BlockExplanation {
            icon: "🦀",
            kind_title: "Rust Software Project Directory".into(),
            used_by: "Rust / Cargo Source Repository".into(),
            purpose: "Contains Rust source code (`src/`), manifest (`Cargo.toml`), and potentially a compiled `target/` build directory.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Keep source code; drill inside and trash only its 'target/' subfolder if you want to free build space safely.".into(),
        };
    }
    if path.join("package.json").exists() {
        return BlockExplanation {
            icon: "🟨",
            kind_title: "JavaScript / TypeScript Project Directory".into(),
            used_by: "Node.js / Web / Electron Project".into(),
            purpose: "Application or library source directory managed via `package.json` (often paired with `node_modules` and bundler caches).".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Keep source files; drill inside to remove 'node_modules' or '.next'/'dist' build caches if inactive.".into(),
        };
    }
    if path.join("pyproject.toml").exists() || path.join("requirements.txt").exists() {
        return BlockExplanation {
            icon: "🐍",
            kind_title: "Python Project / Workspace Directory".into(),
            used_by: "Python / uv / pip Project".into(),
            purpose: "Python project workspace containing scripts, notebooks, data files, and optionally a `.venv` virtual environment.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Keep source scripts; `.venv` or `__pycache__` subfolders inside can be cleaned and recreated when needed.".into(),
        };
    }
    if path.join(".git").exists() {
        return BlockExplanation {
            icon: "💻",
            kind_title: "Git-Tracked Project Repository".into(),
            used_by: "Git & Developer Tools".into(),
            purpose: "Version-controlled project folder containing working tree files and a `.git` commit history.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Check 'git status' for uncommitted work before archiving or deleting; dormant repos can be archived to external storage.".into(),
        };
    }

    // Summarize dominant file extension from the live FileTree if available!
    if let Some((tree, nid)) = tree_ctx {
        let top_exts = tree.extension_breakdown(nid, 3);
        let real_exts: Vec<&(String, u64, u32)> = top_exts
            .iter()
            .filter(|(e, _, _)| e.starts_with('.'))
            .collect();
        if let Some((top_ext, top_bytes, _)) = real_exts.first() {
            let folder_bytes = tree.get(nid).size.max(1);
            let share = (*top_bytes as f64 / folder_bytes as f64) * 100.0;
            let ext_desc = describe_extension_short(top_ext.trim_start_matches('.'));
            let list: Vec<String> = real_exts.iter().map(|(e, _, _)| e.clone()).collect();
            return BlockExplanation {
                icon: "📁",
                kind_title: format!("Folder — Primarily {ext_desc} ({top_ext})"),
                used_by: "User / Application Storage".into(),
                purpose: format!(
                    "Directory whose space is {share:.0}% {top_ext} ({ext_desc}) files (top types: {}).",
                    list.join(", ")
                ),
                advice_kind: match SafetyPolicy::system_default().evaluate(path) {
                    SafetyVerdict::Forbidden(_) => BlockAdviceKind::ProtectedKeep,
                    SafetyVerdict::Caution(_) => BlockAdviceKind::ReviewCarefully,
                    SafetyVerdict::Safe => BlockAdviceKind::GoodToRelocate,
                },
                advice_detail: "Left-click to inspect contents, or right-click to Move, Move & Link, or Move to Trash.".into(),
            };
        }
    }

    explain_by_name_fallback(&name, true)
}

fn explain_file_by_extension(name: &str, lower_name: &str, path: &Path) -> BlockExplanation {
    if lower_name.ends_with(".tar.gz")
        || lower_name.ends_with(".tar.xz")
        || lower_name.ends_with(".tar.zst")
        || lower_name.ends_with(".tar.bz2")
    {
        return BlockExplanation {
            icon: "📦",
            kind_title: "Compressed Tarball Archive".into(),
            used_by: "Archive Tools, Backups & Source Releases".into(),
            purpose: "Compressed multi-file Unix archive often created for backups, dataset exports, or downloaded software releases.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to trash if already extracted, or move to external archive storage.".into(),
        };
    }

    let ext = Path::new(lower_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");

    match ext {
        "dmg" | "pkg" | "iso" | "ipsw" => BlockExplanation {
            icon: "💿",
            kind_title: match ext {
                "dmg" => "macOS Disk Image Installer (.dmg)".into(),
                "pkg" => "macOS Installer Package (.pkg)".into(),
                "ipsw" => "Apple Device OS Firmware Image (.ipsw)".into(),
                _ => "Bootable Optical / OS Disk Image (.iso)".into(),
            },
            used_by: "macOS DiskImageMounter / Installer / Finder".into(),
            purpose: "Standalone installation image or firmware bundle. Once an application has been dragged to /Applications or installed, the installer file itself is no longer needed.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Usually safe to Move to Trash once the app/OS is installed, or archive onto an external drive.".into(),
        },

        "zip" | "7z" | "rar" | "gz" | "xz" | "zst" | "tar" => BlockExplanation {
            icon: "📦",
            kind_title: format!("Compressed Archive (.{ext})"),
            used_by: "Archive Utility, Keka, tar & Backup Tools".into(),
            purpose: "Bundled/compressed archive file holding downloaded assets, backups, or exported folders.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "If you already unpacked its contents elsewhere, trashing the duplicate archive reclaims space immediately.".into(),
        },

        "gguf" | "safetensors" | "onnx" | "pt" | "pth" | "ckpt" | "mlx" | "tflite" => BlockExplanation {
            icon: "🧠",
            kind_title: format!("AI / Machine Learning Model Weights (.{ext})"),
            used_by: "llama.cpp, Ollama, LM Studio, PyTorch, MLX & LiteRT".into(),
            purpose: "Serialized neural network weight tensors used for local LLM, speech, vision, or audio inference.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Great candidate to offload to an external drive (using Move or Move & Link on its model folder).".into(),
        },

        "m4b" => BlockExplanation {
            icon: "🎧",
            kind_title: "Chaptered MPEG-4 Audiobook (.m4b)".into(),
            used_by: "Apple Books, Audiobook Players & Audio Book Tools".into(),
            purpose: "AAC/ALAC encoded audiobook container supporting chapter markers, cover art, and playback bookmark positions.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "User media file — keep in your active library or archive completed audiobooks to external storage.".into(),
        },

        "mp3" | "flac" | "wav" | "aiff" | "m4a" | "aac" | "ogg" | "opus" => BlockExplanation {
            icon: "🎵",
            kind_title: format!("Audio / Music / Voice Recording (.{ext})"),
            used_by: "Audio Players, DAWs, Transcription & Audiobook Pipelines".into(),
            purpose: if matches!(ext, "wav" | "aiff" | "flac") {
                "Uncompressed or lossless high-bitrate audio file (frequently large during audio production or TTS/audiobook mastering).".into()
            } else {
                "Compressed digital audio track for music, podcasts, narration, or voice recordings.".into()
            },
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Archive raw intermediate WAV/FLAC masters to external storage once final compressed exports are verified.".into(),
        },

        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "braw" => BlockExplanation {
            icon: "🎬",
            kind_title: format!("Video Recording / Media File (.{ext})"),
            used_by: "QuickTime, Screen Recording, Video Editors & Media Players".into(),
            purpose: "Encoded video stream (screen recordings, camera footage, renders, or movies) — often among the largest single files on disk.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Move finished footage or old screen recordings to an external drive, or trash unneeded takes.".into(),
        },

        "vmdk" | "qcow2" | "vdi" | "raw" | "img" => BlockExplanation {
            icon: "🖥",
            kind_title: format!("Virtual Machine / Raw Disk Image (.{ext})"),
            used_by: "UTM, QEMU, VMware, Parallels, VirtualBox & Docker".into(),
            purpose: "Virtual block device file storing an entire guest operating system's filesystem.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Stop the VM before moving; dormant VMs can be relocated to an external SSD.".into(),
        },

        "sqlite" | "sqlite3" | "db" | "duckdb" | "realm" => BlockExplanation {
            icon: "🗄",
            kind_title: format!("Local Application Database (.{ext})"),
            used_by: "Desktop Apps, Browsers & Local Analytics".into(),
            purpose: "Structured embedded database file storing indexed records, history, metadata, or application state.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Do not delete if owned by an active app (may erase app history/settings); safe only if leftover from an uninstalled app.".into(),
        },

        "parquet" | "arrow" | "feather" | "csv" | "jsonl" | "ndjson" => BlockExplanation {
            icon: "📊",
            kind_title: format!("Tabular Dataset File (.{ext})"),
            used_by: "Python, Pandas, Polars, DuckDB & ML Pipelines".into(),
            purpose: "Structured dataset used for data analysis, corpus curation, or machine-learning training/evaluation.".into(),
            advice_kind: BlockAdviceKind::GoodToRelocate,
            advice_detail: "Large inactive datasets can be moved to external storage or compressed.".into(),
        },

        "log" | "ips" | "crash" | "diag" => BlockExplanation {
            icon: "📋",
            kind_title: format!("Log / Crash Report File (.{ext})"),
            used_by: "Application & OS Diagnostics".into(),
            purpose: "Recorded runtime log output or crash trace.".into(),
            advice_kind: BlockAdviceKind::SafeToClean,
            advice_detail: "Safe to trash once you no longer need the diagnostic history.".into(),
        },

        "dylib" | "so" | "a" | "rlib" | "o" => BlockExplanation {
            icon: "⚙️",
            kind_title: format!("Compiled Native Library / Object File (.{ext})"),
            used_by: "Native Applications, Compilers & Python/Node Native Addons".into(),
            purpose: "Machine-code library loaded by executables or language runtimes (such as GPU kernels in PyTorch/MLX or system frameworks).".into(),
            advice_kind: if path.to_string_lossy().contains("/target/") || path.to_string_lossy().contains("/.cache/") {
                BlockAdviceKind::SafeToClean
            } else {
                BlockAdviceKind::ProtectedKeep
            },
            advice_detail: "Manage through the parent package, virtual environment, or app bundle rather than deleting a single library file in isolation.".into(),
        },

        "pdf" | "epub" | "mobi" | "azw3" => BlockExplanation {
            icon: "📚",
            kind_title: format!("Document / eBook File (.{ext})"),
            used_by: "Preview, Apple Books, eReaders & Audiobook Source Prep".into(),
            purpose: "Formatted publication, book, manual, or research paper.".into(),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "User document — review before deleting or organize onto external storage.".into(),
        },

        _ => explain_by_name_fallback(name, false),
    }
}

fn explain_by_name_fallback(name: &str, is_dir: bool) -> BlockExplanation {
    if is_dir {
        BlockExplanation {
            icon: "📁",
            kind_title: "Directory / Storage Folder".into(),
            used_by: "User or Application Files".into(),
            purpose: format!(
                "Folder \"{name}\" grouping files and subdirectories on this volume."
            ),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Left-click to drill in and see what occupies space inside, or right-click to Move, Move & Link, or Trash.".into(),
        }
    } else {
        let ext = Path::new(name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_else(|| "data".into());
        BlockExplanation {
            icon: "📄",
            kind_title: format!("File ({ext})"),
            used_by: "Local Application or User Data".into(),
            purpose: format!("Individual file \"{name}\" stored in this directory."),
            advice_kind: BlockAdviceKind::ReviewCarefully,
            advice_detail: "Right-click to Reveal in Finder, Move to another drive, or Move to Trash.".into(),
        }
    }
}

fn describe_extension_short(ext: &str) -> &'static str {
    match ext {
        "m4b" => "Audiobook",
        "mp3" | "flac" | "wav" | "m4a" | "aac" | "aiff" | "opus" => "Audio",
        "mp4" | "mov" | "mkv" | "webm" | "avi" => "Video",
        "jpg" | "jpeg" | "png" | "heic" | "webp" | "raw" | "dng" | "cr3" => "Photo / Image",
        "gguf" | "safetensors" | "onnx" | "pt" | "pth" | "litertlm" | "tflite" | "bin" => "AI Model",
        "dmg" | "pkg" | "iso" | "ipsw" | "zip" | "tar" | "gz" | "7z" => "Installer / Archive",
        "rs" | "rlib" | "rmeta" | "d" | "o" => "Rust Code / Build",
        "js" | "ts" | "mjs" | "cjs" | "map" => "JavaScript / TypeScript",
        "py" | "pyc" | "so" | "whl" => "Python Package",
        "sqlite" | "db" | "parquet" => "Database / Dataset",
        "pdf" | "epub" => "Book / Document",
        _ => "Data",
    }
}

enum UvArchiveKind {
    Wheel(String),
    EphemeralVenv,
    Generic,
}

fn inspect_uv_archive_entry(dir: &Path) -> UvArchiveKind {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return UvArchiveKind::Generic;
    };
    let mut saw_pyvenv = false;
    for entry in rd.flatten().take(48) {
        let fname = entry.file_name().to_string_lossy().into_owned();
        if let Some(pkg) = fname.strip_suffix(".dist-info") {
            return UvArchiveKind::Wheel(pkg.to_string());
        }
        if fname == "pyvenv.cfg" {
            saw_pyvenv = true;
        }
    }
    if saw_pyvenv {
        UvArchiveKind::EphemeralVenv
    } else {
        UvArchiveKind::Generic
    }
}

/// Extracts the immediate child folder name right after `marker` (case-insensitive) in a normalized path.
fn extract_after_segment(norm_path: &str, marker: &str) -> Option<String> {
    let parts: Vec<&str> = norm_path.split('/').filter(|s| !s.is_empty()).collect();
    for (idx, seg) in parts.iter().enumerate() {
        if seg.eq_ignore_ascii_case(marker) {
            return parts.get(idx + 1).map(|s| (*s).to_string());
        }
    }
    None
}

/// Converts reverse-DNS macOS bundle/group identifiers (e.g. `com.spotify.client`, `group.com.apple.notes`)
/// into readable app/vendor labels while preserving already-readable folder names.
fn humanize_bundle_id(raw: String) -> String {
    let trimmed = raw
        .strip_prefix("group.")
        .unwrap_or(&raw);
    let segs: Vec<&str> = trimmed.split('.').collect();
    if segs.len() >= 3 && matches!(segs[0].to_ascii_lowercase().as_str(), "com" | "org" | "io" | "net" | "app" | "dev" | "ai") {
        let vendor = capitalize_word(segs[1]);
        let product = segs[2..]
            .iter()
            .map(|s| capitalize_word(s))
            .collect::<Vec<_>>()
            .join(" ");
        if vendor.eq_ignore_ascii_case(&product) {
            format!("{product} ({raw})")
        } else {
            format!("{vendor} {product} ({raw})")
        }
    } else {
        raw
    }
}

fn capitalize_word(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_uv_cache_and_developer_and_macos_blocks() {
        let uv = compute_path_explanation(
            Path::new("/Users/shaun/.cache/uv/archive-v0"),
            true,
            None,
        );
        assert!(uv.kind_title.contains("uv"));
        assert_eq!(uv.advice_kind, BlockAdviceKind::SafeToClean);

        let ollama = compute_path_explanation(
            Path::new("/Users/shaun/.ollama/models"),
            true,
            None,
        );
        assert!(ollama.kind_title.contains("Ollama"));
        assert_eq!(ollama.advice_kind, BlockAdviceKind::GoodToRelocate);

        let icloud = compute_path_explanation(
            Path::new("/Users/shaun/Library/Mobile Documents/com~apple~CloudDocs"),
            true,
            None,
        );
        assert!(icloud.kind_title.contains("iCloud"));
        assert_eq!(icloud.advice_kind, BlockAdviceKind::ProtectedKeep);

        let m4b = compute_path_explanation(
            Path::new("/Volumes/AI Tools/Audio Book Tools/Dune.m4b"),
            false,
            None,
        );
        assert!(m4b.kind_title.contains("Audiobook"));
    }
}
