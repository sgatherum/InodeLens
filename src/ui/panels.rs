//! Workspace panels, tables, context menu, and storage management modals:
//! - Explorer right-hand directory contents & file-type breakdown
//! - Global Search & Largest Files leaderboard
//! - Smart Reclaimable & Dev/AI Bloat workspace
//! - Exact Duplicate File Finder workspace
//! - Staged Action Queue dock + Move / Move & Symlink / Trash / Delete confirmation & live progress modals

use super::home::draw_capacity_meter;
use super::sunburst::{focus_children, truncate_text, ChartFocus};
use super::theme::{font_mono, font_regular, with_alpha, Theme};
use crate::actions::{
    self, ActionJobProgress, ConflictPolicy, QueuedItem, StorageOperation,
};
use crate::dupes::{
    AutoSelectStrategy, DupeScanOptions, DuplicateGroup, DuplicateScanHandle,
};
use crate::model::{
    format_age_ago, format_bytes, format_count, format_date_ymd, unix_now_secs, FileTree, NodeId,
    NodeKind, NO_NODE,
};
use crate::platform::{self, DiscoveredVolume};
use crate::proofs::{self, ProofAuditReport, ProofDomain};
use crate::reclaim::{self, ReclaimCategory, ReclaimHit};
use crate::safety::{SafetyPolicy, SafetyVerdict};
use crate::unused::{self, UnusedFilter, UnusedQuery, UnusedReport, UnusedSort};
use eframe::egui::{
    self, Color32, CornerRadius, Id, Pos2, RichText, Stroke, Ui, Vec2,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum PanelRequest {
    None,
    DrillInto(ChartFocus),
    ExpandSmall(NodeId),
    StageNode(NodeId),
    StagePaths(Vec<(PathBuf, NodeId, u64)>),
    OpenQuickMove {
        items: Vec<QueuedItem>,
        leave_symlink: bool,
    },
    OpenQuickConfirm {
        items: Vec<QueuedItem>,
        permanent: bool,
    },
    OpenContextMenu {
        node: NodeId,
        pos: Pos2,
    },
    ScanDuplicatesAt(PathBuf),
}

pub fn kind_badge(kind: NodeKind) -> (&'static str, &'static str) {
    match kind {
        NodeKind::SystemRoot => ("🌐", "SYS"),
        NodeKind::VolumeRoot => ("◈", "VOL"),
        NodeKind::Directory => ("📂", "DIR"),
        NodeKind::File => ("▤", "FILE"),
        NodeKind::SmallFiles => ("⋯", "FOLDED"),
        NodeKind::Symlink => ("🔗", "LINK"),
        NodeKind::ExternalMount => ("↗", "MOUNT"),
        NodeKind::HiddenSpace => ("🔒", "SYSTEM"),
    }
}

/// Renders the right-hand directory inspector in the Explorer tab.
#[allow(clippy::too_many_arguments)]
pub fn show_explorer_side_panel(
    ui: &mut Ui,
    tree: &FileTree,
    focus: ChartFocus,
    theme: &Theme,
    chart_hovered_node: Option<NodeId>,
    list_hovered_node: &mut Option<NodeId>,
    staged_paths: &std::collections::HashSet<PathBuf>,
    show_extensions: &mut bool,
) -> PanelRequest {
    let mut req = PanelRequest::None;
    if !tree.is_alive(focus.node) {
        return req;
    }

    let (children, total_size) = focus_children(tree, focus);
    let focus_node = tree.get(focus.node);

    // Header summary card
    egui::Frame::new()
        .fill(theme.bg_panel)
        .stroke(Stroke::new(1.0_f32, theme.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (icon, _) = kind_badge(focus_node.kind);
                let title = if focus.skip > 0 {
                    format!("{icon} Smaller items in {}", focus_node.name)
                } else {
                    format!("{icon} {}", focus_node.name)
                };
                ui.label(RichText::new(title).size(14.0).strong().color(theme.text_primary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format_bytes(total_size))
                            .size(14.0)
                            .strong()
                            .color(theme.accent),
                    );
                });
            });

            if let Some(full_path) = tree.node_path(focus.node) {
                ui.horizontal(|ui| {
                    let p_str = full_path.to_string_lossy();
                    let fit = truncate_text(
                        ui.painter(),
                        &p_str,
                        &font_mono(11.0),
                        (ui.available_width() - 95.0).max(100.0),
                    );
                    ui.label(RichText::new(fit).font(font_mono(11.0)).color(theme.text_muted))
                        .on_hover_text(p_str.as_ref());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Finder").on_hover_text("Reveal in Finder").clicked() {
                            actions::reveal_in_file_manager(&full_path);
                        }
                        if focus_node.kind.is_actionable()
                            && ui.small_button("+ Stage").on_hover_text("Add current folder to Action Queue").clicked()
                        {
                            req = PanelRequest::StageNode(focus.node);
                        }
                    });
                });
            }

            ui.horizontal(|ui| {
                let now_ts = unix_now_secs();
                let activity_note = if focus_node.last_activity > 0 {
                    format!(
                        "  ·  Active {}",
                        format_age_ago(focus_node.last_activity, now_ts)
                    )
                } else {
                    String::new()
                };
                ui.label(
                    RichText::new(format!(
                        "{} items  ·  {} total files{activity_note}",
                        format_count(children.len() as u64),
                        format_count(focus_node.file_count as u64)
                    ))
                    .size(11.5)
                    .color(theme.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let toggle_label = if *show_extensions {
                        "▾ File Types"
                    } else {
                        "▸ File Types"
                    };
                    if ui.small_button(toggle_label).clicked() {
                        *show_extensions = !*show_extensions;
                    }
                });
            });

            if *show_extensions {
                ui.add_space(4.0);
                ui.separator();
                let ext_top = tree.extension_breakdown(focus.node, 6);
                for (ext, bytes, cnt) in ext_top {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(ext).font(font_mono(11.0)).color(theme.text_primary));
                        ui.label(
                            RichText::new(format!("({} files)", format_count(cnt as u64)))
                                .size(10.5)
                                .color(theme.text_muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format_bytes(bytes))
                                    .size(11.0)
                                    .color(theme.text_secondary),
                            );
                        });
                    });
                }
            }
        });

    ui.add_space(6.0);

    // Scrollable sorted child list
    egui::ScrollArea::vertical()
        .id_salt("explorer_children_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let max_rows = 400usize;
            for &cid in children.iter().take(max_rows) {
                let cn = tree.get(cid);
                let is_chart_hi = chart_hovered_node == Some(cid);
                let maybe_path = tree.node_path(cid);
                let is_staged = maybe_path.as_ref().is_some_and(|p| staged_paths.contains(p));

                let bg = if is_chart_hi {
                    theme.bg_card_hover
                } else if is_staged {
                    theme.accent_soft
                } else {
                    theme.bg_card
                };

                let frame_resp = egui::Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(
                        1.0_f32,
                        if is_chart_hi || is_staged {
                            theme.accent
                        } else {
                            theme.border
                        },
                    ))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (icon, _) = kind_badge(cn.kind);
                            let avail_name_w = (ui.available_width() - 122.0).max(80.0);
                            let display_name = truncate_text(
                                ui.painter(),
                                &cn.name,
                                &font_regular(12.5),
                                avail_name_w,
                            );

                            let label_resp = ui.add(
                                egui::Label::new(
                                    RichText::new(format!("{icon} {display_name}"))
                                        .size(12.5)
                                        .color(if cn.is_denied() {
                                            theme.warning
                                        } else {
                                            theme.text_primary
                                        }),
                                )
                                .sense(egui::Sense::click()),
                            );
                            let label_resp = label_resp.on_hover_ui(|ui| {
                                super::tooltip::show_chart_slice_tooltip(
                                    ui,
                                    tree,
                                    super::sunburst::SliceRole::Node(cn.kind),
                                    cid,
                                    &cn.name,
                                    cn.size,
                                    total_size,
                                    theme,
                                );
                            });

                            if label_resp.clicked() {
                                let has_kids = cn.first_child != NO_NODE;
                                if cn.kind.can_drill_down(has_kids) {
                                    req = PanelRequest::DrillInto(ChartFocus::root(cid));
                                } else if cn.kind == NodeKind::SmallFiles && cn.is_expandable() {
                                    req = PanelRequest::ExpandSmall(cid);
                                }
                            }
                            if label_resp.secondary_clicked() {
                                if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                                    req = PanelRequest::OpenContextMenu { node: cid, pos };
                                }
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("⋯").on_hover_text("Actions (Move, Symlink, Trash, Delete)").clicked() {
                                    let pos = ui
                                        .input(|i| i.pointer.interact_pos())
                                        .unwrap_or_else(|| ui.min_rect().right_top());
                                    req = PanelRequest::OpenContextMenu { node: cid, pos };
                                }
                                if cn.kind.is_actionable() {
                                    let btn_txt = if is_staged { "✓" } else { "+" };
                                    if ui
                                        .small_button(btn_txt)
                                        .on_hover_text(if is_staged {
                                            "Already in Action Queue"
                                        } else {
                                            "Stage for Move / Symlink / Trash / Delete"
                                        })
                                        .clicked()
                                        && !is_staged
                                    {
                                        req = PanelRequest::StageNode(cid);
                                    }
                                }
                                ui.label(
                                    RichText::new(format_bytes(cn.size))
                                        .size(12.0)
                                        .strong()
                                        .color(theme.text_secondary),
                                );
                            });
                        });

                        // Subtle proportion bar inside row
                        if total_size > 0 && cn.size > 0 {
                            let frac = (cn.size as f64 / total_size as f64).clamp(0.0, 1.0) as f32;
                            let bar_w = ui.available_width();
                            let (bar_r, _) = ui.allocate_exact_size(Vec2::new(bar_w, 3.0), egui::Sense::hover());
                            ui.painter().rect_filled(
                                bar_r,
                                CornerRadius::same(1),
                                with_alpha(theme.free_space, 160),
                            );
                            let fill_w = (bar_w * frac).max(2.0);
                            ui.painter().rect_filled(
                                egui::Rect::from_min_size(bar_r.min, Vec2::new(fill_w, 3.0)),
                                CornerRadius::same(1),
                                theme.accent,
                            );
                        }
                    })
                    .response;

                if frame_resp.hovered() {
                    *list_hovered_node = Some(cid);
                }
                if frame_resp.secondary_clicked() {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        req = PanelRequest::OpenContextMenu { node: cid, pos };
                    }
                }
                ui.add_space(2.0);
            }

            if children.len() > max_rows {
                ui.colored_label(
                    theme.text_muted,
                    format!("Showing top {max_rows} of {} items.", children.len()),
                );
            }
        });

    req
}

