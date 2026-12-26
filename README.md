# InodeLens

Fast, whole-filesystem storage analyzer and manager for macOS & CLI, written in native Rust (`eframe`/`egui`).

**Zero network calls · Zero ads and Zero profiling**

![InodeLens Sunburst Explorer & Smart Block Explainer Tooltip](docs/screenshots/02-sunburst-block-tooltip.png)

---

## Visual Tour: Usage, Options & Configurations

### 1. Storage Launchpad & Multi-Volume Overview
Scan your **entire filesystem across all mounted drives simultaneously** (`Macintosh HD` + external NVMe SSDs + SMB/NAS shares) without double-counting APFS `/System/Volumes/Data` firmlinks, or launch targeted scans of individual volumes, custom folders, or quick macOS hot-spots (`~`, `Downloads`, `Library/Caches`, `Developer`, `/Applications`).

![Storage Launchpad & Mounted Volumes](docs/screenshots/01-launchpad-volumes.png)

---

### 2. Interactive Sunburst Chart, File-Type Breakdown & Smart Block Explainer Tooltips
Explore storage radially with smooth animated zoom transitions:
- **Chart Controls**: Toggle between **◎ Sunburst** and **▦ Treemap**, adjust visible concentric **Rings (`3–7`)**, navigate via top breadcrumbs or `Backspace`, and switch **☾ Dark / ☀ Light** themes.
- **File-Type Inspector**: Expand **`▾ File Types`** in the right-hand directory card to rank dominant file extensions (`.gguf`, `.safetensors`, `.mov`, `.m4b`, `.dmg`, etc.) by total bytes and file count inside the focused folder.
- **Smart Block Explainer Hover Card**: Hovering any slice, tile, or row explains **what the block is**, **which app or OS subsystem owns it**, **what it does**, and **color-coded cleanup or relocation advice**.

![Sunburst Explorer with File Types & Smart Block Tooltip](docs/screenshots/02-sunburst-block-tooltip.png)

---

### 3. Squarified Treemap, APFS Hidden Space & Right-Click Storage Actions
Switch to **▦ Treemap** (`Depth: 1–3`) to view nested directory blocks alongside proportional **Free Space** and **Hidden & System Space** (`APFS VM`, `Preboot`, `Recovery`, `Update`, and local snapshots). Right-click (or click `⋯`) on any block to open the storage action menu:
- `Open / Zoom Into Folder` · `+ Stage in Action Queue`
- `Move / Relocate To…` · `Move & Leave Symlink Here…`
- `Move to Trash` · `Delete Permanently…` *(guarded by OS safety rules)*
- `Find Duplicates Inside` · `Reveal in Finder` · `Open in Terminal`

![Squarified Treemap & Right-Click Context Menu](docs/screenshots/03-treemap-context-menu.png)

---

### 4. Global Search & Top Largest Files / Folders (`⌘F`)
Instantly filter millions of scanned nodes across all drives:
- **Options**: Substring filter by filename, folder, or extension (e.g. `.gguf`, `.m4b`, `.dmg`, `target`), **Scope** (`Files Only`, `Folders Only`, `Both`), and **Min Size** (`Any`, `10 MB+`, `50 MB+`, `250 MB+`, `1 GB+`), with one-click **`Chart ↗`**, **`+ Stage`**, **`Move & Link…`**, **`Move…`**, and **`Finder`** actions.

![Global Search & Largest Items](docs/screenshots/08-search-and-largest.png)

---

### 5. Unused Files & Dormant Folders Discovery (`⌘U`)
Pinpoint forgotten multi-gigabyte hogs without getting flooded by thousands of internal sub-files:
- **5-Segment Storage Age Breakdown Bar**: Visualizes active (`< 30d`) vs. aging (`1–3 mo`, `3–6 mo`, `6–12 mo`, `1+ yr Dormant`) capacity; click any age pill to jump directly to that threshold.
- **Configuration Options**:
  - **Unused For**: `30d+` · `90d+ (3m)` · `180d+ (6m)` · `1 yr+` · `2 yr+`
  - **Min Size**: `25 MB+` · `100 MB+` · `250 MB+` · `1 GB+` · `5 GB+`
  - **Sort Order**: `Smart Impact (Size × Age)` · `Largest Size First` · `Oldest Unused First`
  - **Category Views**: `All Unused (Consolidated)` · `Dormant Folders & Projects` · `Individual Large Files` · `Installers & Archives` · `Unused Apps (.app)` · `Media, Models & VMs`

