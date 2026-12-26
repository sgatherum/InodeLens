//! Automated GPU Framebuffer Screenshot Director (`inodelens screenshots <out_dir>`).
//!
//! Renders 7 crisp, privacy-clean documentation screenshots directly from `eframe`/`glow` via
//! `egui::ViewportCommand::Screenshot`, showcasing every workspace tab, visualization mode,
//! Smart Block Explainer hover card, right-click context menu, option filter, and configuration modal.

use super::panels::{ActiveModal, ContextMenuPopup};
use super::sunburst::{ChartFocus, SliceRole};
use super::{ChartMode, InodeLensApp, WorkspaceTab};
use crate::actions::{ConflictPolicy, QueuedItem};
use crate::dupes::{DuplicateCopy, DuplicateGroup};
use crate::model::{
    unix_now_secs, FileTree, NodeId, NodeKind, VolumeMetrics, FLAG_SCANNED,
};
use crate::platform::DiscoveredVolume;
use crate::safety::SafetyVerdict;
use crate::scanner::{ScanProgress, ScanSession, ScanTarget};
use eframe::egui::{self, Color32, ColorImage, CornerRadius, Id, Order, Pos2, Stroke};
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, RwLock};

const SECS_DAY: i64 = 86_400;

struct ShowcaseRefs {
    mac_hd: NodeId,
    home_alex: NodeId,
    ollama_dir: NodeId,
    hf_dir: NodeId,
    rust_target_dir: NodeId,
    xcode_derived_dir: NodeId,
}

pub struct ScreenshotDirectorApp {
    app: InodeLensApp,
    out_dir: PathBuf,
    showcase_volumes: Vec<DiscoveredVolume>,
    showcase_tree: Arc<RwLock<FileTree>>,
    refs: ShowcaseRefs,
    showcase_dupes: Vec<DuplicateGroup>,
    scene_idx: usize,
    frame_in_scene: u32,
    awaiting_capture: bool,
    show_floating_tooltip: Option<(NodeId, String, u64, u64, Pos2)>,
}

const SCENE_FILES: [&str; 9] = [
    "01-launchpad-volumes.png",
    "02-sunburst-block-tooltip.png",
    "03-treemap-context-menu.png",
    "04-unused-and-stale.png",
    "05-reclaimable-bloat-queue.png",
    "06-move-and-symlink-config.png",
    "07-exact-duplicates.png",
    "08-search-and-largest.png",
    "09-lean4-formal-proofs.png",
];

impl ScreenshotDirectorApp {
    pub fn new(cc: &eframe::CreationContext<'_>, out_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&out_dir);
        let mut app = InodeLensApp::new(cc, None);
        let (vols, tree, refs, dupes) = build_showcase_dataset();
        app.volumes = vols.clone();
        let mut director = Self {
            app,
            out_dir,
            showcase_volumes: vols,
            showcase_tree: Arc::new(RwLock::new(tree)),
            refs,
            showcase_dupes: dupes,
            scene_idx: 0,
            frame_in_scene: 0,
            awaiting_capture: false,
            show_floating_tooltip: None,
        };
        director.apply_scene(0);
        director
    }

    fn ensure_showcase_session(&mut self) {
        if self.app.session.is_some() {
            return;
        }
        let prog = Arc::new(ScanProgress::default());
        prog.files_scanned.store(684_920, Ordering::Relaxed);
        prog.dirs_scanned.store(74_310, Ordering::Relaxed);
        prog.bytes_scanned.store(9_482_000_000_000, Ordering::Relaxed);
        prog.expected_bytes.store(9_482_000_000_000, Ordering::Relaxed);
        prog.finished.store(true, Ordering::Relaxed);
        prog.set_status("Scanned in 3.8s");

        self.app.session = Some(ScanSession {
            target: ScanTarget::WholeSystem(self.showcase_volumes.clone()),
            tree: self.showcase_tree.clone(),
            progress: prog,
        });
    }