// ============================================================================
// Tab 2: Global Search & Top Largest Files / Folders
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SearchKindFilter {
    All,
    FilesOnly,
    FoldersOnly,
}

pub struct SearchWorkspaceState {
    pub query: String,
    pub kind_filter: SearchKindFilter,
    pub min_size_mb: u64,
    cached_version: u64,
    cached_key: (String, u8, u64),
    results: Vec<NodeId>,
}

impl Default for SearchWorkspaceState {
    fn default() -> Self {
        Self {
            query: String::new(),
            kind_filter: SearchKindFilter::FilesOnly,
            min_size_mb: 50,
            cached_version: 0,
            cached_key: (String::new(), 99, 0),
            results: Vec::new(),
        }
    }
}

impl SearchWorkspaceState {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        tree: &FileTree,
        theme: &Theme,
        staged_paths: &std::collections::HashSet<PathBuf>,
    ) -> PanelRequest {
        let mut req = PanelRequest::None;

        egui::Frame::new()
            .fill(theme.bg_panel)
            .stroke(Stroke::new(1.0_f32, theme.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("🔎 Search:").strong());
                    ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text("Filter by filename, folder, or extension (e.g. .gguf, .m4b, .dmg, target)…")
                            .desired_width(340.0),
                    );
                    if !self.query.is_empty() && ui.button("✕").clicked() {
                        self.query.clear();
                    }

                    ui.separator();
                    ui.selectable_value(&mut self.kind_filter, SearchKindFilter::FilesOnly, "Files Only");
                    ui.selectable_value(&mut self.kind_filter, SearchKindFilter::FoldersOnly, "Folders Only");
                    ui.selectable_value(&mut self.kind_filter, SearchKindFilter::All, "Both");

                    ui.separator();
                    ui.label("Min Size:");
                    for (label, mb) in [("Any", 0u64), ("10 MB+", 10), ("50 MB+", 50), ("250 MB+", 250), ("1 GB+", 1000)] {
                        ui.selectable_value(&mut self.min_size_mb, mb, label);
                    }
                });
            });

        let kind_code = match self.kind_filter {
            SearchKindFilter::All => 0,
            SearchKindFilter::FilesOnly => 1,
            SearchKindFilter::FoldersOnly => 2,
        };
        let key = (self.query.clone(), kind_code, self.min_size_mb);
        if self.cached_version != tree.version || self.cached_key != key {
            self.results = tree.search(
                &self.query,
                self.kind_filter == SearchKindFilter::FilesOnly,
                self.kind_filter == SearchKindFilter::FoldersOnly,
                self.min_size_mb * 1_000_000,
                300,
            );
            self.cached_version = tree.version;
            self.cached_key = key;
        }

        ui.add_space(8.0);
        ui.label(
            RichText::new(format!(
                "Showing top {} matching items across scanned storage (sorted largest first)",
                self.results.len()
            ))
            .size(12.0)
            .color(theme.text_muted),
        );
        ui.add_space(4.0);

        egui::ScrollArea::vertical()
            .id_salt("global_search_results")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for &nid in &self.results {
                    if !tree.is_alive(nid) {
                        continue;
                    }
                    let node = tree.get(nid);
                    let Some(path) = tree.node_path(nid) else {
                        continue;
                    };
                    let is_staged = staged_paths.contains(&path);

                    egui::Frame::new()
                        .fill(if is_staged { theme.accent_soft } else { theme.bg_card })
                        .stroke(Stroke::new(1.0_f32, if is_staged { theme.accent } else { theme.border }))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (icon, _) = kind_badge(node.kind);
                                ui.vertical(|ui| {
                                    ui.set_max_width((ui.available_width() - 320.0).max(200.0));
                                    ui.label(
                                        RichText::new(format!("{icon} {}", node.name))
                                            .size(13.5)
                                            .strong()
                                            .color(theme.text_primary),
                                    )
                                    .on_hover_ui(|ui| {
                                        super::tooltip::show_chart_slice_tooltip(
                                            ui,
                                            tree,
                                            super::sunburst::SliceRole::Node(node.kind),
                                            nid,
                                            &node.name,
                                            node.size,
                                            0,
                                            theme,
                                        );
                                    });
                                    ui.label(
                                        RichText::new(path.to_string_lossy())
                                            .font(font_mono(11.0))
                                            .color(theme.text_muted),
                                    );
                                });

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("Finder").clicked() {
                                        actions::reveal_in_file_manager(&path);
                                    }
                                    if ui.small_button("Move…").clicked() {
                                        if let Some(qi) = actions::queued_item_from_path(path.clone(), nid, Some(node.size)) {
                                            req = PanelRequest::OpenQuickMove {
                                                items: vec![qi],
                                                leave_symlink: false,
                                            };
                                        }
                                    }
                                    if node.kind == NodeKind::Directory
                                        && ui
                                            .small_button("Move & Link…")
                                            .on_hover_text("Move folder to another drive and leave a symlink here")
                                            .clicked()
                                    {
                                        if let Some(qi) = actions::queued_item_from_path(path.clone(), nid, Some(node.size)) {
                                            req = PanelRequest::OpenQuickMove {
                                                items: vec![qi],
                                                leave_symlink: true,
                                            };
                                        }
                                    }
                                    if ui
                                        .small_button(if is_staged { "✓ Staged" } else { "+ Stage" })
                                        .clicked()
                                        && !is_staged
                                    {
                                        req = PanelRequest::StageNode(nid);
                                    }
                                    let jump_target = if node.kind == NodeKind::Directory {
                                        nid
                                    } else {
                                        node.parent
                                    };
                                    if jump_target != NO_NODE && ui.small_button("Chart ↗").clicked() {
                                        req = PanelRequest::DrillInto(ChartFocus::root(jump_target));
                                    }
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(format_bytes(node.size))
                                            .size(13.5)
                                            .strong()
                                            .color(theme.accent),
                                    );
                                });
                            });
                        });
                    ui.add_space(3.0);
                }
            });

        req
    }
}

// ============================================================================
// Tab 2.5: Unused Files & Dormant Folders Discovery Workspace
// ============================================================================

pub struct UnusedWorkspaceState {
    pub query: UnusedQuery,
    pub text_filter: String,
    cached_version: u64,
    cached_query: Option<UnusedQuery>,
    report: Option<UnusedReport>,
}

impl Default for UnusedWorkspaceState {
    fn default() -> Self {
        Self {
            query: UnusedQuery::default(),
            text_filter: String::new(),
            cached_version: 0,
            cached_query: None,
            report: None,
        }
    }
}

