//! Interactive radial Sunburst storage visualization rendered via GPU triangle-strip `egui::Mesh`
//! (avoiding concave `convex_polygon` fan artifacts on wide >= 180° annular slices), with smooth
//! animated transitions, center zoom-out disc, hover synchronization, and right-click actions.

use super::theme::{blend, font_regular, lighten, with_alpha, Theme};
use crate::model::{format_bytes, format_count, FileTree, NodeId, NodeKind, NO_NODE};
use eframe::egui::{
    self, Align2, Color32, Id, Mesh, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextureId, Ui,
    Vec2,
};
use std::collections::HashMap;
use std::f32::consts::TAU;

const GROUP_KEY_BIT: u64 = 1 << 48;
pub const FREE_SLICE_KEY: u64 = u64::MAX - 7;
const MIN_ARC_POINTS: f32 = 4.2;
const MAX_SUNBURST_SLICES: usize = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ChartFocus {
    pub node: NodeId,
    /// When `> 0`, drills into the folded `"smaller items"` tail of `node` starting at sorted child index `skip`.
    pub skip: usize,
}

impl ChartFocus {
    pub fn root(node: NodeId) -> Self {
        Self { node, skip: 0 }
    }

    pub fn key(self) -> u64 {
        if self.skip > 0 {
            make_group_key(self.node, self.skip)
        } else {
            self.node as u64
        }
    }
}