![Unused & Stale Discovery Workspace](docs/screenshots/04-unused-and-stale.png)

---

### 6. Smart Reclaimable Bloat & Persistent Staged Action Queue Dock
Automatically detects regenerable **Dev & Build Artifacts** (`target/`, `node_modules/`, `.next/`, Xcode `DerivedData`, `Archives`, `CoreSimulator`), **AI Models & Heavy Stores** (`.ollama`, `huggingface`, `.lmstudio`), **App & Package Caches** (`~/.cache/uv`, `Homebrew`), and **Logs & Trash**. Stage items from any tab into the persistent bottom **Action Queue Dock** to batch-process moves, symlinks, or cleanup in one transaction.

![Reclaimable Bloat & Bottom Staged Action Queue](docs/screenshots/05-reclaimable-bloat-queue.png)

---

### 7. Move / Relocate & Leave Symlink Configuration Modal
Offload heavy directories across drives safely:
- **Destination & Quick Drives**: Pick any path or click a mounted external volume pill showing real-time free capacity.
- **Pre-Flight Free-Space Verification**: Confirms the target volume has enough free space before moving a single byte.
- **Symlink Mode**: Toggle **`✓ 🔗 Leave symlink at original path`** so tools like Ollama, Hugging Face, Xcode, or media apps keep finding files at their original path transparently.
- **Conflict Resolution Policy**: Choose **`Auto-Rename on Conflict`**, **`Skip Existing`**, or **`Overwrite Existing`**.

![Move & Leave Symlink Configuration Modal](docs/screenshots/06-move-and-symlink-config.png)

---

### 8. Exact 3-Stage Duplicate File Finder
Compare multiple folders or drives byte-for-byte (`exact size` → `64 KiB head+tail xxh3_64` → `full-file streaming xxh3_128`):
- **Options**: Add/remove multiple target folders, choose **Min File Size** (`1 MB+`, `5 MB+`, `25 MB+`, `100 MB+`), and apply one-click **Auto-Select** rules (`Keep Newest`, `Keep Oldest`, `Keep Shortest Path`, `Unselect All`).
- **Safety Badges**: Automatically locks copies inside managed macOS bundles (`LOCKED LIBRARY` for `.fcpbundle`, `.photoslibrary`, `.logicx`, `.app`) and flags **`APFS CLONE (0 B gain)`** copies that share physical blocks so you never delete files for zero disk savings.

![Exact 3-Stage Duplicate Finder](docs/screenshots/07-exact-duplicates.png)

---

### 9. Embedded Formal Proofs, AWS Kani Rust Harnesses & Live Invariant Audit (`◈ Proofs`)
Inspect all **34 machine-checked proofs & Rust MIR verification harnesses** and their exact `.lean` / `#[kani::proof]` specifications directly inside the app:
- **3-Tier Codebase Verification**: Combines **28 Lean 4 kernel theorems** (`proofs/InodeLensProofs/*.lean`), **5 AWS Kani bit-exact Rust MIR symbolic model-checking harnesses** (`src/kani_proofs.rs`), and **1,280 `proptest` fuzzing cases + a 447-query Differential Rust ↔ Lean 4 Oracle** (`proofs/Oracle.lean` + `tests/differential_lean_oracle.rs`).
- **Live Invariant Audit (`6/6 PASS`) & On-Demand Lean 4 Kernel Runner (`⚙ Verify with Lean 4 Kernel (lake)`)**: Runs sub-millisecond executable invariant checks or invokes your local Lean 4 kernel (`lake build`) directly from the UI.
- **Contextual Modal Badges**: Every **Move / Relocate** and **Trash / Permanent Delete** dialog cites the exact Lean 4 theorems guarding that operation.

![Embedded Lean 4 Formal Verification Suite](docs/screenshots/09-lean4-formal-proofs.png)

---

## Use Cases & Real-World Workflows