impl UnusedWorkspaceState {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        tree: &FileTree,
        theme: &Theme,
        staged_paths: &std::collections::HashSet<PathBuf>,
    ) -> PanelRequest {
        let mut req = PanelRequest::None;

        if self.cached_version != tree.version || self.cached_query != Some(self.query) {
            self.report = Some(unused::discover_unused(tree, self.query));
            self.cached_version = tree.version;
            self.cached_query = Some(self.query);
        }

        let Some(report) = &self.report else {
            return req;
        };

        let needle = self.text_filter.trim().to_ascii_lowercase();
        let visible_entries: Vec<&unused::UnusedEntry> = report
            .entries
            .iter()
            .filter(|e| {
                needle.is_empty()
                    || e.name.to_ascii_lowercase().contains(&needle)
                    || e.path.to_string_lossy().to_ascii_lowercase().contains(&needle)
            })
            .collect();
        let visible_bytes: u64 = visible_entries.iter().map(|e| e.size).sum();

        // Top Summary + Visual 5-Bucket Storage Age Breakdown Card
        egui::Frame::new()
            .fill(theme.bg_panel)
            .stroke(Stroke::new(1.0_f32, theme.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "◷ Discovered {} across {} Unused Files & Dormant Folders",
                                format_bytes(report.total_matching_bytes),
                                format_count(report.total_matching_count as u64)
                            ))
                            .size(15.5)
                            .strong()
                            .color(theme.text_primary),
                        );
                        ui.label(
                            RichText::new(
                                "Combines full-subtree file activity timestamps with macOS LaunchServices last-opened dates. Wholly untouched folders & apps roll up cleanly.",
                            )
                            .size(12.0)
                            .color(theme.text_secondary),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !visible_entries.is_empty() {
                            if ui
                                .button("Stage All Shown")
                                .on_hover_text("Add all currently listed unused items to the bottom Action Queue")
                                .clicked()
                            {
                                let batch: Vec<(PathBuf, NodeId, u64)> = visible_entries
                                    .iter()
                                    .map(|e| (e.path.clone(), e.node_id, e.size))
                                    .collect();
                                req = PanelRequest::StagePaths(batch);
                            }
                            if ui
                                .button("Move / Archive Shown…")
                                .on_hover_text("Relocate all shown unused items to an external archive folder or volume")
                                .clicked()
                            {
                                let items: Vec<QueuedItem> = visible_entries
                                    .iter()
                                    .filter_map(|e| {
                                        actions::queued_item_from_path(
                                            e.path.clone(),
                                            e.node_id,
                                            Some(e.size),
                                        )
                                    })
                                    .collect();
                                if !items.is_empty() {
                                    req = PanelRequest::OpenQuickMove {
                                        items,
                                        leave_symlink: false,
                                    };
                                }
                            }
                        }
                    });
                });

                // 5-Segment Visual Storage Age Distribution Bar
                let dist = &report.age_distribution;
                let dist_total = dist.total();
                if dist_total > 0 {
                    ui.add_space(8.0);
                    let buckets = [
                        ("< 30d Active", dist.active_under_30d, Color32::from_rgb(46, 196, 134), None),
                        ("1–3 mo", dist.days_30_to_90, Color32::from_rgb(56, 189, 248), Some(30u32)),
                        ("3–6 mo", dist.days_90_to_180, Color32::from_rgb(99, 149, 255), Some(90u32)),
                        ("6–12 mo", dist.days_180_to_365, Color32::from_rgb(245, 165, 36), Some(180u32)),
                        ("1+ yr Dormant", dist.over_365d, Color32::from_rgb(239, 95, 95), Some(365u32)),
                    ];

                    let bar_w = ui.available_width();
                    let (bar_rect, _) =
                        ui.allocate_exact_size(Vec2::new(bar_w, 10.0), egui::Sense::hover());
                    ui.painter().rect_filled(
                        bar_rect,
                        CornerRadius::same(5),
                        with_alpha(theme.free_space, 180),
                    );
                    let mut x = bar_rect.left();
                    for (_, bytes, col, _) in &buckets {
                        if *bytes == 0 {
                            continue;
                        }
                        let w = (bar_w * (*bytes as f64 / dist_total as f64) as f32).max(2.0);
                        let seg = egui::Rect::from_min_max(
                            Pos2::new(x, bar_rect.top()),
                            Pos2::new((x + w).min(bar_rect.right()), bar_rect.bottom()),
                        );
                        ui.painter().rect_filled(seg, CornerRadius::same(3), *col);
                        x = seg.right();
                    }

                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Storage Age:").size(11.5).color(theme.text_muted));
                        for (label, bytes, col, jump_days) in buckets {
                            let pct = (bytes as f64 / dist_total as f64) * 100.0;
                            let pill_text =
                                format!("● {label}: {} ({pct:.0}%)", format_bytes(bytes));
                            let resp = ui.add(
                                egui::Button::new(RichText::new(pill_text).size(11.0).color(col))
                                    .frame(jump_days.is_some()),
                            );
                            if let Some(days) = jump_days {
                                if resp
                                    .on_hover_text(format!("Filter unused items >= {days} days old"))
                                    .clicked()
                                {
                                    self.query.min_age_days = days;
                                }
                            }
                        }
                    });
                }

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // Row 1 of filters: Inactivity threshold + Min Size + Sort + Search
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Unused For:").strong().size(12.0));
                    for (label, days) in [
                        ("30d+", 30u32),
                        ("90d+ (3m)", 90),
                        ("180d+ (6m)", 180),
                        ("1 yr+", 365),
                        ("2 yr+", 730),
                    ] {
                        ui.selectable_value(&mut self.query.min_age_days, days, label);
                    }

                    ui.separator();
                    ui.label(RichText::new("Min Size:").strong().size(12.0));
                    for (label, mb) in [
                        ("25 MB+", 25u64),
                        ("100 MB+", 100),
                        ("250 MB+", 250),
                        ("1 GB+", 1000),
                        ("5 GB+", 5000),
                    ] {
                        let target_bytes = mb * 1_000_000;
                        ui.selectable_value(&mut self.query.min_size_bytes, target_bytes, label);
                    }

                    ui.separator();
                    ui.label(RichText::new("Sort:").strong().size(12.0));
                    for s in [
                        UnusedSort::SmartImpact,
                        UnusedSort::LargestFirst,
                        UnusedSort::OldestFirst,
                    ] {
                        ui.selectable_value(&mut self.query.sort, s, s.label());
                    }
                });

                ui.add_space(4.0);

                // Row 2 of filters: Category tabs + quick substring filter
                ui.horizontal_wrapped(|ui| {
                    for f in [
                        UnusedFilter::AllConsolidated,
                        UnusedFilter::FoldersAndProjects,
                        UnusedFilter::FilesOnly,
                        UnusedFilter::InstallersAndArchives,
                        UnusedFilter::Applications,
                        UnusedFilter::MediaAndModels,
                    ] {
                        ui.selectable_value(&mut self.query.filter, f, f.label());
                    }

                    ui.separator();
                    ui.add(
                        egui::TextEdit::singleline(&mut self.text_filter)
                            .hint_text("Filter results by name or path…")
                            .desired_width(210.0),
                    );
                    if !self.text_filter.is_empty() && ui.small_button("✕").clicked() {
                        self.text_filter.clear();
                    }
                });
            });

        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "Showing {} items ({}) inactive for at least {} days",
                visible_entries.len(),
                format_bytes(visible_bytes),
                self.query.min_age_days
            ))
            .size(12.0)
            .color(theme.text_muted),
        );
        ui.add_space(4.0);

        if visible_entries.is_empty() {
            egui::Frame::new()
                .fill(theme.bg_card)
                .stroke(Stroke::new(1.0_f32, theme.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(20))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(
                            "No unused files or dormant folders matched your current age and size thresholds.",
                        )
                        .size(13.5)
                        .strong()
                        .color(theme.text_primary),
                    );
                    ui.label(
                        RichText::new(
                            "Try lowering 'Unused For' (e.g. 90d+ or 30d+) or 'Min Size' (e.g. 25 MB+) above.",
                        )
                        .size(12.0)
                        .color(theme.text_muted),
                    );
                });
            return req;
        }

        egui::ScrollArea::vertical()
            .id_salt("unused_stale_results_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for entry in visible_entries {
                    let is_staged = staged_paths.contains(&entry.path);
                    let age_color = if entry.age_days >= 365 {
                        theme.danger
                    } else if entry.age_days >= 180 {
                        theme.warning
                    } else {
                        theme.accent
                    };

                    egui::Frame::new()
                        .fill(if is_staged {
                            theme.accent_soft
                        } else {
                            theme.bg_card
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_staged {
                                theme.accent
                            } else {
                                theme.border
                            },
                        ))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_max_width((ui.available_width() - 375.0).max(220.0));
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} {}",
                                                entry.category.icon(),
                                                entry.name
                                            ))
                                            .size(13.5)
                                            .strong()
                                            .color(theme.text_primary),
                                        )
                                        .on_hover_ui(|ui| {
                                            super::tooltip::show_path_row_tooltip(
                                                ui,
                                                &entry.path,
                                                &entry.name,
                                                entry.is_dir,
                                                entry.size,
                                                entry.is_dir.then_some(entry.file_count),
                                                entry.last_used_ts,
                                                theme,
                                            );
                                        });
                                        ui.label(
                                            RichText::new(format!(
                                                "[{}]",
                                                entry.category.label()
                                            ))
                                            .size(11.0)
                                            .color(theme.text_secondary),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "• {} ({}: {})",
                                                format_age_ago(entry.last_used_ts, report.now_ts),
                                                entry.signal.label(),
                                                format_date_ymd(entry.last_used_ts)
                                            ))
                                            .size(11.5)
                                            .strong()
                                            .color(age_color),
                                        );
                                        if entry.is_dir && entry.file_count > 0 {
                                            ui.label(
                                                RichText::new(format!(
                                                    "· {} files",
                                                    format_count(entry.file_count as u64)
                                                ))
                                                .size(11.0)
                                                .color(theme.text_muted),
                                            );
                                        }
                                    });

                                    ui.label(
                                        RichText::new(entry.path.to_string_lossy())
                                            .font(font_mono(11.0))
                                            .color(theme.text_muted),
                                    );
                                });

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Finder").clicked() {
                                            actions::reveal_in_file_manager(&entry.path);
                                        }
                                        if ui
                                            .small_button("Trash")
                                            .on_hover_text("Move unused item to macOS Trash")
                                            .clicked()
                                        {
                                            if let Some(qi) = actions::queued_item_from_path(
                                                entry.path.clone(),
                                                entry.node_id,
                                                Some(entry.size),
                                            ) {
                                                req = PanelRequest::OpenQuickConfirm {
                                                    items: vec![qi],
                                                    permanent: false,
                                                };
                                            }
                                        }
                                        if ui
                                            .small_button("Move…")
                                            .on_hover_text("Archive / move to another folder or external drive")
                                            .clicked()
                                        {
                                            if let Some(qi) = actions::queued_item_from_path(
                                                entry.path.clone(),
                                                entry.node_id,
                                                Some(entry.size),
                                            ) {
                                                req = PanelRequest::OpenQuickMove {
                                                    items: vec![qi],
                                                    leave_symlink: false,
                                                };
                                            }
                                        }
                                        if entry.is_dir
                                            && ui
                                                .small_button("Move & Link…")
                                                .on_hover_text(
                                                    "Offload folder to external drive and leave a symlink at original path",
                                                )
                                                .clicked()
                                        {
                                            if let Some(qi) = actions::queued_item_from_path(
                                                entry.path.clone(),
                                                entry.node_id,
                                                Some(entry.size),
                                            ) {
                                                req = PanelRequest::OpenQuickMove {
                                                    items: vec![qi],
                                                    leave_symlink: true,
                                                };
                                            }
                                        }
                                        if ui
                                            .small_button(if is_staged {
                                                "✓ Staged"
                                            } else {
                                                "+ Stage"
                                            })
                                            .clicked()
                                            && !is_staged
                                        {
                                            req = PanelRequest::StageNode(entry.node_id);
                                        }
                                        if tree.is_alive(entry.node_id) {
                                            let jump = if entry.is_dir {
                                                entry.node_id
                                            } else {
                                                tree.get(entry.node_id).parent
                                            };
                                            if jump != NO_NODE
                                                && ui.small_button("Chart ↗").clicked()
                                            {
                                                req =
                                                    PanelRequest::DrillInto(ChartFocus::root(jump));
                                            }
                                        }

                                        ui.add_space(6.0);
                                        ui.label(
                                            RichText::new(format_bytes(entry.size))
                                                .size(13.5)
                                                .strong()
                                                .color(theme.accent),
                                        );
                                    },
                                );
                            });
                        });
                    ui.add_space(3.0);
                }
            });

        req
    }
}