#[inline]
pub fn make_group_key(parent: NodeId, skip: usize) -> u64 {
    GROUP_KEY_BIT | ((skip as u64) << 32) | (parent as u64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceRole {
    Node(NodeKind),
    TailGroup {
        parent: NodeId,
        skip: usize,
        count: usize,
    },
    FreeSpace,
}

#[derive(Clone, Debug)]
pub struct SunburstSlice {
    pub key: u64,
    pub node: NodeId,
    pub role: SliceRole,
    pub a0: f32,
    pub a1: f32,
    pub depth: u8,
    pub color: Color32,
    pub size: u64,
}

#[derive(Clone, Debug)]
struct AnimatedArc {
    cur_a0: f32,
    cur_a1: f32,
    cur_r_in: f32,
    cur_r_out: f32,
}

pub enum ChartInteraction {
    None,
    DrillInto(ChartFocus),
    ZoomOut,
    ExpandSmallBucket(NodeId),
    OpenContextMenu {
        focus_or_node: NodeId,
        pos: Pos2,
    },
}

#[derive(Default)]
pub struct SunburstState {
    cached_version: u64,
    cached_focus: Option<ChartFocus>,
    cached_rings: usize,
    cached_radius_q: u32,
    cached_dark: bool,
    slices: Vec<SunburstSlice>,
    anims: HashMap<u64, AnimatedArc>,
    last_frame_time: Option<f64>,
}

pub fn focus_children(tree: &FileTree, focus: ChartFocus) -> (Vec<NodeId>, u64) {
    let mut kids = tree.sorted_children(focus.node);
    if focus.skip > 0 {
        let split_at = focus.skip.min(kids.len());
        kids = kids.split_off(split_at);
        let sum = kids.iter().map(|&c| tree.get(c).size).sum();
        (kids, sum)
    } else {
        let sum: u64 = kids.iter().map(|&c| tree.get(c).size).sum();
        let own = tree.get(focus.node).size;
        (kids, own.max(sum))
    }
}

impl SunburstState {
    pub fn invalidate(&mut self) {
        self.cached_version = 0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        tree: &FileTree,
        focus: ChartFocus,
        max_rings: usize,
        theme: &Theme,
        external_hover: Option<NodeId>,
        out_hovered_node: &mut Option<NodeId>,
        can_zoom_out: bool,
    ) -> ChartInteraction {
        let mut action = ChartInteraction::None;
        if !tree.is_alive(focus.node) || rect.width() < 120.0 || rect.height() < 120.0 {
            return action;
        }

        let center = rect.center();
        let outer_radius = (rect.width().min(rect.height()) * 0.46).max(60.0);
        let r0 = outer_radius * 0.24;
        let ring_w = (outer_radius - r0) / (max_rings.max(1) as f32);
        let radius_q = (outer_radius * 2.0) as u32;

        // Recompute target layout only when tree version, focus, ring count, or viewport changes.
        if self.cached_version != tree.version
            || self.cached_focus != Some(focus)
            || self.cached_rings != max_rings
            || self.cached_radius_q != radius_q
            || self.cached_dark != theme.dark_mode
        {
            let free = if focus.skip == 0 {
                tree.free_space_at(focus.node)
            } else {
                0
            };
            self.slices = compute_sunburst_layout(tree, focus, r0, ring_w, max_rings, theme, free);
            self.cached_version = tree.version;
            self.cached_focus = Some(focus);
            self.cached_rings = max_rings;
            self.cached_radius_q = radius_q;
            self.cached_dark = theme.dark_mode;
        }

        // Smooth exponential animation toward target angles & radii
        let now = ui.input(|i| i.time);
        let dt = self
            .last_frame_time
            .map(|prev| (now - prev).clamp(0.0, 0.1) as f32)
            .unwrap_or(0.016);
        self.last_frame_time = Some(now);
        let alpha = 1.0 - (-16.0 * dt).exp();

        let mut still_animating = false;
        let mut active_keys = Vec::with_capacity(self.slices.len());
        for sl in &self.slices {
            active_keys.push(sl.key);
            let (target_rin, target_rout) = if sl.depth == 0 {
                (0.0, r0 - 3.0)
            } else {
                let rin = r0 + (sl.depth as f32 - 1.0) * ring_w + 1.5;
                let rout = r0 + (sl.depth as f32) * ring_w - 1.0;
                (rin, rout.max(rin + 1.0))
            };

            let entry = self.anims.entry(sl.key).or_insert(AnimatedArc {
                cur_a0: sl.a0,
                cur_a1: sl.a1,
                cur_r_in: target_rin * 0.92,
                cur_r_out: target_rout * 0.92,
            });

            entry.cur_a0 += (sl.a0 - entry.cur_a0) * alpha;
            entry.cur_a1 += (sl.a1 - entry.cur_a1) * alpha;
            entry.cur_r_in += (target_rin - entry.cur_r_in) * alpha;
            entry.cur_r_out += (target_rout - entry.cur_r_out) * alpha;

            if (sl.a0 - entry.cur_a0).abs() > 0.0015
                || (sl.a1 - entry.cur_a1).abs() > 0.0015
                || (target_rout - entry.cur_r_out).abs() > 0.35
            {
                still_animating = true;
            }
        }
        if self.anims.len() > self.slices.len() * 2 + 64 {
            let live: std::collections::HashSet<u64> = active_keys.into_iter().collect();
            self.anims.retain(|k, _| live.contains(k));
        }
        if still_animating {
            ui.ctx().request_repaint();
        }

        let resp = ui.interact(rect, Id::new("inodelens_sunburst_canvas"), Sense::click());
        let pointer_pos = resp.hover_pos();

        // Hit-test pointer in polar coordinates (angle 0 at 12 o'clock, clockwise `[0, TAU)`)
        let mut hovered_idx: Option<usize> = None;
        let mut center_hovered = false;
        if let Some(p) = pointer_pos {
            let delta = p - center;
            let dist = delta.length();
            if dist <= r0 - 2.0 {
                center_hovered = true;
            } else if dist <= outer_radius + 4.0 {
                let angle = delta.x.atan2(-delta.y).rem_euclid(TAU);
                for (idx, sl) in self.slices.iter().enumerate().skip(1) {
                    if let Some(anim) = self.anims.get(&sl.key) {
                        if dist >= anim.cur_r_in - 1.0
                            && dist <= anim.cur_r_out + 1.0
                            && angle >= anim.cur_a0
                            && angle <= anim.cur_a1
                        {
                            hovered_idx = Some(idx);
                            break;
                        }
                    }
                }
            }
        }

        if let Some(idx) = hovered_idx {
            let sl = &self.slices[idx];
            if matches!(sl.role, SliceRole::Node(_)) {
                *out_hovered_node = Some(sl.node);
            }
        }

        // Batch all annular slices into a single anti-aliased `Mesh`
        let mut mesh = Mesh::with_texture(TextureId::Managed(0));
        let mut highlight_arc: Option<(f32, f32, f32, f32, Color32)> = None;

        for (idx, sl) in self.slices.iter().enumerate().skip(1) {
            let Some(anim) = self.anims.get(&sl.key) else {
                continue;
            };
            let span = (anim.cur_a1 - anim.cur_a0).max(0.0);
            if span < 0.0008 || anim.cur_r_out <= anim.cur_r_in {
                continue;
            }

            let is_hovered = hovered_idx == Some(idx)
                || (external_hover.is_some()
                    && matches!(sl.role, SliceRole::Node(_))
                    && external_hover == Some(sl.node));

            let fill = if is_hovered {
                lighten(sl.color, 0.22)
            } else {
                sl.color
            };

            let mid_r = (anim.cur_r_in + anim.cur_r_out) * 0.5;
            let gap_ang = if span * mid_r > 7.0 {
                (0.75 / mid_r.max(1.0)).min(span * 0.2)
            } else {
                0.0
            };
            let a0 = anim.cur_a0 + gap_ang;
            let a1 = anim.cur_a1 - gap_ang;
            if a1 <= a0 {
                continue;
            }

            append_annular_sector_to_mesh(&mut mesh, center, anim.cur_r_in, anim.cur_r_out, a0, a1, fill);

            if is_hovered {
                highlight_arc = Some((a0, a1, anim.cur_r_in, anim.cur_r_out, lighten(sl.color, 0.45)));
            }
        }

        let painter = ui.painter_at(rect);
        painter.add(Shape::mesh(mesh));

        if let Some((a0, a1, rin, rout, stroke_col)) = highlight_arc {
            draw_annular_outline(&painter, center, rin, rout, a0, a1, Stroke::new(1.6_f32, stroke_col));
        }

        // Draw center interactive disc
        let center_fill = if center_hovered && can_zoom_out {
            theme.bg_card_hover
        } else {
            theme.bg_panel
        };
        painter.circle(
            center,
            (r0 - 4.0).max(24.0),
            center_fill,
            Stroke::new(
                1.5_f32,
                if center_hovered && can_zoom_out {
                    theme.accent
                } else {
                    theme.border_strong
                },
            ),
        );

        if (center_hovered && can_zoom_out) || hovered_idx.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        // Center disc text: shows hovered slice details when hovering a slice, or current view summary otherwise
        let root_total = self.slices.first().map(|s| s.size).unwrap_or(0);
        if let Some(idx) = hovered_idx {
            let sl = &self.slices[idx];
            let title = slice_display_name(tree, sl);
            let pct = if root_total > 0 {
                (sl.size as f64 / root_total as f64 * 100.0).min(100.0)
            } else {
                0.0
            };
            let truncated = truncate_text(&painter, &title, &font_regular(13.0), (r0 * 1.65).max(70.0));
            painter.text(
                Pos2::new(center.x, center.y - 16.0),
                Align2::CENTER_CENTER,
                truncated,
                font_regular(13.0),
                theme.text_primary,
            );
            painter.text(
                Pos2::new(center.x, center.y + 3.0),
                Align2::CENTER_CENTER,
                format_bytes(sl.size),
                font_regular(15.5),
                theme.accent,
            );
            painter.text(
                Pos2::new(center.x, center.y + 21.0),
                Align2::CENTER_CENTER,
                format!("{pct:.1}% of view"),
                font_regular(11.0),
                theme.text_muted,
            );
        } else {
            let focus_title = if focus.skip > 0 {
                "Smaller Items".to_string()
            } else {
                tree.get(focus.node).name.to_string()
            };
            let truncated = truncate_text(&painter, &focus_title, &font_regular(13.5), (r0 * 1.65).max(70.0));
            painter.text(
                Pos2::new(center.x, center.y - 15.0),
                Align2::CENTER_CENTER,
                truncated,
                font_regular(13.5),
                theme.text_primary,
            );
            painter.text(
                Pos2::new(center.x, center.y + 4.0),
                Align2::CENTER_CENTER,
                format_bytes(root_total),
                font_regular(16.0),
                theme.text_primary,
            );
            let sub = if center_hovered && can_zoom_out {
                "↑ Click to go up".to_string()
            } else {
                format!("{} files", format_count(tree.get(focus.node).file_count as u64))
            };
            painter.text(
                Pos2::new(center.x, center.y + 22.0),
                Align2::CENTER_CENTER,
                sub,
                font_regular(11.0),
                if center_hovered && can_zoom_out {
                    theme.accent
                } else {
                    theme.text_muted
                },
            );
        }

        // Rich floating block-explainer tooltip on hovered slice (or center disc)
        if let Some(idx) = hovered_idx {
            let sl = &self.slices[idx];
            let label = slice_display_name(tree, sl);
            let view_whole = root_total
                + if focus.skip == 0 {
                    tree.free_space_at(focus.node)
                } else {
                    0
                };
            resp.clone().on_hover_ui_at_pointer(|ui| {
                super::tooltip::show_chart_slice_tooltip(
                    ui,
                    tree,
                    sl.role,
                    sl.node,
                    &label,
                    sl.size,
                    view_whole.max(root_total),
                    theme,
                );
            });
        } else if center_hovered && focus.skip == 0 && tree.is_alive(focus.node) {
            let cur_name = tree.get(focus.node).name.to_string();
            let cur_kind = tree.get(focus.node).kind;
            resp.clone().on_hover_ui_at_pointer(|ui| {
                super::tooltip::show_chart_slice_tooltip(
                    ui,
                    tree,
                    SliceRole::Node(cur_kind),
                    focus.node,
                    &cur_name,
                    root_total,
                    0,
                    theme,
                );
            });
        }

        // Click & right-click handling
        if resp.clicked() {
            if center_hovered && can_zoom_out {
                action = ChartInteraction::ZoomOut;
            } else if let Some(idx) = hovered_idx {
                let sl = &self.slices[idx];
                match sl.role {
                    SliceRole::Node(kind) => {
                        let has_kids = tree.get(sl.node).first_child != NO_NODE;
                        if kind.can_drill_down(has_kids) {
                            action = ChartInteraction::DrillInto(ChartFocus::root(sl.node));
                        } else if kind == NodeKind::SmallFiles && tree.get(sl.node).is_expandable() {
                            action = ChartInteraction::ExpandSmallBucket(sl.node);
                        }
                    }
                    SliceRole::TailGroup { parent, skip, .. } => {
                        action = ChartInteraction::DrillInto(ChartFocus { node: parent, skip });
                    }
                    SliceRole::FreeSpace => {}
                }
            }
        } else if resp.secondary_clicked() {
            if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                if let Some(idx) = hovered_idx {
                    let sl = &self.slices[idx];
                    if matches!(sl.role, SliceRole::Node(_)) {
                        action = ChartInteraction::OpenContextMenu {
                            focus_or_node: sl.node,
                            pos,
                        };
                    }
                } else if center_hovered && focus.skip == 0 {
                    action = ChartInteraction::OpenContextMenu {
                        focus_or_node: focus.node,
                        pos,
                    };
                }
            }
        }

        // Legend pill in bottom-right corner of chart area when Free Space is shown
        if self.slices.iter().any(|s| s.role == SliceRole::FreeSpace) {
            let free_bytes = self
                .slices
                .iter()
                .find(|s| s.role == SliceRole::FreeSpace)
                .map(|s| s.size)
                .unwrap_or(0);
            let pill = Rect::from_min_size(
                Pos2::new(rect.right() - 168.0, rect.bottom() - 30.0),
                Vec2::new(160.0, 24.0),
            );
            painter.rect(
                pill,
                egui::CornerRadius::same(6),
                with_alpha(theme.bg_panel, 220),
                Stroke::new(1.0_f32, theme.border),
                StrokeKind::Inside,
            );
            painter.circle_filled(Pos2::new(pill.left() + 12.0, pill.center().y), 4.5, theme.free_space);
            painter.text(
                Pos2::new(pill.left() + 22.0, pill.center().y),
                Align2::LEFT_CENTER,
                format!("Free: {}", format_bytes(free_bytes)),
                font_regular(11.5),
                theme.text_secondary,
            );
        }

        action
    }
}

fn compute_sunburst_layout(
    tree: &FileTree,
    focus: ChartFocus,
    r0: f32,
    ring_w: f32,
    max_rings: usize,
    theme: &Theme,
    free_bytes: u64,
) -> Vec<SunburstSlice> {
    let mut out = Vec::with_capacity(512);
    if !tree.is_alive(focus.node) {
        return out;
    }

    let (kids, used_total) = focus_children(tree, focus);
    let center_role = if focus.skip > 0 {
        SliceRole::TailGroup {
            parent: focus.node,
            skip: focus.skip,
            count: kids.len(),
        }
    } else {
        SliceRole::Node(tree.get(focus.node).kind)
    };
    out.push(SunburstSlice {
        key: focus.key(),
        node: focus.node,
        role: center_role,
        a0: 0.0,
        a1: TAU,
        depth: 0,
        color: theme.bg_panel,
        size: used_total,
    });

    if used_total == 0 {
        return out;
    }

    let whole = used_total.saturating_add(free_bytes);
    if free_bytes > 0 {
        let used_end = TAU * (used_total as f64 / whole as f64) as f32;
        out.push(SunburstSlice {
            key: FREE_SLICE_KEY,
            node: focus.node,
            role: SliceRole::FreeSpace,
            a0: used_end,
            a1: TAU,
            depth: 1,
            color: theme.free_space,
            size: free_bytes,
        });
    }

    let used_span = TAU * (used_total as f64 / whole as f64) as f32;
    let mut stack: Vec<(Vec<NodeId>, usize, u64, f32, f32, u8)> =
        vec![(kids, focus.skip, used_total, 0.0, used_span, 1)];

    while let Some((items, base_skip, parent_total, start_ang, total_span, depth)) = stack.pop() {
        if out.len() >= MAX_SUNBURST_SLICES || parent_total == 0 {
            break;
        }
        let mid_r = r0 + (depth as f32 - 0.5) * ring_w;
        let min_ang = MIN_ARC_POINTS / mid_r.max(1.0);
        let mut cursor = start_ang;
        let parent_id = items.first().map(|&c| tree.get(c).parent).unwrap_or(NO_NODE);

        for (i, &cid) in items.iter().enumerate() {
            let n = tree.get(cid);
            if n.size == 0 {
                continue;
            }
            let slice_span = total_span * (n.size as f64 / parent_total as f64) as f32;
            if slice_span < min_ang && i + 1 < items.len() {
                let tail_bytes: u64 = items[i..].iter().map(|&k| tree.get(k).size).sum();
                let tail_span = total_span * (tail_bytes as f64 / parent_total as f64) as f32;
                if tail_span >= min_ang * 0.55 && parent_id != NO_NODE {
                    let skip_idx = base_skip + i;
                    out.push(SunburstSlice {
                        key: make_group_key(parent_id, skip_idx),
                        node: parent_id,
                        role: SliceRole::TailGroup {
                            parent: parent_id,
                            skip: skip_idx,
                            count: items.len() - i,
                        },
                        a0: cursor,
                        a1: cursor + tail_span,
                        depth,
                        color: theme.aggregate_tile,
                        size: tail_bytes,
                    });
                }
                break;
            }
            if slice_span < min_ang * 0.25 {
                break;
            }

            let mid_frac = ((cursor + slice_span * 0.5) / TAU).clamp(0.0, 1.0);
            let color = slice_color_for_kind(theme, n.kind, mid_frac, depth as usize);
            out.push(SunburstSlice {
                key: cid as u64,
                node: cid,
                role: SliceRole::Node(n.kind),
                a0: cursor,
                a1: cursor + slice_span,
                depth,
                color,
                size: n.size,
            });

            let has_kids = n.first_child != NO_NODE;
            if (depth as usize) < max_rings && n.kind.can_drill_down(has_kids) && slice_span > min_ang * 1.4 {
                stack.push((
                    tree.sorted_children(cid),
                    0,
                    n.size.max(1),
                    cursor,
                    slice_span,
                    depth + 1,
                ));
            }
            cursor += slice_span;
        }
    }

    out
}

pub fn slice_color_for_kind(theme: &Theme, kind: NodeKind, mid_frac: f32, depth: usize) -> Color32 {
    match kind {
        NodeKind::SystemRoot | NodeKind::VolumeRoot | NodeKind::Directory => {
            theme.chart_color(mid_frac, depth, false)
        }
        NodeKind::File => theme.chart_color(mid_frac, depth, true),
        NodeKind::SmallFiles => theme.aggregate_tile,
        NodeKind::HiddenSpace => blend(theme.hidden_space, theme.bg_card, 0.25),
        NodeKind::Symlink | NodeKind::ExternalMount => theme.text_muted,
    }
}

fn slice_display_name(tree: &FileTree, sl: &SunburstSlice) -> String {
    match sl.role {
        SliceRole::Node(_) => tree.get(sl.node).name.to_string(),
        SliceRole::TailGroup { count, .. } => format!("{} smaller items", format_count(count as u64)),
        SliceRole::FreeSpace => "Available Free Space".to_string(),
    }
}

fn append_annular_sector_to_mesh(
    mesh: &mut Mesh,
    center: Pos2,
    r_in: f32,
    r_out: f32,
    a0: f32,
    a1: f32,
    color: Color32,
) {
    let span = (a1 - a0).max(0.0);
    let arc_px = span * r_out;
    let steps = ((arc_px / 5.5).ceil() as usize).clamp(2, 96);
    let base_idx = mesh.vertices.len() as u32;

    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let ang = a0 + span * t;
        let dir = Vec2::new(ang.sin(), -ang.cos());
        mesh.colored_vertex(center + dir * r_in, color);
        mesh.colored_vertex(center + dir * r_out, color);
    }

    for i in 0..(steps as u32) {
        let i0 = base_idx + i * 2;
        let i1 = i0 + 1;
        let i2 = i0 + 2;
        let i3 = i0 + 3;
        mesh.add_triangle(i0, i1, i3);
        mesh.add_triangle(i0, i3, i2);
    }
}

