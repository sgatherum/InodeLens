//! Full Command-Line Interface for `inodelens`:
//! - `inodelens` or `inodelens gui [path|--all]` -> Launch native desktop app
//! - `inodelens volumes` -> List all mounted storage volumes
//! - `inodelens scan [path|--all] [--top N]` -> Scan whole filesystem or path & report largest folders/files
//! - `inodelens unused [path|--all] [--days N] [--min-mb N] [--files-only] [--sort impact|size|age] [--top N]`
//! - `inodelens reclaim [path|--all]` -> Identify Dev Build Artifacts, AI Model Stores, Caches, Logs & Trash
//! - `inodelens dupes <path...> [--min-mb N]` -> Exact 3-stage duplicate file detection
//! - `inodelens move <src...> --to <dest_dir> [--symlink] [--conflict rename|skip|overwrite]` -> Relocate storage
//! - `inodelens trash <path...>` -> Move items to macOS Trash with safety checks
//! - `inodelens delete <path...> --yes` -> Permanently delete items with safety guardrails
//! - `inodelens proofs [--source safety|tree|dupes|unused | --verify]` -> Inspect embedded Lean 4 theorems & run live invariant / kernel verification

use crate::actions::{self, ConflictPolicy, StorageOperation};
use crate::dupes::{DupeScanOptions, DuplicateScanHandle};
use crate::model::{format_bytes, format_count, format_date_ymd, NodeKind, NO_NODE};
use crate::platform;
use crate::proofs::{self, ProofDomain};
use crate::reclaim::{self, ReclaimCategory};
use crate::scanner::{self, ScanTarget};
use crate::unused::{self, UnusedFilter, UnusedQuery, UnusedSort};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

pub enum CliDispatch {
    LaunchGui(Option<ScanTarget>),
    CaptureScreenshots(PathBuf),
    ExitCode(i32),
}

pub fn parse_and_dispatch(args: Vec<String>) -> CliDispatch {
    if args.is_empty() {
        return CliDispatch::LaunchGui(None);
    }

    // Ignore macOS LaunchServices `-psn_0_...` argument when launched via `.app` bundle
    if args[0].starts_with("-psn_") {
        return CliDispatch::LaunchGui(None);
    }

    match args[0].as_str() {
        "-h" | "--help" | "help" => {
            print_help();
            CliDispatch::ExitCode(0)
        }
        "-V" | "--version" | "version" => {
            println!("inodelens {}", env!("CARGO_PKG_VERSION"));
            CliDispatch::ExitCode(0)
        }
        "gui" => {
            let target = resolve_optional_target(&args[1..]);
            CliDispatch::LaunchGui(target)
        }
        "screenshots" | "--capture-screenshots" => {
            let out_dir = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("docs/screenshots"));
            CliDispatch::CaptureScreenshots(out_dir)
        }
        "volumes" | "disks" => CliDispatch::ExitCode(cmd_volumes()),
        "scan" => CliDispatch::ExitCode(cmd_scan(&args[1..])),
        "unused" | "stale" | "dormant" => CliDispatch::ExitCode(cmd_unused(&args[1..])),
        "reclaim" | "bloat" => CliDispatch::ExitCode(cmd_reclaim(&args[1..])),
        "dupes" | "duplicates" => CliDispatch::ExitCode(cmd_dupes(&args[1..])),
        "move" | "mv" => CliDispatch::ExitCode(cmd_move(&args[1..])),
        "trash" => CliDispatch::ExitCode(cmd_trash(&args[1..])),
        "delete" | "rm" => CliDispatch::ExitCode(cmd_delete(&args[1..])),
        "proofs" | "lean" | "verify-proofs" => CliDispatch::ExitCode(cmd_proofs(&args[1..])),
        other => {
            let candidate = PathBuf::from(other);
            if candidate.exists() {
                CliDispatch::LaunchGui(Some(ScanTarget::Folder(candidate)))
            } else {
                eprintln!("Unknown subcommand or path: '{other}'\n");
                print_help();
                CliDispatch::ExitCode(2)
            }
        }
    }
}