// ============================================================================
// Tab 3: Smart Reclaimable & Dev/AI Bloat Workspace
// ============================================================================

#[derive(Default)]
pub struct ReclaimWorkspaceState {
    pub category_filter: Option<ReclaimCategory>,
    cached_version: u64,
    hits: Vec<ReclaimHit>,
}

impl ReclaimWorkspaceState {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        tree: &FileTree,
        theme: &Theme,
        staged_paths: &std::collections::HashSet<PathBuf>,
    ) -> PanelRequest {
        let mut req = PanelRequest::None;

        if self.cached_version != tree.version {
            self.hits = reclaim::detect_reclaimable(tree);
            self.cached_version = tree.version;
        }

        let total_reclaimable: u64 = self.hits.iter().map(|h| h.size).sum();

        // Top summary & category filter cards
        egui::Frame::new()
            .fill(theme.bg_panel)
            .stroke(Stroke::new(1.0_f32, theme.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "✦ Detected {} in {} Reclaimable / Relocatable Folders",
                                format_bytes(total_reclaimable),
                                self.hits.len()
                            ))
                            .size(15.5)
                            .strong()
                            .color(theme.text_primary),
                        );
                        ui.label(
                            RichText::new(
                                "Build outputs & caches can be trashed safely; AI model stores (.ollama, huggingface, .lmstudio) are ideal for Move & Symlink to an external drive.",
                            )
                            .size(12.0)
                            .color(theme.text_secondary),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button("Stage All Auto-Safe Build & Cache Items")
                            .on_hover_text("Stages non-review Build Artifacts, Caches, and Logs into the Action Queue")
                            .clicked()
                        {
                            let batch: Vec<(PathBuf, NodeId, u64)> = self
                                .hits
                                .iter()
                                .filter(|h| !h.review_recommended && !h.category.prefers_move_symlink())
                                .map(|h| (h.path.clone(), h.node_id, h.size))
                                .collect();
                            if !batch.is_empty() {
                                req = PanelRequest::StagePaths(batch);
                            }
                        }
                    });
                });

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(
                            self.category_filter.is_none(),
                            format!("All ({})", format_bytes(total_reclaimable)),
                        )
                        .clicked()
                    {
                        self.category_filter = None;
                    }
                    for cat in ReclaimCategory::ALL {
                        let cat_bytes: u64 = self
                            .hits
                            .iter()
                            .filter(|h| h.category == cat)
                            .map(|h| h.size)
                            .sum();
                        let label = format!("{} ({})", cat.title(), format_bytes(cat_bytes));
                        if ui
                            .selectable_label(self.category_filter == Some(cat), label)
                            .on_hover_text(cat.guidance())
                            .clicked()
                        {
                            self.category_filter = Some(cat);
                        }
                    }
                });
            });

        ui.add_space(8.0);

        egui::ScrollArea::vertical()
            .id_salt("reclaim_hits_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let visible: Vec<&ReclaimHit> = self
                    .hits
                    .iter()
                    .filter(|h| self.category_filter.is_none_or(|c| h.category == c))
                    .collect();

                if visible.is_empty() {
                    ui.add_space(24.0);
                    ui.label(
                        RichText::new("No matching reclaimable folders >= 4 MB found in the current scan.")
                            .color(theme.text_muted),
                    );
                }

                for hit in visible {
                    let is_staged = staged_paths.contains(&hit.path);
                    egui::Frame::new()
                        .fill(if is_staged { theme.accent_soft } else { theme.bg_card })
                        .stroke(Stroke::new(1.0_f32, if is_staged { theme.accent } else { theme.border }))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_max_width((ui.available_width() - 340.0).max(200.0));
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&hit.label)
                                                .size(13.5)
                                                .strong()
                                                .color(theme.text_primary),
                                        )
                                        .on_hover_ui(|ui| {
                                            super::tooltip::show_chart_slice_tooltip(
                                                ui,
                                                tree,
                                                super::sunburst::SliceRole::Node(NodeKind::Directory),
                                                hit.node_id,
                                                &hit.label,
                                                hit.size,
                                                0,
                                                theme,
                                            );
                                        });
                                        ui.label(
                                            RichText::new(hit.rule_name)
                                                .size(11.5)
                                                .color(theme.accent),
                                        );
                                        if hit.review_recommended {
                                            ui.label(
                                                RichText::new("REVIEW")
                                                    .size(10.5)
                                                    .color(theme.warning),
                                            );
                                        }
                                    });
                                    ui.label(
                                        RichText::new(hit.path.to_string_lossy())
                                            .font(font_mono(11.0))
                                            .color(theme.text_muted),
                                    );
                                });

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("Finder").clicked() {
                                        actions::reveal_in_file_manager(&hit.path);
                                    }
                                    if ui
                                        .small_button("Move & Symlink…")
                                        .on_hover_text("Offload to external drive and leave symlink at original path")
                                        .clicked()
                                    {
                                        if let Some(qi) = actions::queued_item_from_path(
                                            hit.path.clone(),
                                            hit.node_id,
                                            Some(hit.size),
                                        ) {
                                            req = PanelRequest::OpenQuickMove {
                                                items: vec![qi],
                                                leave_symlink: true,
                                            };
                                        }
                                    }
                                    if ui
                                        .small_button(if is_staged { "✓ Staged" } else { "+ Stage" })
                                        .clicked()
                                        && !is_staged
                                    {
                                        req = PanelRequest::StageNode(hit.node_id);
                                    }
                                    if ui.small_button("Chart ↗").clicked() {
                                        req = PanelRequest::DrillInto(ChartFocus::root(hit.node_id));
                                    }
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(format_bytes(hit.size))
                                            .size(13.5)
                                            .strong()
                                            .color(theme.accent),
                                    );
                                });
                            });
                        });
                    ui.add_space(3.0);
                }
            });

        req
    }
}

// ============================================================================
// Tab 4: Exact 3-Stage Duplicate File Finder Workspace
// ============================================================================

pub struct DuplicatesWorkspaceState {
    pub target_roots: Vec<PathBuf>,
    pub min_file_mb: u64,
    pub handle: Option<DuplicateScanHandle>,
    pub seen_version: u64,
    pub groups: Vec<DuplicateGroup>,
}

impl Default for DuplicatesWorkspaceState {
    fn default() -> Self {
        let mut roots = Vec::new();
        if let Some(h) = platform::home_dir() {
            roots.push(h);
        }
        Self {
            target_roots: roots,
            min_file_mb: 1,
            handle: None,
            seen_version: 0,
            groups: Vec::new(),
        }
    }
}