### 1. Offloading Local AI & LLM Weights Without Breaking Apps (`Move & Link`)
- **Problem**: Local AI tools (`~/.ollama/models`, `~/.cache/huggingface`, `~/.lmstudio`, Superwhisper, LiteRT/MLX/GGUF weights) quickly fill internal MacBook SSDs with 50–250+ GB of model blobs, and many apps expect their default `~/` paths.
- **Workflow**: Open **✦ Reclaimable & Bloat** (or right-click the model store in the Sunburst/Treemap) and choose **Move & Symlink…** targeting an external SSD or `/Volumes/*` share. `InodeLens` performs a verified streaming transfer, places a symlink at the original path, and updates both drives' free-space meters immediately—Ollama, Python/Transformers, and desktop AI tools continue running with zero config changes.

### 2. Reclaiming Tens of Gigabytes of Developer & Toolchain Bloat
- **Problem**: Building across Rust, Node/TypeScript, Swift/Xcode, and Python leaves behind massive regenerable directories (`target/`, `node_modules/`, `.venv/`, `.next/`, Xcode `DerivedData`, `CoreSimulator` runtimes, Homebrew bottle caches, and `~/.cache/uv/archive-v0` unpacked wheels).
- **Workflow**: Switch to **✦ Reclaimable & Bloat** to view all build artifacts and package caches totaled by category. Hover any entry (for example an individual hash folder inside `~/.cache/uv/archive-v0`) to see the exact unpacked wheel (`torch`, `jaxlib`, `mlx_metal`) and APFS clone advice, then click **Stage All Auto-Safe Build & Cache Items** → **Move to Trash**.

### 3. Finding Forgotten Space Hogs & Dormant Projects (`◷ Unused & Stale`, `⌘U`)
- **Problem**: Old `.dmg`/`.pkg`/`.iso` installers in `~/Downloads`, year-old project folders, unlaunched `.app` bundles, and stale VM images quietly consume gigabytes, while naive modification-date searches list thousands of internal sub-files or misflag apps you still launch regularly.
- **Workflow**: Open **◷ Unused & Stale** to inspect the 5-bucket **Storage Age Breakdown Bar** (`< 30d Active` through `1+ yr Dormant`). Because `InodeLens` checks both recursive subtree `mtime` and macOS LaunchServices `com.apple.lastuseddate#PS` / `.app` added dates—and consolidates wholly untouched folders into single rows ranked by **Smart Impact (`Size × Age`)**—you can archive old projects to an external drive or trash forgotten installers in seconds.

### 4. Decoding macOS "System Data" & Cryptic `~/Library` Containers
- **Problem**: macOS Storage settings often lump 60–150+ GB into an opaque *"System Data"* bar, and `~/Library/Containers`, `Group Containers`, and `Application Support` use cryptic reverse-DNS folder names (`com.docker.docker`, `com.google.AIEdgeEloquent`, etc.).
- **Workflow**: Hover over any block in the **◎ Chart Explorer** (Sunburst or Treemap). `InodeLens` breaks out APFS container sibling volumes (`VM` swap, `Preboot`, `Recovery`, `Update`, and local snapshot/protected space) and translates reverse-DNS bundle IDs into readable vendor/app descriptions with color-coded safety guidance (`Safe to Clean`, `Good Candidate for Move / Symlink`, `Review First`, or `Protected — Keep`).

### 5. Unified Multi-Drive Creative, Audio/Audiobook & NAS Storage Management
- **Problem**: Video editors, audio/audiobook creators (`.m4b`, `.wav`, `.flac`, `.fcpbundle`, `.logicx`), and homelab users working across an internal boot SSD plus multi-terabyte Thunderbolt drives or 20+ TB SMB shares need a single map across all storage without triggering iCloud/Dropbox cloud downloads.
- **Workflow**: Click **Scan Whole File System** on the launchpad to map `Macintosh HD` and every mounted `/Volumes/*` drive side-by-side, skipping `SF_DATALESS` cloud-only placeholders automatically and moving completed raw masters or archives directly onto high-capacity external volumes.

### 6. Deduplicating Backups & Media Across Folders Without APFS Clone Traps
- **Problem**: Renamed copies of videos, audio masters, datasets, and archives accumulate across folders and external drives, while deleting an APFS copy-on-write clone on the same volume actually frees `0 B` (and deleting inside `.photoslibrary` or `.fcpbundle` corrupts app databases).
- **Workflow**: Run **❖ Duplicates** across one or more folders/drives. Every match is verified byte-for-byte via 3-stage `xxh3_128` hashing, APFS clones sharing physical blocks are badged as `0 B` savings, and files inside managed creative libraries are locked automatically so only safe external duplicates are selected for removal.