fn print_help() {
    println!(
        "\
InodeLens {ver} — Fast whole-filesystem storage analyzer & manager in Rust

USAGE:
  inodelens                                    Launch the interactive Sunburst/Treemap desktop GUI
  inodelens gui [--all | <path>]               Launch GUI and immediately scan whole system or <path>
  inodelens volumes                            List all mounted volumes and capacity breakdown
  inodelens scan [--all | <path>] [--top N]    Scan storage and list top N largest directories & files
  inodelens unused [--all | <path>] [--days N] [--min-mb N] [--files-only] [--sort impact|size|age] [--top N]
                                                Discover large unused files & dormant folders/projects/apps
  inodelens reclaim [--all | <path>]           Find dev build bloat, caches, logs & AI model stores
  inodelens dupes <path...> [--min-mb N]       Run exact 3-stage xxh3 duplicate detection
  inodelens move <src...> --to <dir> [--symlink] [--conflict rename|skip|overwrite]
                                                Relocate files/folders (optionally leaving a symlink)
  inodelens trash <path...>                    Safely move items to the OS Trash
  inodelens delete <path...> --yes             Permanently delete items (protected by OS safety rules)
  inodelens proofs [--source safety|tree|dupes|unused | --verify]
                                                Inspect embedded Lean 4 theorems or run live kernel verification
",
        ver = env!("CARGO_PKG_VERSION")
    );
}

fn resolve_optional_target(rest: &[String]) -> Option<ScanTarget> {
    for arg in rest {
        if arg == "--all" || arg == "-a" {
            let vols = platform::discover_volumes();
            return Some(ScanTarget::WholeSystem(vols));
        } else if !arg.starts_with('-') {
            return Some(ScanTarget::Folder(PathBuf::from(arg)));
        }
    }
    None
}

fn resolve_cli_scan_target(rest: &[String]) -> ScanTarget {
    if let Some(t) = resolve_optional_target(rest) {
        return t;
    }
    let vols = platform::discover_volumes();
    ScanTarget::WholeSystem(vols)
}

fn cmd_volumes() -> i32 {
    let vols = platform::discover_volumes();
    println!(
        "{:<24} {:<8} {:>12} {:>12} {:>12} {:>7}  MOUNT",
        "VOLUME", "FS", "USED", "FREE", "TOTAL", "USE%"
    );
    println!("{}", "-".repeat(94));
    for v in &vols {
        println!(
            "{:<24} {:<8} {:>12} {:>12} {:>12} {:>6.1}%  {}",
            v.name,
            v.fs_type,
            format_bytes(v.used_bytes()),
            format_bytes(v.available_bytes),
            format_bytes(v.total_bytes),
            v.used_fraction() * 100.0,
            v.mount_point.display()
        );
    }
    0
}

fn cmd_scan(args: &[String]) -> i32 {
    let mut top_n: usize = 20;
    let mut filtered_args = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--top" && i + 1 < args.len() {
            top_n = args[i + 1].parse().unwrap_or(20);
            i += 2;
        } else {
            filtered_args.push(args[i].clone());
            i += 1;
        }
    }

    let target = resolve_cli_scan_target(&filtered_args);
    println!("Scanning {}…", target.title());
    let started = Instant::now();
    let (tree, progress) = scanner::run_scan_blocking(target);
    let secs = started.elapsed().as_secs_f32();

    let files = progress.files_scanned.load(Ordering::Relaxed);
    let dirs = progress.dirs_scanned.load(Ordering::Relaxed);
    let root_bytes = tree.get(tree.root).size;
    println!(
        "Completed in {secs:.2}s — {} across {} files and {} directories.\n",
        format_bytes(root_bytes),
        format_count(files),
        format_count(dirs)
    );

    if tree.get(tree.root).kind == NodeKind::SystemRoot {
        println!("MOUNTED VOLUMES IN UNIFIED TREE:");
        for vid in tree.sorted_children(tree.root) {
            let vn = tree.get(vid);
            let free = tree.free_space_at(vid);
            println!(
                "  {:<36} {:>12} used   {:>12} free",
                vn.name,
                format_bytes(vn.size),
                format_bytes(free)
            );
        }
        println!();
    }

    println!("TOP {top_n} LARGEST DIRECTORIES:");
    for nid in tree.search("", false, true, 1024 * 1024, top_n) {
        if let Some(p) = tree.node_path(nid) {
            println!("  {:>12}  {}", format_bytes(tree.get(nid).size), p.display());
        }
    }

    println!("\nTOP {top_n} LARGEST INDIVIDUAL FILES:");
    for nid in tree.search("", true, false, 1024 * 1024, top_n) {
        if let Some(p) = tree.node_path(nid) {
            println!("  {:>12}  {}", format_bytes(tree.get(nid).size), p.display());
        }
    }
    0
}