impl DuplicatesWorkspaceState {
    pub fn start_for_roots(&mut self, roots: Vec<PathBuf>) {
        if let Some(old) = &self.handle {
            old.cancel();
        }
        self.target_roots = roots.clone();
        self.groups.clear();
        self.seen_version = 0;
        self.handle = Some(DuplicateScanHandle::start(
            roots,
            DupeScanOptions {
                min_file_bytes: (self.min_file_mb.max(1)) * 1024 * 1024,
            },
        ));
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        tree: Option<&FileTree>,
        theme: &Theme,
    ) -> PanelRequest {
        let mut req = PanelRequest::None;

        if let Some(h) = &self.handle {
            if let Some(updated) = h.snapshot_if_changed(&mut self.seen_version) {
                self.groups = updated;
            }
            if !h.status().finished {
                ui.ctx().request_repaint();
            }
        }

        // Control header
        egui::Frame::new()
            .fill(theme.bg_panel)
            .stroke(Stroke::new(1.0_f32, theme.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("❖ Exact Duplicate Finder").size(15.0).strong());
                    if ui.button("+ Add Folder…").clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            if !self.target_roots.contains(&folder) {
                                self.target_roots.push(folder);
                            }
                        }
                    }
                    if ui.button("Clear Folders").clicked() {
                        self.target_roots.clear();
                    }

                    ui.separator();
                    ui.label("Min File Size:");
                    for (lbl, mb) in [("1 MB+", 1u64), ("5 MB+", 5), ("25 MB+", 25), ("100 MB+", 100)] {
                        ui.selectable_value(&mut self.min_file_mb, mb, lbl);
                    }

                    let is_running = self.handle.as_ref().is_some_and(|h| !h.status().finished);
                    if is_running {
                        if ui.button("⏹ Stop Scan").clicked() {
                            if let Some(h) = &self.handle {
                                h.cancel();
                            }
                        }
                    } else if ui
                        .add_enabled(
                            !self.target_roots.is_empty(),
                            egui::Button::new(
                                RichText::new("▶ Scan Exact Duplicates")
                                    .strong()
                                    .color(Color32::from_rgb(20, 22, 26)),
                            )
                            .fill(theme.accent),
                        )
                        .clicked()
                    {
                        let roots = self.target_roots.clone();
                        self.start_for_roots(roots);
                    }
                });

                if !self.target_roots.is_empty() {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Folders:").size(11.5).color(theme.text_muted));
                        let mut remove_idx = None;
                        for (idx, r) in self.target_roots.iter().enumerate() {
                            if ui
                                .small_button(format!("{} ✕", r.display()))
                                .on_hover_text("Click to remove from duplicate scan")
                                .clicked()
                            {
                                remove_idx = Some(idx);
                            }
                        }
                        if let Some(idx) = remove_idx {
                            self.target_roots.remove(idx);
                        }
                    });
                }

                if let Some(h) = &self.handle {
                    let st = h.status();
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&st.phase).size(12.0).color(theme.text_secondary));
                        ui.label(
                            RichText::new(format!(
                                "·  {} files checked  ·  {:.1}s",
                                format_count(st.files_walked),
                                st.elapsed.as_secs_f32()
                            ))
                            .size(11.5)
                            .color(theme.text_muted),
                        );
                    });
                    if let Some(frac) = st.fraction() {
                        if !st.finished {
                            draw_capacity_meter(ui, ui.available_width().min(480.0), 6.0, frac, theme);
                        }
                    }
                }
            });

        ui.add_space(8.0);

        if !self.groups.is_empty() {
            let total_selected_bytes: u64 = self.groups.iter().map(|g| g.selected_savings()).sum();
            let total_selected_files: usize = self
                .groups
                .iter()
                .map(|g| g.copies.iter().filter(|c| c.selected).count())
                .sum();

            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Auto-Select:").size(12.0).color(theme.text_secondary));
                for (lbl, strat) in [
                    ("Keep Newest", AutoSelectStrategy::KeepNewest),
                    ("Keep Oldest", AutoSelectStrategy::KeepOldest),
                    ("Keep Shortest Path", AutoSelectStrategy::KeepShortestPath),
                    ("Unselect All", AutoSelectStrategy::ClearAll),
                ] {
                    if ui.small_button(lbl).clicked() {
                        for g in &mut self.groups {
                            g.apply_strategy(strat);
                        }
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            total_selected_files > 0,
                            egui::Button::new(
                                RichText::new(format!(
                                    "+ Stage {} Selected Duplicates ({})",
                                    total_selected_files,
                                    format_bytes(total_selected_bytes)
                                ))
                                .strong(),
                            ),
                        )
                        .clicked()
                    {
                        let mut to_stage = Vec::new();
                        for g in &self.groups {
                            for c in &g.copies {
                                if c.selected && !c.locked_in_library {
                                    let nid = tree
                                        .and_then(|t| t.find_node_by_path(&c.path))
                                        .unwrap_or(NO_NODE);
                                    let phys = if c.shares_physical_blocks { 0 } else { g.file_size };
                                    to_stage.push((c.path.clone(), nid, phys));
                                }
                            }
                        }
                        req = PanelRequest::StagePaths(to_stage);
                    }
                });
            });
            ui.add_space(6.0);
        }

        egui::ScrollArea::vertical()
            .id_salt("duplicate_groups_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (gi, group) in self.groups.iter_mut().take(200).enumerate() {
                    egui::Frame::new()
                        .fill(theme.bg_card)
                        .stroke(Stroke::new(1.0_f32, theme.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let sample_name = group
                                    .copies
                                    .first()
                                    .and_then(|c| c.path.file_name())
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| format!("Group #{}", gi + 1));
                                ui.label(
                                    RichText::new(sample_name)
                                        .size(13.5)
                                        .strong()
                                        .color(theme.text_primary),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} each  ·  {} copies  ·  xxh3:{}…",
                                        format_bytes(group.file_size),
                                        group.copies.len(),
                                        &group.digest_hex[..12.min(group.digest_hex.len())]
                                    ))
                                    .size(11.5)
                                    .color(theme.text_muted),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Saves {}",
                                            format_bytes(group.potential_savings())
                                        ))
                                        .size(12.5)
                                        .strong()
                                        .color(theme.accent),
                                    );
                                });
                            });

                            ui.add_space(4.0);
                            for copy in &mut group.copies {
                                ui.horizontal(|ui| {
                                    if copy.locked_in_library {
                                        ui.add_enabled(false, egui::Checkbox::new(&mut false, ""));
                                        ui.label(
                                            RichText::new("LOCKED LIBRARY")
                                                .size(10.0)
                                                .color(theme.warning),
                                        );
                                    } else {
                                        ui.checkbox(&mut copy.selected, "");
                                    }
                                    if copy.shares_physical_blocks {
                                        ui.label(
                                            RichText::new("APFS CLONE (0 B gain)")
                                                .size(10.0)
                                                .color(theme.text_muted),
                                        );
                                    } else if !copy.selected {
                                        ui.label(
                                            RichText::new("KEEP")
                                                .size(10.0)
                                                .strong()
                                                .color(theme.success),
                                        );
                                    }
                                    ui.label(
                                        RichText::new(copy.path.to_string_lossy())
                                            .font(font_mono(11.0))
                                            .color(theme.text_secondary),
                                    );
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if ui.small_button("Finder").clicked() {
                                            actions::reveal_in_file_manager(&copy.path);
                                        }
                                    });
                                });
                            }
                        });
                    ui.add_space(5.0);
                }
            });

        req
    }
}

// ============================================================================
// Tab 5: Embedded Lean 4 Formal Verification & Live Invariant Audit Workspace
// ============================================================================

pub struct ProofsWorkspaceState {
    pub domain_filter: Option<ProofDomain>,
    pub active_source_domain: ProofDomain,
    pub audit: ProofAuditReport,
    pub lake_running: bool,
    pub lake_result: Option<Arc<std::sync::Mutex<Option<Result<String, String>>>>>,
}

impl Default for ProofsWorkspaceState {
    fn default() -> Self {
        Self {
            domain_filter: None,
            active_source_domain: ProofDomain::Safety,
            audit: proofs::run_live_invariant_audit(),
            lake_running: false,
            lake_result: None,
        }
    }
}