fn draw_annular_outline(
    painter: &egui::Painter,
    center: Pos2,
    r_in: f32,
    r_out: f32,
    a0: f32,
    a1: f32,
    stroke: Stroke,
) {
    let span = (a1 - a0).max(0.0);
    let steps = ((span * r_out / 6.0).ceil() as usize).clamp(3, 72);
    let mut pts = Vec::with_capacity((steps + 1) * 2 + 1);
    for i in 0..=steps {
        let ang = a0 + span * (i as f32 / steps as f32);
        pts.push(center + Vec2::new(ang.sin(), -ang.cos()) * r_out);
    }
    for i in (0..=steps).rev() {
        let ang = a0 + span * (i as f32 / steps as f32);
        pts.push(center + Vec2::new(ang.sin(), -ang.cos()) * r_in);
    }
    if let Some(&first) = pts.first() {
        pts.push(first);
    }
    painter.add(Shape::line(pts, stroke));
}

pub fn truncate_text(
    painter: &egui::Painter,
    text: &str,
    font: &egui::FontId,
    max_width: f32,
) -> String {
    let measure = |s: &str| painter.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE).size().x;
    if measure(text) <= max_width {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 4 {
        return "…".to_string();
    }
    let mut lo = 2usize;
    let mut hi = chars.len() - 1;
    let build = |keep: usize| -> String {
        let head = (keep * 2 / 5).max(1);
        let tail = keep.saturating_sub(head).max(1);
        let mut s: String = chars[..head.min(chars.len())].iter().collect();
        s.push('…');
        s.extend(&chars[chars.len().saturating_sub(tail)..]);
        s
    };
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        if measure(&build(mid)) <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    build(lo)
}