fn cmd_unused(args: &[String]) -> i32 {
    let mut min_days: u32 = 180;
    let mut min_mb: u64 = 100;
    let mut top_n: usize = 35;
    let mut files_only = false;
    let mut sort = UnusedSort::SmartImpact;
    let mut target_args: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--days" | "-d" if i + 1 < args.len() => {
                min_days = args[i + 1].parse().unwrap_or(180);
                i += 2;
            }
            "--min-mb" | "-m" if i + 1 < args.len() => {
                min_mb = args[i + 1].parse().unwrap_or(100);
                i += 2;
            }
            "--top" | "-n" if i + 1 < args.len() => {
                top_n = args[i + 1].parse().unwrap_or(35);
                i += 2;
            }
            "--sort" | "-s" if i + 1 < args.len() => {
                sort = match args[i + 1].as_str() {
                    "size" | "largest" => UnusedSort::LargestFirst,
                    "age" | "oldest" => UnusedSort::OldestFirst,
                    _ => UnusedSort::SmartImpact,
                };
                i += 2;
            }
            "--files-only" => {
                files_only = true;
                i += 1;
            }
            other => {
                target_args.push(other.to_string());
                i += 1;
            }
        }
    }

    let target = resolve_cli_scan_target(&target_args);
    println!(
        "Scanning {} for items unused >= {} days (min {} MB)…",
        target.title(),
        min_days,
        min_mb
    );
    let started = Instant::now();
    let (tree, _) = scanner::run_scan_blocking(target);
    let report = unused::discover_unused(
        &tree,
        UnusedQuery {
            min_age_days: min_days,
            min_size_bytes: min_mb * 1_000_000,
            filter: if files_only {
                UnusedFilter::FilesOnly
            } else {
                UnusedFilter::AllConsolidated
            },
            sort,
            limit: top_n,
        },
    );
    let secs = started.elapsed().as_secs_f32();

    let dist = &report.age_distribution;
    let dist_tot = dist.total().max(1);
    println!("\nSTORAGE AGE BREAKDOWN (scanned in {secs:.2}s):");
    for (bucket, bytes) in [
        ("< 30 days (Active)", dist.active_under_30d),
        ("30 – 90 days      ", dist.days_30_to_90),
        ("90 – 180 days     ", dist.days_90_to_180),
        ("180 – 365 days    ", dist.days_180_to_365),
        ("365+ days (1+ yr) ", dist.over_365d),
    ] {
        println!(
            "  {}   {:>12}   ({:>5.1}%)",
            bucket,
            format_bytes(bytes),
            (bytes as f64 / dist_tot as f64) * 100.0
        );
    }

    println!(
        "\nDISCOVERED {} ACROSS {} UNUSED ITEMS (showing top {} by {}):",
        format_bytes(report.total_matching_bytes),
        format_count(report.total_matching_count as u64),
        report.entries.len(),
        sort.label()
    );
    println!(
        "  {:>11}  {:>9}  {:<10}  {:<24}  PATH",
        "SIZE", "UNUSED", "LAST USED", "CATEGORY"
    );
    println!("  {}", "-".repeat(96));
    for e in &report.entries {
        println!(
            "  {:>11}  {:>7}d   {:<10}  {:<24}  {}",
            format_bytes(e.size),
            e.age_days,
            format_date_ymd(e.last_used_ts),
            e.category.label(),
            e.path.display()
        );
    }
    0
}

fn cmd_reclaim(args: &[String]) -> i32 {
    let target = resolve_cli_scan_target(args);
    println!("Scanning {} for reclaimable bloat & heavy stores…", target.title());
    let (tree, _) = scanner::run_scan_blocking(target);
    let hits = reclaim::detect_reclaimable(&tree);
    let total: u64 = hits.iter().map(|h| h.size).sum();

    println!(
        "\nFound {} across {} reclaimable/relocatable folders:\n",
        format_bytes(total),
        hits.len()
    );

    for cat in ReclaimCategory::ALL {
        let cat_hits: Vec<_> = hits.iter().filter(|h| h.category == cat).collect();
        if cat_hits.is_empty() {
            continue;
        }
        let cat_sum: u64 = cat_hits.iter().map(|h| h.size).sum();
        println!("=== {} ({}) — {} ===", cat.title(), format_bytes(cat_sum), cat.guidance());
        for h in cat_hits.into_iter().take(25) {
            let tag = if h.review_recommended { "[REVIEW]" } else { "[SAFE]  " };
            println!(
                "  {:>11}  {}  {:<34}  {}",
                format_bytes(h.size),
                tag,
                h.rule_name,
                h.path.display()
            );
        }
        println!();
    }
    0
}