impl ProofsWorkspaceState {
    pub fn show(&mut self, ui: &mut Ui, theme: &Theme) {
        if self.lake_running {
            ui.ctx().request_repaint();
            if let Some(slot) = &self.lake_result {
                if slot.lock().unwrap().is_some() {
                    self.lake_running = false;
                }
            }
        }

        // Top Formal Verification Banner & Live Audit Summary
        egui::Frame::new()
            .fill(theme.bg_panel)
            .stroke(Stroke::new(1.2_f32, theme.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let text_max_w = (ui.available_width() - 370.0).max(260.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(text_max_w);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "◈ Lean 4 Formal Verification Suite ({} Theorems)",
                                    proofs::THEOREMS.len()
                                ))
                                .size(15.5)
                                .strong()
                                .color(theme.text_primary),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{} · 0 sorry · 0 custom axioms",
                                    proofs::LEAN_TOOLCHAIN.trim()
                                ))
                                .font(font_mono(11.0))
                                .color(theme.success),
                            );
                        });
                        ui.label(
                            RichText::new(
                                "Safety guardrails, cross-volume Move & Symlink byte conservation, APFS clone deduplication, and unused subtree pruning are formally proved in Lean 4 and embedded in this build.",
                            )
                            .size(12.0)
                            .color(theme.text_secondary),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let has_lake = proofs::find_lake_binary().is_some();
                        if self.lake_running {
                            ui.label(
                                RichText::new("⚙ Running Lean 4 kernel (lake build)…")
                                    .size(12.0)
                                    .color(theme.accent),
                            );
                        } else if ui
                            .add_enabled(
                                has_lake,
                                egui::Button::new("⚙ Verify with Lean 4 Kernel (lake)"),
                            )
                            .on_hover_text(if has_lake {
                                "Stages embedded .lean modules and executes 'lake build' with the local Lean 4 kernel"
                            } else {
                                "Install elan/lake locally to run the external Lean 4 kernel directly from the app"
                            })
                            .clicked()
                        {
                            let slot = Arc::new(std::sync::Mutex::new(None));
                            let slot_bg = slot.clone();
                            self.lake_result = Some(slot);
                            self.lake_running = true;
                            std::thread::Builder::new()
                                .name("inodelens-lake-verify".into())
                                .spawn(move || {
                                    let res = proofs::run_lean_kernel_verification();
                                    *slot_bg.lock().unwrap() = Some(res);
                                })
                                .ok();
                        }

                        if ui
                            .button("↻ Re-Run Invariant Audit")
                            .on_hover_text("Re-executes live Rust invariant checks mirroring the 4 Lean 4 modules")
                            .clicked()
                        {
                            self.audit = proofs::run_live_invariant_audit();
                        }
                    });
                });

                ui.add_space(8.0);
                // Live Invariant Self-Audit Status Strip
                ui.horizontal_wrapped(|ui| {
                    let badge_col = if self.audit.all_passed {
                        theme.success
                    } else {
                        theme.danger
                    };
                    ui.label(
                        RichText::new(format!(
                            "● Live Invariant Audit: {}/{} PASS ({} µs)",
                            self.audit.checks.iter().filter(|c| c.passed).count(),
                            self.audit.checks.len(),
                            self.audit.elapsed_micros
                        ))
                        .size(11.8)
                        .strong()
                        .color(badge_col),
                    );
                    for chk in &self.audit.checks {
                        let mark = if chk.passed { "●" } else { "✕" };
                        let short = chk.name.split(':').next().unwrap_or(chk.name);
                        ui.label(
                            RichText::new(format!("· {mark} {short}"))
                                .size(11.2)
                                .color(if chk.passed {
                                    theme.text_secondary
                                } else {
                                    theme.danger
                                }),
                        )
                        .on_hover_text(&chk.detail);
                    }
                });

                if let Some(slot) = &self.lake_result {
                    if let Some(res) = &*slot.lock().unwrap() {
                        ui.add_space(6.0);
                        match res {
                            Ok(msg) => {
                                ui.colored_label(theme.success, format!("✓ {msg}"));
                            }
                            Err(err) => {
                                ui.colored_label(theme.warning, err);
                            }
                        }
                    }
                }

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // Proof Domain Filter Pills
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Proof Domain:").strong().size(12.0));
                    if ui
                        .selectable_label(
                            self.domain_filter.is_none(),
                            format!("All Theorems ({})", proofs::THEOREMS.len()),
                        )
                        .clicked()
                    {
                        self.domain_filter = None;
                    }
                    for dom in ProofDomain::ALL {
                        let cnt = proofs::THEOREMS.iter().filter(|t| t.domain == dom).count();
                        if ui
                            .selectable_label(
                                self.domain_filter == Some(dom),
                                format!("{} ({cnt})", dom.title()),
                            )
                            .clicked()
                        {
                            self.domain_filter = Some(dom);
                            self.active_source_domain = dom;
                        }
                    }
                });
            });

        ui.add_space(8.0);

        // Two-Column Split: Left = Verified Theorem Cards | Right = Embedded Lean 4 Source Viewer
        let avail = ui.available_rect_before_wrap();
        let left_w = (avail.width() * 0.50).clamp(320.0, 680.0);
        let left_rect = egui::Rect::from_min_max(
            avail.min,
            Pos2::new(avail.left() + left_w - 5.0, avail.bottom()),
        );
        let right_rect = egui::Rect::from_min_max(
            Pos2::new(left_rect.right() + 10.0, avail.top()),
            avail.max,
        );

        // Left Column: Scrollable Theorem Catalog
        let mut left_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(left_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        egui::ScrollArea::vertical()
            .id_salt("lean4_theorem_catalog_scroll")
            .auto_shrink([false, false])
            .show(&mut left_ui, |ui| {
                for thm in proofs::THEOREMS
                    .iter()
                    .filter(|t| self.domain_filter.is_none_or(|d| d == t.domain))
                {
                    let is_active_mod = self.active_source_domain == thm.domain;
                    let resp = egui::Frame::new()
                        .fill(theme.bg_card)
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_active_mod {
                                with_alpha(theme.accent, 140)
                            } else {
                                theme.border
                            },
                        ))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("●")
                                        .size(11.5)
                                        .strong()
                                        .color(theme.success),
                                );
                                ui.label(
                                    RichText::new(thm.name)
                                        .font(font_mono(12.2))
                                        .strong()
                                        .color(theme.text_primary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button(thm.domain.lean_file())
                                            .on_hover_text("Inspect this Lean 4 module on the right")
                                            .clicked()
                                        {
                                            self.active_source_domain = thm.domain;
                                        }
                                        ui.label(
                                            RichText::new(thm.domain.rust_module())
                                                .font(font_mono(10.5))
                                                .color(theme.accent),
                                        );
                                    },
                                );
                            });
                            ui.label(
                                RichText::new(thm.guarantee)
                                    .size(11.8)
                                    .color(theme.text_secondary),
                            );
                        })
                        .response;

                    if resp.clicked() {
                        self.active_source_domain = thm.domain;
                    }
                    ui.add_space(4.0);
                }
            });

        // Right Column: Embedded Lean 4 Module Source Code Viewer
        let mut right_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(right_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        egui::Frame::new()
            .fill(theme.bg_panel)
            .stroke(Stroke::new(1.0_f32, theme.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::same(10))
            .show(&mut right_ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for dom in ProofDomain::ALL {
                        let short_file = dom
                            .lean_file()
                            .rsplit('/')
                            .next()
                            .unwrap_or(dom.lean_file());
                        ui.selectable_value(&mut self.active_source_domain, dom, short_file);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Copy .lean").clicked() {
                            ui.ctx()
                                .copy_text(self.active_source_domain.lean_source().to_string());
                        }
                    });
                });

                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "proofs/{}  →  Verifies {}",
                        self.active_source_domain.lean_file(),
                        self.active_source_domain.rust_module()
                    ))
                    .font(font_mono(11.0))
                    .color(theme.text_muted),
                );
                ui.separator();

                let src_text = self.active_source_domain.lean_source();
                egui::ScrollArea::both()
                    .id_salt(("lean4_embedded_source_scroll", self.active_source_domain.slug()))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(src_text)
                                .font(font_mono(11.2))
                                .color(theme.text_primary),
                        );
                    });
            });

        ui.allocate_rect(avail, egui::Sense::hover());
    }
}

// ============================================================================
// Context Menu & Storage Action Modals (Move, Move & Symlink, Trash, Delete)
// ============================================================================

#[derive(Clone, Debug)]
pub struct ContextMenuPopup {
    pub node: NodeId,
    pub pos: Pos2,
}