### 7. Air-Gapped, Privacy-First & Terminal / Automation Workflows
- **Problem**: Many storage utilities embed ad networks, scan folder names to build user interest profiles, or require GUI interaction for simple audits.
- **Workflow**: `InodeLens` compiles with **zero HTTP/network dependencies and zero credentials/API keys**, and ships a full companion CLI (`inodelens`) for terminal audits, scripts, and SSH sessions.

---

## Quick Use-Case → Command / Tab Cheat Sheet

| Goal | GUI Workspace | CLI Equivalent |
| :--- | :--- | :--- |
| Map internal SSD + all external drives at once | Launchpad → **Scan Whole File System** | `inodelens scan --all --top 25` |
| Offload `.ollama` or `huggingface` to external SSD | Right-click / Reclaim → **Move & Link…** | `inodelens move ~/.ollama --to "/Volumes/SSD/AI" --symlink` |
| Find large files & projects untouched for 6+ months | **◷ Unused & Stale** (`⌘U`) | `inodelens unused --all --days 180 --min-mb 100` |
| Clear old installers in `~/Downloads` (30+ days) | **◷ Unused & Stale** → *Installers & Archives* | `inodelens unused ~/Downloads --days 30 --min-mb 25 --files-only` |
| Purge Rust `target/`, `node_modules/`, Xcode caches | **✦ Reclaimable & Bloat** | `inodelens reclaim --all` |
| Hunt down `.gguf`, `.m4b`, `.mov`, or `.dmg` files | **🔎 Search** (`⌘F`) | `inodelens scan ~ --top 50` |
| Deduplicate files across drives safely | **❖ Duplicates** | `inodelens dupes ~/Downloads "/Volumes/Backup"` |
| Audit embedded Lean 4 theorems & run kernel check | **◈ Proofs** | `inodelens proofs --verify` |

---

## Formal Verification (Lean 4 + AWS Kani + Differential Oracle) & Why It Matters

`InodeLens` closes the specification-to-implementation gap using a **3-Tier Formal & Codebase Verification Architecture** (**34 proofs & verification harnesses**, **zero `sorry`s**, **zero custom `axiom`s**) executed automatically in GitHub Actions CI on every push and embedded directly inside the app (`src/proofs.rs`):

| Tier | Verification Engine | What It Proves Over the Codebase |
| :--- | :--- | :--- |
| **1. Mathematical Specification Proofs** | **Lean 4 Kernel** ([`proofs/InodeLensProofs/*.lean`](proofs/README.md), `v4.16.0`) | **28 universal theorems** proving path-prefix partial orders, upward/downward `Forbidden` ancestor closure, cycle-free moves, cross-volume `Move` & `Move & Symlink` byte/free-space conservation, single-attribution APFS clone/hardlink sizing, zero data-loss duplicate retention, and top-down dormant subtree pruning soundness. |
| **2. Direct Rust MIR Model Checking** | **AWS Kani Verifier** ([`src/kani_proofs.rs`](src/kani_proofs.rs), `#[kani::proof]`) | **5 bit-exact CBMC/Kissat symbolic harnesses** compiled directly from production Rust MIR—proving `parse_getattrlistbulk_buffer` panic/overflow-free across arbitrary symbolic byte buffers, `FileTree::propagate_delta` overflow-free across all `(u64, u32, i64, i64)`, and `apply_relocation` / `apply_strategy` / `normalize_path_str` bit-exact invariants. |
| **3. Spec ↔ Code Equivalence Lock** | **Differential Lean 4 Oracle + `proptest`** ([`proofs/Oracle.lean`](proofs/Oracle.lean), [`tests/differential_lean_oracle.rs`](tests/differential_lean_oracle.rs)) | **1,280 randomized `proptest` fuzz cases** + **447 batch differential queries** piped through the live Lean 4 kernel (`Oracle.lean`), asserting 1-for-1 behavioral equality between `src/{safety,model,dupes,unused}.rs` and the Lean 4 theorems on every test run. |

### Advantages of Lean 4 Proofing in a Storage Manager

Most disk utilities only draw charts—a **storage manager** actually moves, links, and deletes gigabytes of real files. Normal software tests only check a handful of example folders; **Lean 4 mathematically proves the safety rules hold for *every* possible file, folder depth, and drive setup**:

