//! Main `InodeLensApp` window, top breadcrumb/navigation bar, workspace tab router,
//! live scanner synchronization, and live `FileTree` updates on Move / Symlink / Trash / Delete.

pub mod home;
pub mod panels;
pub mod screenshots;
pub mod sunburst;
pub mod theme;
pub mod tooltip;
pub mod treemap;

use crate::actions::{self, CompletedEffect, QueuedItem};
use crate::model::{format_bytes, format_count, NodeId, NO_NODE};
use crate::platform::{self, DiscoveredVolume};
use crate::safety::SafetyPolicy;
use crate::scanner::{self, ScanSession, ScanTarget};
use eframe::egui::{self, CornerRadius, RichText, Stroke, Vec2};
use home::HomeAction;
use panels::{
    ActiveModal, ContextMenuPopup, DuplicatesWorkspaceState, PanelRequest, ProofsWorkspaceState,
    ReclaimWorkspaceState, SearchWorkspaceState, UnusedWorkspaceState,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use sunburst::{ChartFocus, ChartInteraction, SunburstState};
use theme::Theme;
use treemap::TreemapState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartMode {
    Sunburst,
    Treemap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceTab {
    Explorer,
    SearchAndTop,
    UnusedAndStale,
    ReclaimableBloat,
    Duplicates,
    FormalProofs,
}

pub struct InodeLensApp {
    theme: Theme,
    theme_applied: Option<bool>,
    volumes: Vec<DiscoveredVolume>,
    session: Option<ScanSession>,
    active_tab: WorkspaceTab,
    chart_mode: ChartMode,
    sunburst_rings: usize,
    treemap_depth: usize,
    focus: ChartFocus,
    back_stack: Vec<ChartFocus>,
    forward_stack: Vec<ChartFocus>,
    sunburst: SunburstState,
    treemap: TreemapState,
    list_hovered_node: Option<NodeId>,
    show_extension_summary: bool,
    search_ws: SearchWorkspaceState,
    unused_ws: UnusedWorkspaceState,
    reclaim_ws: ReclaimWorkspaceState,
    dupes_ws: DuplicatesWorkspaceState,
    proofs_ws: ProofsWorkspaceState,
    action_queue: Vec<QueuedItem>,
    context_menu: Option<ContextMenuPopup>,
    active_modal: Option<ActiveModal>,
}

impl InodeLensApp {
    pub fn new(_cc: &eframe::CreationContext<'_>, initial_target: Option<ScanTarget>) -> Self {
        let volumes = platform::discover_volumes();
        let mut app = Self {
            theme: Theme::slate_dark(),
            theme_applied: None,
            volumes,
            session: None,
            active_tab: WorkspaceTab::Explorer,
            chart_mode: ChartMode::Sunburst,
            sunburst_rings: 5,
            treemap_depth: 2,
            focus: ChartFocus::root(0),
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            sunburst: SunburstState::default(),
            treemap: TreemapState::default(),
            list_hovered_node: None,
            show_extension_summary: false,
            search_ws: SearchWorkspaceState::default(),
            unused_ws: UnusedWorkspaceState::default(),
            reclaim_ws: ReclaimWorkspaceState::default(),
            dupes_ws: DuplicatesWorkspaceState::default(),
            proofs_ws: ProofsWorkspaceState::default(),
            action_queue: Vec::new(),
            context_menu: None,
            active_modal: None,
        };
        if let Some(target) = initial_target {
            app.launch_scan(target);
        }
        app
    }

    fn launch_scan(&mut self, target: ScanTarget) {
        if let Some(prev) = &self.session {
            prev.progress.cancel();
        }
        self.session = Some(scanner::start_scan(target));
        self.focus = ChartFocus::root(0);
        self.back_stack.clear();
        self.forward_stack.clear();
        self.sunburst.invalidate();
        self.treemap.invalidate();
        self.active_tab = WorkspaceTab::Explorer;
    }

    fn navigate_to(&mut self, new_focus: ChartFocus) {
        if new_focus != self.focus {
            self.back_stack.push(self.focus);
            self.forward_stack.clear();
            self.focus = new_focus;
        }
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.back_stack.pop() {
            self.forward_stack.push(self.focus);
            self.focus = prev;
        } else if self.focus.skip > 0 {
            self.focus = ChartFocus::root(self.focus.node);
        } else if let Some(sess) = &self.session {
            let parent = {
                let t = sess.tree.read().unwrap();
                if t.is_alive(self.focus.node) {
                    t.get(self.focus.node).parent
                } else {
                    NO_NODE
                }
            };
            if parent != NO_NODE {
                self.focus = ChartFocus::root(parent);
            }
        }
    }

    fn go_forward(&mut self) {
        if let Some(next) = self.forward_stack.pop() {
            self.back_stack.push(self.focus);
            self.focus = next;
        }
    }

    fn stage_node_by_id(&mut self, node_id: NodeId) {
        let Some(sess) = &self.session else {
            return;
        };
        let (path_opt, name, size, is_dir) = {
            let t = sess.tree.read().unwrap();
            if !t.is_alive(node_id) {
                return;
            }
            let n = t.get(node_id);
            if !n.kind.is_actionable() {
                return;
            }
            (
                t.node_path(node_id),
                n.name.to_string(),
                n.size,
                n.kind == crate::model::NodeKind::Directory,
            )
        };
        let Some(path) = path_opt else {
            return;
        };
        if self.action_queue.iter().any(|q| q.path == path) {
            return;
        }
        let verdict = SafetyPolicy::system_default().evaluate(&path);
        if verdict.is_forbidden() {
            return;
        }
        self.action_queue.push(QueuedItem {
            node_id,
            path,
            name,
            size,
            is_dir,
            verdict,
        });
    }

    fn stage_paths_batch(&mut self, entries: Vec<(PathBuf, NodeId, u64)>) {
        let policy = SafetyPolicy::system_default();
        for (path, node_id, size) in entries {
            if self.action_queue.iter().any(|q| q.path == path) {
                continue;
            }
            let verdict = policy.evaluate(&path);
            if verdict.is_forbidden() {
                continue;
            }
            let is_dir = std::fs::symlink_metadata(&path)
                .map(|m| m.file_type().is_dir() && !m.file_type().is_symlink())
                .unwrap_or(false);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            self.action_queue.push(QueuedItem {
                node_id,
                path,
                name,
                size,
                is_dir,
                verdict,
            });
        }
    }

    /// Applies completed background Move / Symlink / Trash / Delete effects directly onto the live `FileTree`.
    fn drain_running_job_effects(&mut self) {
        let drained: Vec<CompletedEffect> = match &self.active_modal {
            Some(ActiveModal::RunningJob { progress, .. }) => progress.drain_effects(),
            _ => Vec::new(),
        };
        if drained.is_empty() {
            return;
        }

        if let Some(sess) = &self.session {
            let mut tree = sess.tree.write().unwrap();
            for eff in &drained {
                match eff {
                    CompletedEffect::Removed { node_id, path, .. } => {
                        let target_id = if *node_id != NO_NODE && tree.is_alive(*node_id) {
                            Some(*node_id)
                        } else {
                            tree.find_node_by_path(path)
                        };
                        if let Some(id) = target_id {
                            tree.detach_node(id, true);
                        }
                        self.action_queue.retain(|q| &q.path != path);
                    }
                    CompletedEffect::Relocated {
                        node_id,
                        src_path,
                        dest_path,
                        left_symlink,
                        ..
                    } => {
                        let target_id = if *node_id != NO_NODE && tree.is_alive(*node_id) {
                            Some(*node_id)
                        } else {
                            tree.find_node_by_path(src_path)
                        };
                        if let Some(id) = target_id {
                            tree.apply_relocation(id, dest_path, *left_symlink);
                        }
                        self.action_queue.retain(|q| &q.path != src_path);
                    }
                }
            }

            // Ensure current chart focus stays on a live ancestor if the viewed folder itself was deleted/moved.
            let mut f_node = self.focus.node;
            while f_node != NO_NODE && !tree.is_alive(f_node) {
                f_node = tree.get(f_node).parent;
            }
            if f_node == NO_NODE {
                self.focus = ChartFocus::root(tree.root);
            } else if f_node != self.focus.node {
                self.focus = ChartFocus::root(f_node);
            }
        }

        // Also purge deleted/moved copies from any active Duplicate Finder groups
        for eff in &drained {
            let affected_path = match eff {
                CompletedEffect::Removed { path, .. } => path,
                CompletedEffect::Relocated { src_path, .. } => src_path,
            };
            for g in &mut self.dupes_ws.groups {
                g.copies.retain(|c| &c.path != affected_path);
            }
            self.dupes_ws.groups.retain(|g| g.copies.len() >= 2);
        }

        self.volumes = platform::discover_volumes();
    }

    fn handle_panel_request(&mut self, req: PanelRequest) {
        match req {
            PanelRequest::None => {}
            PanelRequest::DrillInto(focus) => {
                self.active_tab = WorkspaceTab::Explorer;
                self.navigate_to(focus);
            }
            PanelRequest::ExpandSmall(bucket_id) => {
                if let Some(sess) = &self.session {
                    scanner::expand_small_files_on_disk(&sess.tree, bucket_id);
                }
            }
            PanelRequest::StageNode(nid) => {
                self.stage_node_by_id(nid);
            }
            PanelRequest::StagePaths(batch) => {
                self.stage_paths_batch(batch);
            }
            PanelRequest::OpenQuickMove {
                items,
                leave_symlink,
            } => {
                let dest_dir = panels::suggest_default_move_destination(&self.volumes);
                self.active_modal = Some(ActiveModal::ConfigureMove {
                    items,
                    dest_dir,
                    leave_symlink,
                    conflict: actions::ConflictPolicy::Rename,
                    from_queue: false,
                    validation_error: None,
                });
            }
            PanelRequest::OpenQuickConfirm { items, permanent } => {
                self.active_modal = Some(ActiveModal::ConfirmDelete {
                    items,
                    permanent,
                    from_queue: false,
                });
            }
            PanelRequest::OpenContextMenu { node, pos } => {
                self.context_menu = Some(ContextMenuPopup { node, pos });
            }
            PanelRequest::ScanDuplicatesAt(path) => {
                self.active_tab = WorkspaceTab::Duplicates;
                self.dupes_ws.start_for_roots(vec![path]);
            }
        }
    }

    fn handle_chart_interaction(&mut self, inter: ChartInteraction) {
        match inter {
            ChartInteraction::None => {}
            ChartInteraction::DrillInto(focus) => self.navigate_to(focus),
            ChartInteraction::ZoomOut => self.go_back(),
            ChartInteraction::ExpandSmallBucket(bucket_id) => {
                if let Some(sess) = &self.session {
                    scanner::expand_small_files_on_disk(&sess.tree, bucket_id);
                }
            }
            ChartInteraction::OpenContextMenu { focus_or_node, pos } => {
                self.context_menu = Some(ContextMenuPopup {
                    node: focus_or_node,
                    pos,
                });
            }
        }
    }
}

impl eframe::App for InodeLensApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.theme_applied != Some(self.theme.dark_mode) {
            self.theme.apply_to_ctx(ctx);
            self.theme_applied = Some(self.theme.dark_mode);
        }

        self.drain_running_job_effects();

        // Request smooth repaints while background filesystem scan is active
        if let Some(sess) = &self.session {
            if !sess.progress.is_finished() {
                ctx.request_repaint_after(std::time::Duration::from_millis(33));
            }
        }

        // Keyboard shortcuts (when not typing in a text field)
        if !ctx.wants_keyboard_input() && self.active_modal.is_none() {
            if ctx.input(|i| i.key_pressed(egui::Key::Backspace)) {
                self.go_back();
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) && self.session.is_some() {
                self.active_tab = WorkspaceTab::SearchAndTop;
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::U)) && self.session.is_some() {
                self.active_tab = WorkspaceTab::UnusedAndStale;
            }
        }

        // Top Navigation & Workspace Toolbar
        egui::TopBottomPanel::top("inodelens_top_toolbar")
            .frame(
                egui::Frame::new()
                    .fill(self.theme.bg_panel)
                    .stroke(Stroke::new(1.0_f32, self.theme.border))
                    .inner_margin(egui::Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("⌂ Disks").strong())
                        .on_hover_text("Return to Volume & Whole-Filesystem Launchpad")
                        .clicked()
                    {
                        if let Some(prev) = self.session.take() {
                            prev.progress.cancel();
                        }
                        self.volumes = platform::discover_volumes();
                    }

                    if self.session.is_some() {
                        let can_back = !self.back_stack.is_empty()
                            || self.focus.skip > 0
                            || self.focus.node != 0;
                        if ui
                            .add_enabled(can_back, egui::Button::new("◀"))
                            .on_hover_text("Back / Up (Backspace)")
                            .clicked()
                        {
                            self.go_back();
                        }
                        if ui
                            .add_enabled(!self.forward_stack.is_empty(), egui::Button::new("▶"))
                            .on_hover_text("Forward")
                            .clicked()
                        {
                            self.go_forward();
                        }

                        ui.separator();
                        ui.selectable_value(
                            &mut self.active_tab,
                            WorkspaceTab::Explorer,
                            "◎ Explorer",
                        );
                        ui.selectable_value(
                            &mut self.active_tab,
                            WorkspaceTab::SearchAndTop,
                            "🔎 Search",
                        );
                        ui.selectable_value(
                            &mut self.active_tab,
                            WorkspaceTab::UnusedAndStale,
                            "◷ Unused",
                        );
                        ui.selectable_value(
                            &mut self.active_tab,
                            WorkspaceTab::ReclaimableBloat,
                            "✦ Reclaimable",
                        );
                        ui.selectable_value(
                            &mut self.active_tab,
                            WorkspaceTab::Duplicates,
                            "❖ Duplicates",
                        );
                        ui.selectable_value(
                            &mut self.active_tab,
                            WorkspaceTab::FormalProofs,
                            "◈ Proofs",
                        );
                    } else {
                        ui.separator();
                        ui.selectable_value(&mut self.active_tab, WorkspaceTab::Explorer, "⌂ Storage Volumes");
                        ui.selectable_value(
                            &mut self.active_tab,
                            WorkspaceTab::Duplicates,
                            "❖ Duplicate Finder",
                        );
                        ui.selectable_value(
                            &mut self.active_tab,
                            WorkspaceTab::FormalProofs,
                            "◈ Proofs",
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let theme_icon = if self.theme.dark_mode { "☀ Light" } else { "☾ Dark" };
                        if ui.button(theme_icon).clicked() {
                            self.theme = if self.theme.dark_mode {
                                Theme::warm_light()
                            } else {
                                Theme::slate_dark()
                            };
                        }

                        let mut pending_rescan = None;
                        if let Some(sess) = &self.session {
                            let target_clone = sess.target.clone();
                            let finished = sess.progress.is_finished();
                            if finished {
                                if ui.button("↻ Rescan").clicked() {
                                    pending_rescan = Some(target_clone);
                                }
                            } else if ui.button("⏹ Stop").clicked() {
                                sess.progress.cancel();
                            }

                            let files_cnt = sess.progress.files_scanned.load(Ordering::Relaxed);
                            let bytes_cnt = sess.progress.bytes_scanned.load(Ordering::Relaxed);
                            let status = sess.progress.status();
                            ui.label(
                                RichText::new(format!(
                                    "{status}  ·  {}  ·  {} files",
                                    format_bytes(bytes_cnt),
                                    format_count(files_cnt)
                                ))
                                .size(12.0)
                                .color(if finished {
                                    self.theme.text_secondary
                                } else {
                                    self.theme.accent
                                }),
                            );
                        }
                        if let Some(target) = pending_rescan {
                            self.launch_scan(target);
                        }
                    });
                });
            });

        // Persistent Bottom Action Queue Dock whenever items are staged
        if !self.action_queue.is_empty() {
            egui::TopBottomPanel::bottom("inodelens_bottom_queue_dock")
                .frame(
                    egui::Frame::new()
                        .fill(self.theme.bg_canvas)
                        .inner_margin(egui::Margin::symmetric(14, 8)),
                )
                .show(ctx, |ui| {
                    panels::show_bottom_action_dock(
                        ui,
                        &mut self.action_queue,
                        &mut self.active_modal,
                        &self.volumes,
                        &self.theme,
                    );
                });
        }

        // Main Central Workspace
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(self.theme.bg_canvas)
                    .inner_margin(egui::Margin::same(12)),
            )
            .show(ctx, |ui| {
                if self.session.is_none() {
                    if self.active_tab == WorkspaceTab::Duplicates {
                        let req = self.dupes_ws.show(ui, None, &self.theme);
                        self.handle_panel_request(req);
                    } else if self.active_tab == WorkspaceTab::FormalProofs {
                        self.proofs_ws.show(ui, &self.theme);
                    } else {
                        match home::show_home_launchpad(ui, &self.volumes, &self.theme) {
                            HomeAction::None => {}
                            HomeAction::StartScan(target) => self.launch_scan(target),
                            HomeAction::StartDuplicates(roots) => {
                                self.active_tab = WorkspaceTab::Duplicates;
                                self.dupes_ws.start_for_roots(roots);
                            }
                            HomeAction::OpenFormalProofs => {
                                self.active_tab = WorkspaceTab::FormalProofs;
                            }
                            HomeAction::RefreshVolumes => {
                                self.volumes = platform::discover_volumes();
                            }
                        }
                    }
                    return;
                }

                let shared_tree = self.session.as_ref().unwrap().tree.clone();
                let staged_paths: HashSet<PathBuf> =
                    self.action_queue.iter().map(|q| q.path.clone()).collect();

                match self.active_tab {
                    WorkspaceTab::Explorer => {
                        let chart_action;
                        let panel_req;
                        let mut nav_click: Option<ChartFocus> = None;

                        {
                            let tree = shared_tree.read().unwrap();

                            // Breadcrumb & Chart Style Sub-bar
                            ui.horizontal(|ui| {
                                let chain = tree.ancestry(self.focus.node);
                                for (idx, &nid) in chain.iter().enumerate() {
                                    if idx > 0 {
                                        ui.colored_label(self.theme.text_muted, "›");
                                    }
                                    let is_last = idx + 1 == chain.len() && self.focus.skip == 0;
                                    let label = tree.get(nid).name.to_string();
                                    if ui
                                        .selectable_label(is_last, RichText::new(label).size(12.5))
                                        .clicked()
                                        && !is_last
                                    {
                                        nav_click = Some(ChartFocus::root(nid));
                                    }
                                }
                                if self.focus.skip > 0 {
                                    ui.colored_label(self.theme.text_muted, "›");
                                    let _ = ui.selectable_label(true, "Smaller items");
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        match self.chart_mode {
                                            ChartMode::Sunburst => {
                                                ui.add(
                                                    egui::Slider::new(&mut self.sunburst_rings, 3..=7)
                                                        .text("Rings"),
                                                );
                                            }
                                            ChartMode::Treemap => {
                                                ui.add(
                                                    egui::Slider::new(&mut self.treemap_depth, 1..=3)
                                                        .text("Depth"),
                                                );
                                            }
                                        }
                                        ui.separator();
                                        ui.selectable_value(
                                            &mut self.chart_mode,
                                            ChartMode::Treemap,
                                            "▦ Treemap",
                                        );
                                        ui.selectable_value(
                                            &mut self.chart_mode,
                                            ChartMode::Sunburst,
                                            "◎ Sunburst",
                                        );
                                    },
                                );
                            });

                            ui.add_space(6.0);

                            // Two-column split: Interactive Chart (left ~62%) + Sorted Directory Inspector (right ~38%)
                            let body_rect = ui.available_rect_before_wrap();
                            let right_w = (body_rect.width() * 0.37).clamp(310.0, 460.0);
                            let chart_rect = egui::Rect::from_min_max(
                                body_rect.min,
                                egui:: pos2(body_rect.right() - right_w - 10.0, body_rect.bottom()),
                            );
                            let right_rect = egui::Rect::from_min_max(
                                egui::pos2(chart_rect.right() + 10.0, body_rect.top()),
                                body_rect.max,
                            );

                            // Draw subtle chart container card
                            ui.painter().rect(
                                chart_rect,
                                CornerRadius::same(10),
                                self.theme.bg_panel,
                                Stroke::new(1.0_f32, self.theme.border),
                                egui::StrokeKind::Inside,
                            );

                            let mut chart_hovered: Option<NodeId> = None;
                            let can_zoom_out = self.focus.node != tree.root
                                || self.focus.skip > 0
                                || !self.back_stack.is_empty();

                            chart_action = match self.chart_mode {
                                ChartMode::Sunburst => self.sunburst.show(
                                    ui,
                                    chart_rect,
                                    &tree,
                                    self.focus,
                                    self.sunburst_rings,
                                    &self.theme,
                                    self.list_hovered_node,
                                    &mut chart_hovered,
                                    can_zoom_out,
                                ),
                                ChartMode::Treemap => self.treemap.show(
                                    ui,
                                    chart_rect,
                                    &tree,
                                    self.focus,
                                    self.treemap_depth,
                                    &self.theme,
                                    self.list_hovered_node,
                                    &mut chart_hovered,
                                ),
                            };

                            let mut new_list_hover = None;
                            let mut panel_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(right_rect)
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            panel_req = panels::show_explorer_side_panel(
                                &mut panel_ui,
                                &tree,
                                self.focus,
                                &self.theme,
                                chart_hovered,
                                &mut new_list_hover,
                                &staged_paths,
                                &mut self.show_extension_summary,
                            );
                            self.list_hovered_node = new_list_hover;
                            ui.allocate_rect(body_rect, egui::Sense::hover());
                        }

                        if let Some(target_focus) = nav_click {
                            self.navigate_to(target_focus);
                        }
                        self.handle_chart_interaction(chart_action);
                        self.handle_panel_request(panel_req);
                    }

                    WorkspaceTab::SearchAndTop => {
                        let req = {
                            let tree = shared_tree.read().unwrap();
                            self.search_ws.show(ui, &tree, &self.theme, &staged_paths)
                        };
                        self.handle_panel_request(req);
                    }

                    WorkspaceTab::UnusedAndStale => {
                        let req = {
                            let tree = shared_tree.read().unwrap();
                            self.unused_ws.show(ui, &tree, &self.theme, &staged_paths)
                        };
                        self.handle_panel_request(req);
                    }

                    WorkspaceTab::ReclaimableBloat => {
                        let req = {
                            let tree = shared_tree.read().unwrap();
                            self.reclaim_ws.show(ui, &tree, &self.theme, &staged_paths)
                        };
                        self.handle_panel_request(req);
                    }

                    WorkspaceTab::Duplicates => {
                        let req = {
                            let tree = shared_tree.read().unwrap();
                            self.dupes_ws.show(ui, Some(&tree), &self.theme)
                        };
                        self.handle_panel_request(req);
                    }

                    WorkspaceTab::FormalProofs => {
                        self.proofs_ws.show(ui, &self.theme);
                    }
                }
            });

        // Floating Context Menu (if open)
        if self.context_menu.is_some() {
            if let Some(sess) = &self.session {
                let req = {
                    let tree = sess.tree.read().unwrap();
                    panels::show_node_context_menu(ctx, &mut self.context_menu, &tree, &self.theme)
                };
                self.handle_panel_request(req);
            } else {
                self.context_menu = None;
            }
        }

        // Active Storage Modal (Move / Symlink / Trash / Delete / Job Progress)
        if self.active_modal.is_some() {
            panels::show_active_modal(
                ctx,
                &mut self.active_modal,
                &mut self.action_queue,
                &self.volumes,
                &self.theme,
            );
        }
        let _ = Vec2::ZERO;
    }
}