pub fn show_node_context_menu(
    ctx: &egui::Context,
    popup: &mut Option<ContextMenuPopup>,
    tree: &FileTree,
    theme: &Theme,
) -> PanelRequest {
    let mut req = PanelRequest::None;
    let Some(current) = popup.clone() else {
        return req;
    };
    if !tree.is_alive(current.node) {
        *popup = None;
        return req;
    }

    let node = tree.get(current.node);
    let path_opt = tree.node_path(current.node);
    let mut close_menu = false;

    let area_resp = egui::Area::new(Id::new("inodelens_node_ctx_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(current.pos)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(theme.bg_elevated)
                .stroke(Stroke::new(1.0_f32, theme.border_strong))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_min_width(240.0);
                    ui.set_max_width(300.0);
                    ui.label(
                        RichText::new(format!("{}  ({})", node.name, format_bytes(node.size)))
                            .size(12.5)
                            .strong()
                            .color(theme.text_primary),
                    );
                    if let Some(p) = &path_opt {
                        let verdict = SafetyPolicy::system_default().evaluate(p);
                        match verdict {
                            SafetyVerdict::Forbidden(why) => {
                                ui.colored_label(theme.danger, format!("🔒 Protected: {why}"));
                            }
                            SafetyVerdict::Caution(_) => {
                                ui.colored_label(theme.warning, "⚠ System/App path — use care");
                            }
                            SafetyVerdict::Safe => {}
                        }
                    }
                    ui.separator();

                    let has_kids = node.first_child != NO_NODE;
                    if node.kind.can_drill_down(has_kids) && ui.button("🔍 Open / Zoom Into Folder").clicked() {
                        req = PanelRequest::DrillInto(ChartFocus::root(current.node));
                        close_menu = true;
                    }
                    if node.kind == NodeKind::SmallFiles
                        && node.is_expandable()
                        && ui.button("📂 Expand Folded Files").clicked()
                    {
                        req = PanelRequest::ExpandSmall(current.node);
                        close_menu = true;
                    }

                    if let Some(path) = &path_opt {
                        if node.kind.is_actionable() {
                            if ui.button("➕ Stage in Action Queue").clicked() {
                                req = PanelRequest::StageNode(current.node);
                                close_menu = true;
                            }
                            if ui.button("📦 Move / Relocate To…").clicked() {
                                if let Some(qi) = actions::queued_item_from_path(
                                    path.clone(),
                                    current.node,
                                    Some(node.size),
                                ) {
                                    req = PanelRequest::OpenQuickMove {
                                        items: vec![qi],
                                        leave_symlink: false,
                                    };
                                }
                                close_menu = true;
                            }
                            if ui
                                .button("🔗 Move & Leave Symlink Here…")
                                .on_hover_text("Move to another drive/folder and leave a symlink at original path")
                                .clicked()
                            {
                                if let Some(qi) = actions::queued_item_from_path(
                                    path.clone(),
                                    current.node,
                                    Some(node.size),
                                ) {
                                    req = PanelRequest::OpenQuickMove {
                                        items: vec![qi],
                                        leave_symlink: true,
                                    };
                                }
                                close_menu = true;
                            }
                            ui.separator();
                            if ui.button("🗑 Move to Trash").clicked() {
                                if let Some(qi) = actions::queued_item_from_path(
                                    path.clone(),
                                    current.node,
                                    Some(node.size),
                                ) {
                                    req = PanelRequest::OpenQuickConfirm {
                                        items: vec![qi],
                                        permanent: false,
                                    };
                                }
                                close_menu = true;
                            }
                            if ui
                                .button(RichText::new("✕ Delete Permanently…").color(theme.danger))
                                .clicked()
                            {
                                if let Some(qi) = actions::queued_item_from_path(
                                    path.clone(),
                                    current.node,
                                    Some(node.size),
                                ) {
                                    req = PanelRequest::OpenQuickConfirm {
                                        items: vec![qi],
                                        permanent: true,
                                    };
                                }
                                close_menu = true;
                            }
                            ui.separator();
                        }

                        if matches!(node.kind, NodeKind::Directory | NodeKind::VolumeRoot)
                            && ui.button("❖ Find Duplicates Inside").clicked()
                        {
                            req = PanelRequest::ScanDuplicatesAt(path.clone());
                            close_menu = true;
                        }
                        if ui.button("📂 Reveal in Finder").clicked() {
                            actions::reveal_in_file_manager(path);
                            close_menu = true;
                        }
                        if ui.button("⌨ Open in Terminal").clicked() {
                            actions::open_in_terminal(path);
                            close_menu = true;
                        }
                    }
                });
        });

    if close_menu
        || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        || (ctx.input(|i| i.pointer.any_pressed())
            && !ctx
                .input(|i| i.pointer.interact_pos())
                .is_some_and(|p| area_resp.response.rect.contains(p)))
    {
        *popup = None;
    }

    req
}

#[derive(Clone, Debug)]
pub enum ActiveModal {
    ReviewQueue,
    ConfigureMove {
        items: Vec<QueuedItem>,
        dest_dir: String,
        leave_symlink: bool,
        conflict: ConflictPolicy,
        from_queue: bool,
        validation_error: Option<String>,
    },
    ConfirmDelete {
        items: Vec<QueuedItem>,
        permanent: bool,
        from_queue: bool,
    },
    RunningJob {
        title: String,
        progress: Arc<ActionJobProgress>,
        clear_queue_on_finish: bool,
    },
}

/// Renders the persistent bottom Action Queue dock when items are staged.
pub fn show_bottom_action_dock(
    ui: &mut Ui,
    queue: &mut Vec<QueuedItem>,
    modal: &mut Option<ActiveModal>,
    volumes: &[DiscoveredVolume],
    theme: &Theme,
) {
    let total_bytes: u64 = queue.iter().map(|i| i.size).sum();
    let caution_count = queue.iter().filter(|i| i.verdict.is_caution()).count();

    egui::Frame::new()
        .fill(theme.bg_panel)
        .stroke(Stroke::new(1.5_f32, theme.accent))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(14, 9))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "📋 {} Staged  ·  {}",
                        queue.len(),
                        format_bytes(total_bytes)
                    ))
                    .size(13.5)
                    .strong()
                    .color(theme.text_primary),
                );
                if caution_count > 0 {
                    ui.label(
                        RichText::new(format!("({caution_count} caution)"))
                            .size(11.5)
                            .color(theme.warning),
                    );
                }

                if ui.small_button("Review List").clicked() {
                    *modal = Some(ActiveModal::ReviewQueue);
                }
                if ui.small_button("Clear").clicked() {
                    queue.clear();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .button(RichText::new("✕ Delete…").color(theme.danger))
                        .clicked()
                    {
                        *modal = Some(ActiveModal::ConfirmDelete {
                            items: queue.clone(),
                            permanent: true,
                            from_queue: true,
                        });
                    }
                    if ui.button("🗑 Move to Trash").clicked() {
                        *modal = Some(ActiveModal::ConfirmDelete {
                            items: queue.clone(),
                            permanent: false,
                            from_queue: true,
                        });
                    }

                    let default_dest = suggest_default_move_destination(volumes);
                    if ui
                        .button("🔗 Move & Symlink…")
                        .on_hover_text("Relocate to another folder/drive and leave symlinks at original paths")
                        .clicked()
                    {
                        *modal = Some(ActiveModal::ConfigureMove {
                            items: queue.clone(),
                            dest_dir: default_dest.clone(),
                            leave_symlink: true,
                            conflict: ConflictPolicy::Rename,
                            from_queue: true,
                            validation_error: None,
                        });
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("📦 Move / Relocate…")
                                    .strong()
                                    .color(Color32::from_rgb(20, 22, 26)),
                            )
                            .fill(theme.accent),
                        )
                        .clicked()
                    {
                        *modal = Some(ActiveModal::ConfigureMove {
                            items: queue.clone(),
                            dest_dir: default_dest,
                            leave_symlink: false,
                            conflict: ConflictPolicy::Rename,
                            from_queue: true,
                            validation_error: None,
                        });
                    }
                });
            });
        });
}

pub fn suggest_default_move_destination(volumes: &[DiscoveredVolume]) -> String {
    if let Some(ext) = volumes.iter().find(|v| !v.is_boot) {
        return ext.mount_point.join("Relocated Storage").to_string_lossy().into_owned();
    }
    if let Some(home) = platform::home_dir() {
        return home.join("Relocated Storage").to_string_lossy().into_owned();
    }
    String::new()
}