    fn apply_scene(&mut self, idx: usize) {
        self.show_floating_tooltip = None;
        self.app.context_menu = None;
        self.app.active_modal = None;
        self.app.list_hovered_node = None;

        match idx {
            // Scene 1: Launchpad & Multi-Volume Capacity Overview
            0 => {
                self.app.session = None;
                self.app.active_tab = WorkspaceTab::Explorer;
                self.app.action_queue.clear();
            }

            // Scene 2: Interactive Sunburst Explorer + File-Type Breakdown + Smart Block Explainer Tooltip
            1 => {
                self.ensure_showcase_session();
                self.app.active_tab = WorkspaceTab::Explorer;
                self.app.chart_mode = ChartMode::Sunburst;
                self.app.sunburst_rings = 5;
                self.app.focus = ChartFocus::root(self.refs.home_alex);
                self.app.show_extension_summary = true;
                self.app.list_hovered_node = Some(self.refs.ollama_dir);
                self.app.sunburst.invalidate();

                let (home_bytes, ollama_bytes) = {
                    let t = self.showcase_tree.read().unwrap();
                    (t.get(self.refs.home_alex).size, t.get(self.refs.ollama_dir).size)
                };
                self.show_floating_tooltip = Some((
                    self.refs.ollama_dir,
                    ".ollama".to_string(),
                    ollama_bytes,
                    home_bytes,
                    Pos2::new(415.0, 225.0),
                ));
            }

            // Scene 3: Squarified Treemap (Whole Volume w/ Free & Hidden APFS System Space) + Context Menu
            2 => {
                self.ensure_showcase_session();
                self.app.active_tab = WorkspaceTab::Explorer;
                self.app.chart_mode = ChartMode::Treemap;
                self.app.treemap_depth = 2;
                self.app.focus = ChartFocus::root(self.refs.mac_hd);
                self.app.show_extension_summary = false;
                self.app.list_hovered_node = Some(self.refs.ollama_dir);
                self.app.treemap.invalidate();
                self.app.context_menu = Some(ContextMenuPopup {
                    node: self.refs.ollama_dir,
                    pos: Pos2::new(330.0, 250.0),
                });
            }

            // Scene 4: Unused & Stale Files / Dormant Folders Discovery (`🕰 Unused & Stale`)
            3 => {
                self.ensure_showcase_session();
                self.app.active_tab = WorkspaceTab::UnusedAndStale;
                self.app.unused_ws.query.min_age_days = 180;
                self.app.unused_ws.query.min_size_bytes = 100 * 1_000_000;
            }

            // Scene 5: Smart Reclaimable & Dev/AI Bloat + Bottom Staged Action Queue Dock
            4 => {
                self.ensure_showcase_session();
                self.app.active_tab = WorkspaceTab::ReclaimableBloat;
                self.app.action_queue = vec![
                    QueuedItem {
                        node_id: self.refs.rust_target_dir,
                        path: PathBuf::from("/Users/alex/Projects/audiobook-studio/target"),
                        name: "target".into(),
                        size: 18_400_000_000,
                        is_dir: true,
                        verdict: SafetyVerdict::Safe,
                    },
                    QueuedItem {
                        node_id: self.refs.xcode_derived_dir,
                        path: PathBuf::from("/Users/alex/Library/Developer/Xcode/DerivedData"),
                        name: "DerivedData".into(),
                        size: 29_600_000_000,
                        is_dir: true,
                        verdict: SafetyVerdict::Caution(
                            "inside ~/Library: apps or user settings may live here".into(),
                        ),
                    },
                ];
            }

            // Scene 6: Move & Leave Symlink Configuration Modal (Offloading AI Models to External NVMe)
            5 => {
                self.ensure_showcase_session();
                self.app.active_tab = WorkspaceTab::ReclaimableBloat;
                let items = vec![
                    QueuedItem {
                        node_id: self.refs.ollama_dir,
                        path: PathBuf::from("/Users/alex/.ollama"),
                        name: ".ollama".into(),
                        size: 68_400_000_000,
                        is_dir: true,
                        verdict: SafetyVerdict::Safe,
                    },
                    QueuedItem {
                        node_id: self.refs.hf_dir,
                        path: PathBuf::from("/Users/alex/.cache/huggingface"),
                        name: "huggingface".into(),
                        size: 44_200_000_000,
                        is_dir: true,
                        verdict: SafetyVerdict::Safe,
                    },
                ];
                self.app.action_queue = items.clone();
                self.app.active_modal = Some(ActiveModal::ConfigureMove {
                    items,
                    dest_dir: "/Volumes/Studio NVMe/AI-Model-Vault".into(),
                    leave_symlink: true,
                    conflict: ConflictPolicy::Rename,
                    from_queue: true,
                    validation_error: None,
                });
            }

            // Scene 7: Exact 3-Stage Duplicate File Finder (`❖ Duplicates`)
            6 => {
                self.ensure_showcase_session();
                self.app.active_tab = WorkspaceTab::Duplicates;
                self.app.action_queue.clear();
                self.app.dupes_ws.target_roots = vec![
                    PathBuf::from("/Users/alex"),
                    PathBuf::from("/Volumes/Studio NVMe/Backups"),
                ];
                self.app.dupes_ws.min_file_mb = 25;
                self.app.dupes_ws.handle = None;
                self.app.dupes_ws.groups = self.showcase_dupes.clone();
            }

            // Scene 8: Global Search & Top Largest Files / Folders (`🔎 Search & Largest`)
            7 => {
                self.ensure_showcase_session();
                self.app.active_tab = WorkspaceTab::SearchAndTop;
                self.app.action_queue.clear();
                self.app.search_ws.query.clear();
                self.app.search_ws.min_size_mb = 250;
                self.app.search_ws.kind_filter = super::panels::SearchKindFilter::All;
            }

            // Scene 9: Embedded Lean 4 Formal Proofs & Live Invariant Audit (`✓ Proofs`)
            _ => {
                self.ensure_showcase_session();
                self.app.active_tab = WorkspaceTab::FormalProofs;
                self.app.action_queue.clear();
                self.app.proofs_ws.domain_filter = None;
                self.app.proofs_ws.active_source_domain = crate::proofs::ProofDomain::Safety;
            }
        }
    }
}