fn cmd_dupes(args: &[String]) -> i32 {
    let mut min_mb: u64 = 1;
    let mut roots: Vec<PathBuf> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--min-mb" && i + 1 < args.len() {
            min_mb = args[i + 1].parse().unwrap_or(1);
            i += 2;
        } else if !args[i].starts_with('-') {
            roots.push(PathBuf::from(&args[i]));
            i += 1;
        } else {
            i += 1;
        }
    }
    if roots.is_empty() {
        if let Some(h) = platform::home_dir() {
            roots.push(h);
        }
    }

    println!("Running exact 3-stage duplicate scan (min {} MB)…", min_mb);
    let handle = DuplicateScanHandle::start(
        roots,
        DupeScanOptions {
            min_file_bytes: min_mb.max(1) * 1024 * 1024,
        },
    );
    while !handle.status().finished {
        std::thread::sleep(Duration::from_millis(50));
    }
    let st = handle.status();
    let mut ver = 0;
    let groups = handle.snapshot_if_changed(&mut ver).unwrap_or_default();
    let total_savings: u64 = groups.iter().map(|g| g.potential_savings()).sum();

    println!(
        "Checked {} files in {:.2}s — {} duplicate groups ({} physical savings).\n",
        format_count(st.files_walked),
        st.elapsed.as_secs_f32(),
        groups.len(),
        format_bytes(total_savings)
    );

    for (idx, g) in groups.iter().take(30).enumerate() {
        println!(
            "Group #{:<3}  {} each  (saves {})  xxh3:{}",
            idx + 1,
            format_bytes(g.file_size),
            format_bytes(g.potential_savings()),
            &g.digest_hex[..16]
        );
        for c in &g.copies {
            let note = if c.locked_in_library {
                "[LOCKED-LIB]"
            } else if c.shares_physical_blocks {
                "[APFS-CLONE]"
            } else if !c.selected {
                "[KEEP]      "
            } else {
                "[DUPLICATE] "
            };
            println!("    {}  {}", note, c.path.display());
        }
    }
    0
}

fn cmd_move(args: &[String]) -> i32 {
    let mut sources: Vec<PathBuf> = Vec::new();
    let mut dest_dir: Option<PathBuf> = None;
    let mut leave_symlink = false;
    let mut conflict = ConflictPolicy::Rename;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--to" | "-d" if i + 1 < args.len() => {
                dest_dir = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--symlink" | "-s" => {
                leave_symlink = true;
                i += 1;
            }
            "--conflict" if i + 1 < args.len() => {
                conflict = match args[i + 1].as_str() {
                    "skip" => ConflictPolicy::Skip,
                    "overwrite" => ConflictPolicy::Overwrite,
                    _ => ConflictPolicy::Rename,
                };
                i += 2;
            }
            s if !s.starts_with('-') => {
                sources.push(PathBuf::from(s));
                i += 1;
            }
            other => {
                eprintln!("Unknown flag for move: {other}");
                return 2;
            }
        }
    }

    let Some(dest_dir) = dest_dir else {
        eprintln!("Usage: inodelens move <src...> --to <dest_dir> [--symlink] [--conflict rename|skip|overwrite]");
        return 2;
    };
    if sources.is_empty() {
        eprintln!("Error: specify at least one source path to move.");
        return 2;
    }

    let mut items = Vec::new();
    for src in sources {
        match actions::queued_item_from_path(src.clone(), NO_NODE, None) {
            Some(qi) => items.push(qi),
            None => {
                eprintln!("Error: source path not found: {}", src.display());
                return 1;
            }
        }
    }

    let prog = actions::run_action_blocking(
        items,
        StorageOperation::Move {
            dest_dir,
            leave_symlink,
            conflict,
        },
    );

    let errs = prog.errors.lock().unwrap().clone();
    for eff in prog.drain_effects() {
        if let actions::CompletedEffect::Relocated {
            src_path,
            dest_path,
            bytes,
            left_symlink,
            ..
        } = eff
        {
            if left_symlink {
                println!(
                    "✓ Moved {} -> {} ({}) and linked {} -> {}",
                    src_path.display(),
                    dest_path.display(),
                    format_bytes(bytes),
                    src_path.display(),
                    dest_path.display()
                );
            } else {
                println!(
                    "✓ Moved {} -> {} ({})",
                    src_path.display(),
                    dest_path.display(),
                    format_bytes(bytes)
                );
            }
        }
    }
    if !errs.is_empty() {
        for e in errs {
            eprintln!("Error: {e}");
        }
        return 1;
    }
    0
}