/// Renders whichever modal dialog is active (Review Queue, Move/Symlink configuration, Delete/Trash confirmation, or Live Job Progress).
pub fn show_active_modal(
    ctx: &egui::Context,
    modal: &mut Option<ActiveModal>,
    queue: &mut Vec<QueuedItem>,
    volumes: &[DiscoveredVolume],
    theme: &Theme,
) {
    let Some(mut state) = modal.take() else {
        return;
    };
    let mut keep_open = true;
    let mut next_modal: Option<ActiveModal> = None;

    match &mut state {
        ActiveModal::ReviewQueue => {
            egui::Window::new("Staged Storage Action Queue")
                .collapsible(false)
                .resizable(true)
                .default_width(640.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new("Review staged items before moving, symlinking, trashing, or deleting.")
                            .size(12.5)
                            .color(theme.text_secondary),
                    );
                    ui.add_space(6.0);
                    let mut remove_idx = None;
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for (idx, item) in queue.iter().enumerate() {
                            ui.horizontal(|ui| {
                                if ui.small_button("✕").clicked() {
                                    remove_idx = Some(idx);
                                }
                                ui.label(RichText::new(&item.name).strong());
                                if let SafetyVerdict::Caution(_) = &item.verdict {
                                    ui.colored_label(theme.warning, "⚠ Caution");
                                }
                                ui.label(
                                    RichText::new(item.path.to_string_lossy())
                                        .font(font_mono(11.0))
                                        .color(theme.text_muted),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format_bytes(item.size)).color(theme.accent));
                                });
                            });
                        }
                    });
                    if let Some(i) = remove_idx {
                        queue.remove(i);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Clear All").clicked() {
                            queue.clear();
                            keep_open = false;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Done").clicked() {
                                keep_open = false;
                            }
                        });
                    });
                });
        }

        ActiveModal::ConfigureMove {
            items,
            dest_dir,
            leave_symlink,
            conflict,
            from_queue,
            validation_error,
        } => {
            let total_bytes: u64 = items.iter().map(|i| i.size).sum();
            egui::Window::new("Move / Relocate Storage")
                .collapsible(false)
                .resizable(false)
                .default_width(580.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(format!(
                            "Relocating {} item(s) totaling {}",
                            items.len(),
                            format_bytes(total_bytes)
                        ))
                        .size(14.0)
                        .strong(),
                    );
                    ui.add_space(6.0);

                    ui.label(RichText::new("Destination Folder:").strong());
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(dest_dir)
                                .hint_text("/Volumes/ExternalDrive/Folder…")
                                .desired_width(430.0),
                        );
                        if ui.button("Browse…").clicked() {
                            if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                *dest_dir = folder.to_string_lossy().into_owned();
                                *validation_error = None;
                            }
                        }
                    });

                    // Quick-select buttons for mounted volumes
                    if !volumes.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new("Quick Drives:").size(11.5).color(theme.text_muted));
                            for v in volumes {
                                let label = format!("{} ({} free)", v.name, format_bytes(v.available_bytes));
                                if ui.small_button(label).clicked() {
                                    *dest_dir = v
                                        .mount_point
                                        .join("Relocated Storage")
                                        .to_string_lossy()
                                        .into_owned();
                                    *validation_error = None;
                                }
                            }
                        });
                    }

                    // Live destination free-space verification (prefer matched mounted volume entry, then statfs)
                    let dest_path = PathBuf::from(dest_dir.trim());
                    let matched_vol_avail = volumes
                        .iter()
                        .filter(|v| dest_path.starts_with(&v.mount_point))
                        .max_by_key(|v| v.mount_point.as_os_str().len())
                        .map(|v| v.available_bytes);
                    let resolved_avail = matched_vol_avail.or_else(|| {
                        existing_ancestor(&dest_path)
                            .and_then(|probe| platform::query_volume_space(&probe).map(|(_, a)| a))
                    });
                    if let Some(avail) = resolved_avail {
                        let enough = avail >= total_bytes;
                        ui.colored_label(
                            if enough { theme.success } else { theme.danger },
                            format!(
                                "Target volume available space: {}  (required: {})",
                                format_bytes(avail),
                                format_bytes(total_bytes)
                            ),
                        );
                    }

                    ui.add_space(8.0);
                    ui.checkbox(
                        leave_symlink,
                        RichText::new("🔗 Leave symlink at original path (apps & scripts keep working transparently)")
                            .strong(),
                    );
                    ui.label(
                        RichText::new(
                            "● Lean 4 verified: validateMove_no_self_or_descendant_cycle · cross_volume_relocation_conserves_used_bytes",
                        )
                        .font(font_mono(10.5))
                        .color(theme.success),
                    );

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("If destination item exists:");
                        for pol in [ConflictPolicy::Rename, ConflictPolicy::Skip, ConflictPolicy::Overwrite] {
                            ui.selectable_value(conflict, pol, pol.label());
                        }
                    });

                    let cautions: Vec<&QueuedItem> =
                        items.iter().filter(|i| i.verdict.is_caution()).collect();
                    if !cautions.is_empty() {
                        ui.add_space(6.0);
                        ui.colored_label(
                            theme.warning,
                            format!(
                                "⚠ {} item(s) reside in Library/config paths — 'Leave symlink' is recommended if apps expect them.",
                                cautions.len()
                            ),
                        );
                    }

                    if let Some(err) = validation_error {
                        ui.add_space(4.0);
                        ui.colored_label(theme.danger, format!("Error: {err}"));
                    }

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(
                            "● Lean 4 verified guardrails: forbidden_subtree_downward_closed · forbidden_subtree_upward_closed",
                        )
                        .font(font_mono(10.5))
                        .color(theme.success),
                    );
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let action_txt = if *leave_symlink {
                                "▶ Move & Create Symlink"
                            } else {
                                "▶ Move Storage Now"
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(action_txt)
                                            .strong()
                                            .color(Color32::from_rgb(20, 22, 26)),
                                    )
                                    .fill(theme.accent),
                                )
                                .clicked()
                            {
                                let policy = SafetyPolicy::system_default();
                                let trimmed = PathBuf::from(dest_dir.trim());
                                let mut first_err = None;
                                if dest_dir.trim().is_empty() {
                                    first_err = Some("Please choose a destination folder.".to_string());
                                } else {
                                    for it in items.iter() {
                                        if let Err(e) = policy.validate_move(&it.path, &trimmed) {
                                            first_err = Some(e);
                                            break;
                                        }
                                    }
                                }

                                if let Some(e) = first_err {
                                    *validation_error = Some(e);
                                } else {
                                    let op = StorageOperation::Move {
                                        dest_dir: trimmed,
                                        leave_symlink: *leave_symlink,
                                        conflict: *conflict,
                                    };
                                    let title = op.verb().to_string();
                                    let prog = actions::start_action_job(items.clone(), op);
                                    next_modal = Some(ActiveModal::RunningJob {
                                        title,
                                        progress: prog,
                                        clear_queue_on_finish: *from_queue,
                                    });
                                    keep_open = false;
                                }
                            }
                        });
                    });
                });
        }

        ActiveModal::ConfirmDelete {
            items,
            permanent,
            from_queue,
        } => {
            let total_bytes: u64 = items.iter().map(|i| i.size).sum();
            let win_title = if *permanent {
                "Confirm Permanent Deletion"
            } else {
                "Confirm Move to Trash"
            };
            egui::Window::new(win_title)
                .collapsible(false)
                .resizable(false)
                .default_width(540.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(if *permanent {
                            format!(
                                "Permanently delete {} item(s) ({})? This cannot be undone.",
                                items.len(),
                                format_bytes(total_bytes)
                            )
                        } else {
                            format!(
                                "Move {} item(s) ({}) to the macOS Trash?",
                                items.len(),
                                format_bytes(total_bytes)
                            )
                        })
                        .size(13.5)
                        .strong()
                        .color(if *permanent { theme.danger } else { theme.text_primary }),
                    );

                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(210.0).show(ui, |ui| {
                        for it in items.iter() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&it.name).strong());
                                if let SafetyVerdict::Caution(why) = &it.verdict {
                                    ui.colored_label(theme.warning, format!("⚠ {why}"));
                                } else if let SafetyVerdict::Forbidden(why) = &it.verdict {
                                    ui.colored_label(theme.danger, format!("🔒 Refused: {why}"));
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(format_bytes(it.size));
                                });
                            });
                        }
                    });

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(
                            "● Lean 4 verified guardrails: forbidden_subtree_downward_closed · forbidden_subtree_upward_closed",
                        )
                        .font(font_mono(10.5))
                        .color(theme.success),
                    );
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            keep_open = false;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let btn_color = if *permanent { theme.danger } else { theme.accent };
                            let btn_label = if *permanent {
                                "✕ Delete Permanently"
                            } else {
                                "🗑 Move to Trash"
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(btn_label).strong().color(Color32::WHITE),
                                    )
                                    .fill(btn_color),
                                )
                                .clicked()
                            {
                                let op = if *permanent {
                                    StorageOperation::PermanentDelete
                                } else {
                                    StorageOperation::MoveToTrash
                                };
                                let title = op.verb().to_string();
                                let prog = actions::start_action_job(items.clone(), op);
                                next_modal = Some(ActiveModal::RunningJob {
                                    title,
                                    progress: prog,
                                    clear_queue_on_finish: *from_queue,
                                });
                                keep_open = false;
                            }
                        });
                    });
                });
        }

        ActiveModal::RunningJob {
            title,
            progress,
            clear_queue_on_finish,
        } => {
            let finished = progress.is_finished();
            if !finished {
                ctx.request_repaint();
            }
            egui::Window::new(title.as_str())
                .collapsible(false)
                .resizable(false)
                .default_width(520.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    let frac = progress.fraction();
                    let phase = progress.phase_label.lock().unwrap().clone();
                    let cur = progress.current_item.lock().unwrap().clone();
                    let done_items = progress.completed_items.load(Ordering::Relaxed);
                    let tot_items = progress.total_items.load(Ordering::Relaxed);
                    let affected = progress.bytes_affected.load(Ordering::Relaxed);

                    if !finished {
                        ui.label(RichText::new(format!("{phase} ({done_items}/{tot_items})")).strong());
                        draw_capacity_meter(ui, 480.0, 10.0, frac, theme);
                        if !cur.is_empty() {
                            let fit = truncate_text(ui.painter(), &cur, &font_mono(11.0), 475.0);
                            ui.label(RichText::new(fit).font(font_mono(11.0)).color(theme.text_muted));
                        }
                        ui.add_space(8.0);
                        if ui.button("⏹ Cancel").clicked() {
                            progress.cancel();
                        }
                    } else {
                        let errs = progress.errors.lock().unwrap().clone();
                        if errs.is_empty() {
                            ui.colored_label(
                                theme.success,
                                format!("✓ Completed — {} processed cleanly.", format_bytes(affected)),
                            );
                        } else {
                            ui.colored_label(
                                theme.warning,
                                format!(
                                    "Finished with {} warning/error(s) ({} processed):",
                                    errs.len(),
                                    format_bytes(affected)
                                ),
                            );
                            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                                for e in &errs {
                                    ui.colored_label(theme.danger, e);
                                }
                            });
                        }
                        ui.add_space(8.0);
                        if ui.button("Done").clicked() {
                            if *clear_queue_on_finish && errs.is_empty() {
                                queue.clear();
                            }
                            keep_open = false;
                        }
                    }
                });
        }
    }

    if let Some(nm) = next_modal {
        *modal = Some(nm);
    } else if keep_open {
        *modal = Some(state);
    }
}

fn existing_ancestor(path: &Path) -> Option<PathBuf> {
    let mut cur = Some(path);
    while let Some(p) = cur {
        if p.exists() {
            return Some(p.to_path_buf());
        }
        cur = p.parent();
    }
    None
}