1. **You Can't Delete Critical System Files—Even Indirectly**
   - Basic blocklists stop you from deleting `/System` or `~/.ssh` directly, but bugs can slip through if you select a *parent* folder sitting above a protected folder, or try to move a folder inside itself (causing an infinite copy loop). Our proofs guarantee that protected folders—and every parent folder above them, plus `/` and mounted `/Volumes/*` drives—are always blocked, and moving a folder into itself is impossible. ([`Safety.lean`](proofs/InodeLensProofs/Safety.lean))

2. **Disk Sizes & Free-Space Numbers Always Add Up**
   - Storage apps often show wrong numbers when files share disk space (macOS APFS clones and hardlinks), change size mid-scan, or move to another drive without rescanning. Our proofs guarantee shared files are counted only once, counters never glitch into negative or inflated sizes, and moving folders across drives (with or without leaving a symlink) updates used and free space accurately on both drives. ([`TreeAccounting.lean`](proofs/InodeLensProofs/TreeAccounting.lean))

3. **Duplicate Cleanup Never Deletes Your Last Copy**
   - A bug in duplicate auto-selection could accidentally mark *every* copy of an important file for deletion, corrupt macOS app libraries (`.photoslibrary`, `.fcpbundle`, `.logicx`, `.app`), or delete APFS clones that free `0 B` on disk. Our proofs guarantee at least one copy in every duplicate group is always kept safe, files inside app libraries stay locked, and zero-savings clones are skipped. ([`Deduplication.lean`](proofs/InodeLensProofs/Deduplication.lean))

4. **Unused Space Totals Are Never Double-Counted**
   - If a cleanup tool lists both an old project folder *and* the files inside it, it exaggerates how much space you will actually get back. Our proofs guarantee that when a folder is marked unused, every file inside it truly hasn't been touched, parent and child folders are never counted twice, and the 5-part Storage Age bar accounts for 100% of your files. ([`UnusedConsolidation.lean`](proofs/InodeLensProofs/UnusedConsolidation.lean))

5. **Checked Automatically on Every Update—and Built Into the App**
   - Every code change is automatically checked on GitHub by Lean 4, AWS Kani, and 1,700+ randomized tests—with zero unproven shortcuts allowed. You can also browse and re-verify all 34 proofs directly inside the **`◈ Proofs`** tab or from the terminal:

```bash
./bin/inodelens proofs                    # List all 34 theorems/harnesses + run live invariant audit
./bin/inodelens proofs --verify           # Run local Lean 4 kernel (lake build) on embedded .lean sources
./bin/inodelens proofs --source kani      # Print embedded Lean 4 or Kani proof source (safety|tree|dupes|unused|kani)
cargo test                                # Run unit tests + 1,280 proptest cases + 447-query Lean 4 differential oracle
./verify-proofs.sh                        # Standalone repository Lean 4 verification script
```

---

## Build & Package (macOS)

```bash
chmod +x build-app.sh build-dmg.sh
./build-app.sh   # Produces InodeLens.app and bin/inodelens
./build-dmg.sh   # Produces InodeLens.dmg
```

> **macOS Full Disk Access Tip**: To inspect TCC-protected folders across the entire boot disk (such as `~/Library/Mail`, `~/Library/Messages`, or other users' directories), grant `InodeLens.app` **Full Disk Access** in **System Settings → Privacy & Security → Full Disk Access**.

## CLI Reference

```bash
./bin/inodelens                                           # Launch interactive desktop GUI
./bin/inodelens gui --all                                 # Launch GUI and immediately scan all volumes
./bin/inodelens volumes                                   # List mounted volumes & free/used space
./bin/inodelens scan --all --top 25                       # Scan all volumes & print top 25 dirs/files
./bin/inodelens unused ~ --days 180 --min-mb 100          # Discover unused files & dormant folders/apps
./bin/inodelens reclaim --all                             # List dev build bloat, caches & AI model stores
./bin/inodelens dupes ~/Downloads                         # Find exact 3-stage xxh3 duplicate files
./bin/inodelens move ~/.ollama --to "/Volumes/AI Tools/Models" --symlink
./bin/inodelens trash ~/Downloads/old-installer.dmg
./bin/inodelens proofs --verify                           # Verify embedded Lean 4 theorems via Lake
./bin/inodelens screenshots docs/screenshots              # Render documentation screenshots
```