impl eframe::App for ScreenshotDirectorApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Check if a GPU screenshot arrived from the previous frame
        let captured: Option<Arc<ColorImage>> = ctx.input(|i| {
            i.events.iter().find_map(|ev| match ev {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });

        if let Some(img) = captured {
            if self.awaiting_capture && self.scene_idx < SCENE_FILES.len() {
                let out_path = self.out_dir.join(SCENE_FILES[self.scene_idx]);
                if let Err(err) = write_color_image_png(&img, &out_path) {
                    eprintln!("Failed writing {}: {err}", out_path.display());
                } else {
                    println!(
                        "Captured [{}x{}] -> {}",
                        img.width(),
                        img.height(),
                        out_path.display()
                    );
                }
                self.awaiting_capture = false;
                self.scene_idx += 1;
                self.frame_in_scene = 0;

                if self.scene_idx >= SCENE_FILES.len() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                }
                self.apply_scene(self.scene_idx);
            }
        }

        // Render the real InodeLensApp UI
        self.app.update(ctx, frame);

        // In Scene 2, also render the live Smart Block Explainer Tooltip overlay card
        if let Some((nid, ref label, size, view_tot, pos)) = self.show_floating_tooltip {
            let tree = self.showcase_tree.read().unwrap();
            let theme = self.app.theme.clone();
            egui::Area::new(Id::new("showcase_block_explainer_overlay"))
                .order(Order::Tooltip)
                .fixed_pos(pos)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(theme.bg_panel)
                        .stroke(Stroke::new(1.2_f32, theme.border_strong))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            super::tooltip::show_chart_slice_tooltip(
                                ui,
                                &tree,
                                SliceRole::Node(NodeKind::Directory),
                                nid,
                                label,
                                size,
                                view_tot,
                                &theme,
                            );
                        });
                });
        }

        self.frame_in_scene += 1;
        if !self.awaiting_capture && self.frame_in_scene == 14 {
            self.awaiting_capture = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }

        ctx.request_repaint();
    }
}