fn cmd_trash(args: &[String]) -> i32 {
    let paths: Vec<PathBuf> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .collect();
    if paths.is_empty() {
        eprintln!("Usage: inodelens trash <path...>");
        return 2;
    }
    let mut items = Vec::new();
    for p in paths {
        let Some(qi) = actions::queued_item_from_path(p.clone(), NO_NODE, None) else {
            eprintln!("Not found: {}", p.display());
            return 1;
        };
        items.push(qi);
    }
    let prog = actions::run_action_blocking(items, StorageOperation::MoveToTrash);
    let errs = prog.errors.lock().unwrap().clone();
    let freed = prog.bytes_affected.load(Ordering::Relaxed);
    println!("Moved {} to Trash.", format_bytes(freed));
    if !errs.is_empty() {
        for e in errs {
            eprintln!("Error: {e}");
        }
        return 1;
    }
    0
}

fn cmd_delete(args: &[String]) -> i32 {
    let confirmed = args.iter().any(|a| a == "--yes" || a == "-y");
    let paths: Vec<PathBuf> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .collect();
    if paths.is_empty() || !confirmed {
        eprintln!("Usage: inodelens delete <path...> --yes");
        return 2;
    }
    let mut items = Vec::new();
    for p in paths {
        let Some(qi) = actions::queued_item_from_path(p.clone(), NO_NODE, None) else {
            eprintln!("Not found: {}", p.display());
            return 1;
        };
        items.push(qi);
    }
    let prog = actions::run_action_blocking(items, StorageOperation::PermanentDelete);
    let errs = prog.errors.lock().unwrap().clone();
    let freed = prog.bytes_affected.load(Ordering::Relaxed);
    println!("Permanently deleted {}.", format_bytes(freed));
    if !errs.is_empty() {
        for e in errs {
            eprintln!("Error: {e}");
        }
        return 1;
    }
    0
}

fn cmd_proofs(args: &[String]) -> i32 {
    let mut want_verify = false;
    let mut want_source: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--verify" | "-v" => {
                want_verify = true;
                i += 1;
            }
            "--source" | "-s" if i + 1 < args.len() => {
                want_source = Some(args[i + 1].as_str());
                i += 2;
            }
            _ => {
                i += 1;
            }
        }
    }

    if let Some(slug) = want_source {
        let dom = match slug {
            "safety" => ProofDomain::Safety,
            "tree" | "accounting" => ProofDomain::TreeAccounting,
            "dupes" | "dedup" => ProofDomain::Deduplication,
            "unused" | "stale" => ProofDomain::UnusedConsolidation,
            "kani" | "rust" | "mir" => ProofDomain::KaniModelChecking,
            other => {
                eprintln!(
                    "Unknown proof module '{other}'. Choose one of: safety, tree, dupes, unused, kani"
                );
                return 2;
            }
        };
        println!("{}", dom.lean_source());
        return 0;
    }

    println!(
        "InodeLens Embedded Lean 4 Formal Verification Suite ({})",
        proofs::LEAN_TOOLCHAIN.trim()
    );
    println!(
        "Total machine-checked theorems: {} across {} modules (0 sorry, 0 custom axioms)\n",
        proofs::THEOREMS.len(),
        ProofDomain::ALL.len()
    );

    for dom in ProofDomain::ALL {
        println!("=== {} [{}] -> {} ===", dom.title(), dom.lean_file(), dom.rust_module());
        for thm in proofs::THEOREMS.iter().filter(|t| t.domain == dom) {
            println!("  [✓] {:<44} {}", thm.name, thm.guarantee);
        }
        println!();
    }

    let audit = proofs::run_live_invariant_audit();
    println!(
        "LIVE RUST INVARIANT SELF-AUDIT ({} µs):",
        audit.elapsed_micros
    );
    for c in &audit.checks {
        let tag = if c.passed { "PASS" } else { "FAIL" };
        println!("  [{tag}] {} — {}", c.name, c.detail);
    }

    if !audit.all_passed {
        return 1;
    }

    if want_verify {
        println!("\nInvoking local Lean 4 kernel (lake build) on embedded proof modules…");
        match proofs::run_lean_kernel_verification() {
            Ok(msg) => {
                println!("{msg}");
                0
            }
            Err(err) => {
                eprintln!("Kernel verification error: {err}");
                1
            }
        }
    } else {
        0
    }
}