fn write_color_image_png(img: &ColorImage, path: &Path) -> Result<(), String> {
    let file = File::create(path).map_err(|e| e.to_string())?;
    let w = BufWriter::new(file);
    let mut encoder = png::Encoder::new(w, img.width() as u32, img.height() as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    let raw: Vec<u8> = img
        .pixels
        .iter()
        .flat_map(|c: &Color32| c.to_array())
        .collect();
    writer.write_image_data(&raw).map_err(|e| e.to_string())
}

fn build_showcase_dataset() -> (
    Vec<DiscoveredVolume>,
    FileTree,
    ShowcaseRefs,
    Vec<DuplicateGroup>,
) {
    let now = unix_now_secs();
    let vols = vec![
        DiscoveredVolume {
            name: "Macintosh HD".into(),
            mount_point: PathBuf::from("/"),
            fs_type: "apfs".into(),
            total_bytes: 1_000_000_000_000,
            available_bytes: 168_000_000_000,
            is_removable: false,
            is_boot: true,
            device_id: 1,
        },
        DiscoveredVolume {
            name: "Studio NVMe".into(),
            mount_point: PathBuf::from("/Volumes/Studio NVMe"),
            fs_type: "apfs".into(),
            total_bytes: 4_000_000_000_000,
            available_bytes: 2_640_000_000_000,
            is_removable: true,
            is_boot: false,
            device_id: 2,
        },
        DiscoveredVolume {
            name: "Media Vault".into(),
            mount_point: PathBuf::from("/Volumes/Media Vault"),
            fs_type: "smbfs".into(),
            total_bytes: 16_000_000_000_000,
            available_bytes: 8_710_000_000_000,
            is_removable: true,
            is_boot: false,
            device_id: 3,
        },
    ];

    let mut tree = FileTree::new_whole_system("Whole File System");

    let mac_hd = tree.add_volume_root(
        "Macintosh HD (/)",
        VolumeMetrics {
            mount_point: PathBuf::from("/"),
            fs_type: "apfs".into(),
            total_bytes: 1_000_000_000_000,
            free_bytes: 168_000_000_000,
            is_removable: false,
            is_boot: true,
        },
    );
    let studio_nvme = tree.add_volume_root(
        "Studio NVMe (/Volumes/Studio NVMe)",
        VolumeMetrics {
            mount_point: PathBuf::from("/Volumes/Studio NVMe"),
            fs_type: "apfs".into(),
            total_bytes: 4_000_000_000_000,
            free_bytes: 2_640_000_000_000,
            is_removable: true,
            is_boot: false,
        },
    );
    let media_vault = tree.add_volume_root(
        "Media Vault (/Volumes/Media Vault)",
        VolumeMetrics {
            mount_point: PathBuf::from("/Volumes/Media Vault"),
            fs_type: "smbfs".into(),
            total_bytes: 16_000_000_000_000,
            free_bytes: 8_710_000_000_000,
            is_removable: true,
            is_boot: false,
        },
    );

    let add_leaf = |t: &mut FileTree, parent: NodeId, name: &str, kind: NodeKind, bytes: u64, files: u32, days_ago: i64| -> NodeId {
        let ts = now - days_ago * SECS_DAY;
        let id = t.add_child_with_time(parent, name, kind, 0, 0, ts);
        t.propagate_delta(id, bytes as i64, files as i64);
        t.get_mut(id).flags |= FLAG_SCANNED;
        id
    };

    let add_dir = |t: &mut FileTree, parent: NodeId, name: &str, days_ago: i64| -> NodeId {
        let ts = now - days_ago * SECS_DAY;
        let id = t.add_child_with_time(parent, name, NodeKind::Directory, 0, 0, ts);
        t.get_mut(id).flags |= FLAG_SCANNED;
        id
    };

    // --- Macintosh HD structure ---
    let sys_dir = add_dir(&mut tree, mac_hd, "System", 20);
    add_leaf(&mut tree, sys_dir, "Library", NodeKind::Directory, 24_800_000_000, 98_200, 20);

    let apps_dir = add_dir(&mut tree, mac_hd, "Applications", 5);
    add_leaf(&mut tree, apps_dir, "Xcode.app", NodeKind::Directory, 34_200_000_000, 62_400, 12);
    add_leaf(&mut tree, apps_dir, "Final Cut Pro.app", NodeKind::Directory, 6_400_000_000, 9_120, 420);
    add_leaf(&mut tree, apps_dir, "Blender_3.6_Legacy.app", NodeKind::Directory, 2_900_000_000, 4_200, 540);
    add_leaf(&mut tree, apps_dir, "Docker.app", NodeKind::Directory, 3_100_000_000, 3_800, 8);

    let users_dir = add_dir(&mut tree, mac_hd, "Users", 1);
    let home_alex = add_dir(&mut tree, users_dir, "alex", 1);

    // AI Models in ~/.ollama and ~/.cache/huggingface and ~/.lmstudio
    let ollama_dir = add_dir(&mut tree, home_alex, ".ollama", 3);
    let ollama_models = add_dir(&mut tree, ollama_dir, "models", 3);
    add_leaf(&mut tree, ollama_models, "qwen3-coder-32b-q4_k_m.gguf", NodeKind::File, 22_800_000_000, 1, 3);
    add_leaf(&mut tree, ollama_models, "llama-3.3-70b-instruct-q4.gguf", NodeKind::File, 45_600_000_000, 1, 240);

    let dot_cache = add_dir(&mut tree, home_alex, ".cache", 2);
    let hf_dir = add_dir(&mut tree, dot_cache, "huggingface", 6);
    add_leaf(&mut tree, hf_dir, "flux-1-dev.safetensors", NodeKind::File, 23_800_000_000, 1, 210);
    add_leaf(&mut tree, hf_dir, "whisper-large-v3-mlx.safetensors", NodeKind::File, 20_400_000_000, 1, 6);

    let uv_cache = add_dir(&mut tree, dot_cache, "uv", 4);
    add_leaf(&mut tree, uv_cache, "archive-v0", NodeKind::Directory, 8_900_000_000, 14_200, 4);

    let lmstudio_dir = add_dir(&mut tree, home_alex, ".lmstudio", 310);
    add_leaf(&mut tree, lmstudio_dir, "deepseek-r1-distill-32b.gguf", NodeKind::File, 19_800_000_000, 1, 310);

    // Projects folder (active + dormant projects + Rust target + node_modules)
    let projects_dir = add_dir(&mut tree, home_alex, "Projects", 1);
    let ab_proj = add_dir(&mut tree, projects_dir, "audiobook-studio", 1);
    add_leaf(&mut tree, ab_proj, "Cargo.toml", NodeKind::File, 4_096, 1, 1);
    add_leaf(&mut tree, ab_proj, "src", NodeKind::Directory, 48_000_000, 145, 1);
    let rust_target_dir = add_leaf(&mut tree, ab_proj, "target", NodeKind::Directory, 18_400_000_000, 29_500, 1);

    let web_proj = add_dir(&mut tree, projects_dir, "analytics-portal", 4);
    add_leaf(&mut tree, web_proj, "package.json", NodeKind::File, 4_096, 1, 4);
    add_leaf(&mut tree, web_proj, "node_modules", NodeKind::Directory, 4_850_000_000, 58_400, 14);
    add_leaf(&mut tree, web_proj, ".next", NodeKind::Directory, 2_350_000_000, 4_100, 4);

    let legacy_ios = add_dir(&mut tree, projects_dir, "legacy-vision-prototype-2025", 435);
    add_leaf(&mut tree, legacy_ios, "Package.swift", NodeKind::File, 4_096, 1, 435);
    add_leaf(&mut tree, legacy_ios, "Assets_Raw_Captures", NodeKind::Directory, 31_500_000_000, 2_480, 435);

    // Downloads (mix of fresh file + forgotten multi-GB installers)
    let downloads_dir = add_dir(&mut tree, home_alex, "Downloads", 2);
    add_leaf(&mut tree, downloads_dir, "receipt-2026-12.pdf", NodeKind::File, 2_400_000, 1, 2);
    add_leaf(&mut tree, downloads_dir, "macOS_15_4_Universal_Installer.dmg", NodeKind::File, 14_600_000_000, 1, 320);
    add_leaf(&mut tree, downloads_dir, "Ubuntu-24.04-Desktop-arm64.iso", NodeKind::File, 5_900_000_000, 1, 495);
    add_leaf(&mut tree, downloads_dir, "Dataset_Export_2025_Q2.tar.zst", NodeKind::File, 11_200_000_000, 1, 410);

    // Movies & Audio production
    let movies_dir = add_dir(&mut tree, home_alex, "Movies", 12);
    add_leaf(&mut tree, movies_dir, "Launch_Keynote_Master_4K.mov", NodeKind::File, 28_400_000_000, 1, 265);
    add_leaf(&mut tree, movies_dir, "Complete_SciFi_Collection.m4b", NodeKind::File, 9_600_000_000, 1, 18);

    // ~/Library (Xcode DerivedData, Simulators, Docker, Caches)
    let lib_dir = add_dir(&mut tree, home_alex, "Library", 1);
    let dev_dir = add_dir(&mut tree, lib_dir, "Developer", 2);
    let xcode_dir = add_dir(&mut tree, dev_dir, "Xcode", 2);
    let xcode_derived_dir = add_leaf(&mut tree, xcode_dir, "DerivedData", NodeKind::Directory, 29_600_000_000, 74_800, 2);
    add_leaf(&mut tree, xcode_dir, "Archives", NodeKind::Directory, 16_200_000_000, 9_400, 95);
    add_leaf(&mut tree, dev_dir, "CoreSimulator", NodeKind::Directory, 24_500_000_000, 88_000, 45);

    let lib_caches = add_dir(&mut tree, lib_dir, "Caches", 1);
    add_leaf(&mut tree, lib_caches, "Homebrew", NodeKind::Directory, 7_400_000_000, 910, 9);

    let app_support = add_dir(&mut tree, lib_dir, "Application Support", 5);
    add_leaf(&mut tree, app_support, "com.google.AIEdgeEloquent", NodeKind::Directory, 6_800_000_000, 24, 215);

    let containers = add_dir(&mut tree, lib_dir, "Containers", 3);
    let docker_c = add_dir(&mut tree, containers, "com.docker.docker", 3);
    add_leaf(&mut tree, docker_c, "Docker.raw", NodeKind::File, 48_000_000_000, 1, 3);

    // Hidden & APFS System Space on Macintosh HD
    tree.attach_hidden_space(
        mac_hd,
        38_500_000_000,
        vec![
            ("APFS VM volume".into(), 12_884_901_888),
            ("APFS Preboot volume".into(), 6_920_000_000),
            ("APFS Recovery volume".into(), 2_150_000_000),
        ],
    );

    // External volumes summary content
    add_leaf(&mut tree, studio_nvme, "AI-Model-Vault", NodeKind::Directory, 620_000_000_000, 1_450, 4);
    add_leaf(&mut tree, studio_nvme, "Backups", NodeKind::Directory, 740_000_000_000, 48_200, 19);
    add_leaf(&mut tree, media_vault, "Audiobook-Masters", NodeKind::Directory, 3_480_000_000_000, 12_900, 7);
    add_leaf(&mut tree, media_vault, "Cinema-RAW-Archive", NodeKind::Directory, 3_810_000_000_000, 8_640, 65);

    // Showcase Exact Duplicate Groups
    let dupes = vec![
        DuplicateGroup {
            file_size: 14_600_000_000,
            digest_hex: "9f4b2c81e07a3d55b8120c4e7719ad04".into(),
            copies: vec![
                DuplicateCopy {
                    path: PathBuf::from("/Volumes/Studio NVMe/Backups/Installers/macOS_15_4_Universal_Installer.dmg"),
                    mtime: now - 320 * SECS_DAY,
                    dev: 2,
                    ino: 1001,
                    apfs_clone_id: None,
                    shares_physical_blocks: false,
                    locked_in_library: false,
                    selected: false,
                },
                DuplicateCopy {
                    path: PathBuf::from("/Users/alex/Downloads/macOS_15_4_Universal_Installer.dmg"),
                    mtime: now - 319 * SECS_DAY,
                    dev: 1,
                    ino: 2044,
                    apfs_clone_id: None,
                    shares_physical_blocks: false,
                    locked_in_library: false,
                    selected: true,
                },
            ],
        },
        DuplicateGroup {
            file_size: 8_420_000_000,
            digest_hex: "3a71d09ec45128fb6630ae19f08c4b22".into(),
            copies: vec![
                DuplicateCopy {
                    path: PathBuf::from("/Users/alex/Movies/StudioProduction.fcpbundle/Original Media/Keynote_CamA_ProRes.mov"),
                    mtime: now - 90 * SECS_DAY,
                    dev: 1,
                    ino: 3310,
                    apfs_clone_id: None,
                    shares_physical_blocks: false,
                    locked_in_library: true,
                    selected: false,
                },
                DuplicateCopy {
                    path: PathBuf::from("/Users/alex/Desktop/Exports_Temp/Keynote_CamA_Copy.mov"),
                    mtime: now - 88 * SECS_DAY,
                    dev: 1,
                    ino: 3399,
                    apfs_clone_id: None,
                    shares_physical_blocks: false,
                    locked_in_library: false,
                    selected: true,
                },
                DuplicateCopy {
                    path: PathBuf::from("/Users/alex/Movies/Keynote_CamA_APFS_Clone.mov"),
                    mtime: now - 88 * SECS_DAY,
                    dev: 1,
                    ino: 3400,
                    apfs_clone_id: Some(778899),
                    shares_physical_blocks: true,
                    locked_in_library: false,
                    selected: false,
                },
            ],
        },
        DuplicateGroup {
            file_size: 4_180_000_000,
            digest_hex: "c85e104ab72f93d1550681ef32a907d1".into(),
            copies: vec![
                DuplicateCopy {
                    path: PathBuf::from("/Volumes/Studio NVMe/AI-Model-Vault/whisper-large-v3-turbo.gguf"),
                    mtime: now - 40 * SECS_DAY,
                    dev: 2,
                    ino: 8112,
                    apfs_clone_id: None,
                    shares_physical_blocks: false,
                    locked_in_library: false,
                    selected: false,
                },
                DuplicateCopy {
                    path: PathBuf::from("/Users/alex/Downloads/whisper-large-v3-turbo (1).gguf"),
                    mtime: now - 39 * SECS_DAY,
                    dev: 1,
                    ino: 5901,
                    apfs_clone_id: None,
                    shares_physical_blocks: false,
                    locked_in_library: false,
                    selected: true,
                },
            ],
        },
    ];

    let refs = ShowcaseRefs {
        mac_hd,
        home_alex,
        ollama_dir,
        hf_dir,
        rust_target_dir,
        xcode_derived_dir,
    };
    (vols, tree, refs, dupes)
}
