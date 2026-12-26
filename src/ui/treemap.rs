//! Squarified Treemap storage visualization (Bruls–Huizing–van Wijk algorithm) with nested
//! directory headers, proportional Free Space block, hover synchronization, and right-click menu.

use super::sunburst::{
    focus_children, make_group_key, slice_color_for_kind, truncate_text, ChartFocus,
    ChartInteraction, SliceRole, FREE_SLICE_KEY,
};
use super::theme::{blend, font_regular, lighten, with_alpha, Theme};
use crate::model::{format_bytes, format_count, FileTree, NodeId, NodeKind, NO_NODE};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
};

const MIN_TILE_AREA: f32 = 96.0;
const NEST_MIN_W: f32 = 64.0;
const NEST_MIN_H: f32 = 48.0;
const HEADER_HEIGHT: f32 = 18.0;
const NEST_PAD: f32 = 3.0;
const MAX_TREEMAP_TILES: usize = 6_500;

#[derive(Clone, Debug)]
struct TreemapTile {
    key: u64,
    node: NodeId,
    role: SliceRole,
    rect: Rect,
    depth: u8,
    color: Color32,
    size: u64,
    has_nested_children: bool,
}

#[derive(Default)]
pub struct TreemapState {
    cached_version: u64,
    cached_focus: Option<ChartFocus>,
    cached_depth: usize,
    cached_size_q: (u32, u32),
    cached_dark: bool,
    tiles: Vec<TreemapTile>,
}

impl TreemapState {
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
        max_depth: usize,
        theme: &Theme,
        external_hover: Option<NodeId>,
        out_hovered_node: &mut Option<NodeId>,
    ) -> ChartInteraction {
        let mut action = ChartInteraction::None;
        if !tree.is_alive(focus.node) || rect.width() < 80.0 || rect.height() < 80.0 {
            return action;
        }

        let inner_area = rect.shrink(6.0);
        let size_q = ((inner_area.width() * 2.0) as u32, (inner_area.height() * 2.0) as u32);
        if self.cached_version != tree.version
            || self.cached_focus != Some(focus)
            || self.cached_depth != max_depth
            || self.cached_size_q != size_q
            || self.cached_dark != theme.dark_mode
        {
            let free = if focus.skip == 0 {
                tree.free_space_at(focus.node)
            } else {
                0
            };
            self.tiles = compute_treemap_tiles(tree, focus, inner_area, max_depth, theme, free);
            self.cached_version = tree.version;
            self.cached_focus = Some(focus);
            self.cached_depth = max_depth;
            self.cached_size_q = size_q;
            self.cached_dark = theme.dark_mode;
        }

        let resp = ui.interact(inner_area, Id::new("inodelens_treemap_canvas"), Sense::click());
        let pointer = resp.hover_pos();

        let mut hovered_idx: Option<usize> = None;
        if let Some(p) = pointer {
            for (idx, tile) in self.tiles.iter().enumerate().rev() {
                if tile.depth > 0 && tile.rect.contains(p) {
                    hovered_idx = Some(idx);
                    break;
                }
            }
        }

        if let Some(idx) = hovered_idx {
            let tile = &self.tiles[idx];
            if matches!(tile.role, SliceRole::Node(_)) {
                *out_hovered_node = Some(tile.node);
            }
            if tile.role != SliceRole::FreeSpace {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }

        let painter = ui.painter_at(rect);
        for (idx, tile) in self.tiles.iter().enumerate() {
            if tile.depth == 0 {
                continue;
            }
            let draw_rect = tile.rect.shrink(0.9);
            if draw_rect.width() < 1.5 || draw_rect.height() < 1.5 {
                continue;
            }

            let is_hovered = hovered_idx == Some(idx)
                || (external_hover.is_some()
                    && matches!(tile.role, SliceRole::Node(_))
                    && external_hover == Some(tile.node));

            let fill = if tile.has_nested_children {
                let container_bg = blend(tile.color, theme.bg_panel, 0.58);
                if is_hovered {
                    lighten(container_bg, 0.10)
                } else {
                    container_bg
                }
            } else if is_hovered {
                lighten(tile.color, 0.18)
            } else {
                tile.color
            };

            let radius = CornerRadius::same(if tile.depth == 1 { 5 } else { 3 });
            let border_stroke = if is_hovered {
                Stroke::new(1.6_f32, lighten(tile.color, 0.48))
            } else {
                Stroke::new(1.0_f32, with_alpha(theme.bg_canvas, 170))
            };

            painter.rect(draw_rect, radius, fill, border_stroke, StrokeKind::Inside);

            let label = tile_label(tree, tile);
            if tile.has_nested_children {
                if draw_rect.width() > 42.0 && draw_rect.height() > HEADER_HEIGHT + 6.0 {
                    let hdr_text = format!("{}  ·  {}", label, format_bytes(tile.size));
                    let fit = truncate_text(&painter, &hdr_text, &font_regular(11.0), draw_rect.width() - 10.0);
                    painter.text(
                        Pos2::new(draw_rect.left() + 5.0, draw_rect.top() + HEADER_HEIGHT * 0.5),
                        Align2::LEFT_CENTER,
                        fit,
                        font_regular(11.0),
                        theme.text_primary,
                    );
                }
            } else if draw_rect.width() > 44.0 && draw_rect.height() > 20.0 {
                let text_col = if theme.dark_mode && tile.role != SliceRole::FreeSpace {
                    Color32::from_rgb(248, 250, 252)
                } else {
                    theme.text_primary
                };
                let fit_name = truncate_text(&painter, &label, &font_regular(11.5), draw_rect.width() - 10.0);
                if draw_rect.height() >= 36.0 {
                    painter.text(
                        Pos2::new(draw_rect.left() + 6.0, draw_rect.top() + 11.0),
                        Align2::LEFT_CENTER,
                        fit_name,
                        font_regular(11.5),
                        text_col,
                    );
                    painter.text(
                        Pos2::new(draw_rect.left() + 6.0, draw_rect.top() + 25.0),
                        Align2::LEFT_CENTER,
                        format_bytes(tile.size),
                        font_regular(10.5),
                        with_alpha(text_col, 205),
                    );
                } else {
                    painter.text(
                        Pos2::new(draw_rect.left() + 5.0, draw_rect.center().y),
                        Align2::LEFT_CENTER,
                        fit_name,
                        font_regular(11.0),
                        text_col,
                    );
                }
            }
        }

        if let Some(idx) = hovered_idx {
            let tile = &self.tiles[idx];
            let label = tile_label(tree, tile);
            let used_total = self.tiles.first().map(|t| t.size).unwrap_or(0);
            let free_total = if focus.skip == 0 {
                tree.free_space_at(focus.node)
            } else {
                0
            };
            let whole_total = (used_total + free_total).max(1);
            resp.clone().on_hover_ui_at_pointer(|ui| {
                super::tooltip::show_chart_slice_tooltip(
                    ui,
                    tree,
                    tile.role,
                    tile.node,
                    &label,
                    tile.size,
                    whole_total,
                    theme,
                );
            });
        }

        if resp.clicked() {
            if let Some(idx) = hovered_idx {
                let tile = &self.tiles[idx];
                match tile.role {
                    SliceRole::Node(kind) => {
                        let target_node = step_toward_focus_child(tree, focus.node, tile.node);
                        let target_kind = tree.get(target_node).kind;
                        let has_kids = tree.get(target_node).first_child != NO_NODE;
                        if target_kind.can_drill_down(has_kids) {
                            action = ChartInteraction::DrillInto(ChartFocus::root(target_node));
                        } else if kind == NodeKind::SmallFiles && tree.get(tile.node).is_expandable() {
                            action = ChartInteraction::ExpandSmallBucket(tile.node);
                        }
                    }
                    SliceRole::TailGroup { parent, skip, .. } => {
                        action = ChartInteraction::DrillInto(ChartFocus { node: parent, skip });
                    }
                    SliceRole::FreeSpace => {}
                }
            }
        } else if resp.secondary_clicked() {
            if let (Some(pos), Some(idx)) = (ui.input(|i| i.pointer.interact_pos()), hovered_idx) {
                let tile = &self.tiles[idx];
                if matches!(tile.role, SliceRole::Node(_)) {
                    action = ChartInteraction::OpenContextMenu {
                        focus_or_node: tile.node,
                        pos,
                    };
                }
            }
        }

        let _ = self.tiles.first().map(|t| t.key);
        action
    }
}

fn step_toward_focus_child(tree: &FileTree, focus_node: NodeId, clicked_node: NodeId) -> NodeId {
    let mut cur = clicked_node;
    while cur != NO_NODE {
        let p = tree.get(cur).parent;
        if p == focus_node {
            return cur;
        }
        cur = p;
    }
    clicked_node
}

fn tile_label(tree: &FileTree, tile: &TreemapTile) -> String {
    match tile.role {
        SliceRole::Node(_) => tree.get(tile.node).name.to_string(),
        SliceRole::TailGroup { count, .. } => format!("{} smaller items", format_count(count as u64)),
        SliceRole::FreeSpace => "Free Space".to_string(),
    }
}

fn compute_treemap_tiles(
    tree: &FileTree,
    focus: ChartFocus,
    area: Rect,
    max_depth: usize,
    theme: &Theme,
    free_bytes: u64,
) -> Vec<TreemapTile> {
    let mut out = Vec::with_capacity(512);
    if !tree.is_alive(focus.node) {
        return out;
    }
    let (kids, used_total) = focus_children(tree, focus);
    let root_role = if focus.skip > 0 {
        SliceRole::TailGroup {
            parent: focus.node,
            skip: focus.skip,
            count: kids.len(),
        }
    } else {
        SliceRole::Node(tree.get(focus.node).kind)
    };
    out.push(TreemapTile {
        key: focus.key(),
        node: focus.node,
        role: root_role,
        rect: area,
        depth: 0,
        color: theme.bg_panel,
        size: used_total,
        has_nested_children: true,
    });

    if used_total == 0 {
        return out;
    }

    let mut used_rect = area;
    if free_bytes > 0 {
        let free_frac = (free_bytes as f64 / (used_total + free_bytes) as f64).clamp(0.03, 0.92) as f32;
        let (u_r, f_r) = if area.width() >= area.height() {
            let used_w = area.width() * (1.0 - free_frac);
            (
                Rect::from_min_size(area.min, Vec2::new(used_w, area.height())),
                Rect::from_min_max(Pos2::new(area.left() + used_w, area.top()), area.max),
            )
        } else {
            let used_h = area.height() * (1.0 - free_frac);
            (
                Rect::from_min_size(area.min, Vec2::new(area.width(), used_h)),
                Rect::from_min_max(Pos2::new(area.left(), area.top() + used_h), area.max),
            )
        };
        used_rect = u_r;
        out.push(TreemapTile {
            key: FREE_SLICE_KEY,
            node: focus.node,
            role: SliceRole::FreeSpace,
            rect: f_r,
            depth: 1,
            color: theme.free_space,
            size: free_bytes,
            has_nested_children: false,
        });
    }

    let mut stack: Vec<(Vec<NodeId>, usize, u64, Rect, (f32, f32), u8)> =
        vec![(kids, focus.skip, used_total, used_rect, (0.0, 1.0), 1)];

    while let Some((items, base_skip, parent_total, rect, (c0, c1), depth)) = stack.pop() {
        if out.len() >= MAX_TREEMAP_TILES || rect.width() < 3.0 || rect.height() < 3.0 || parent_total == 0 {
            continue;
        }
        let rect_area = rect.width() * rect.height();
        let parent_id = items.first().map(|&c| tree.get(c).parent).unwrap_or(NO_NODE);

        let mut raw_areas: Vec<f32> = Vec::new();
        let mut shown_count = 0usize;
        let mut tail_bytes = 0u64;

        for (i, &cid) in items.iter().enumerate() {
            let sz = tree.get(cid).size;
            if sz == 0 {
                continue;
            }
            let item_area = rect_area * (sz as f64 / parent_total as f64) as f32;
            if item_area < MIN_TILE_AREA && i + 1 < items.len() {
                tail_bytes = items[i..].iter().map(|&k| tree.get(k).size).sum();
                break;
            }
            if item_area < MIN_TILE_AREA * 0.25 {
                break;
            }
            raw_areas.push(item_area);
            shown_count = i + 1;
        }

        let tail_area = rect_area * (tail_bytes as f64 / parent_total as f64) as f32;
        let has_tail_tile = tail_bytes > 0 && tail_area >= MIN_TILE_AREA * 0.5 && parent_id != NO_NODE;
        if has_tail_tile {
            raw_areas.push(tail_area);
        }

        let area_sum: f32 = raw_areas.iter().sum();
        if area_sum <= 0.0 {
            continue;
        }
        let norm_scale = rect_area / area_sum;
        let normalized: Vec<f32> = raw_areas.into_iter().map(|a| a * norm_scale).collect();
        let laid_out = squarify_rects(&normalized, rect);

        let mut child_to_expand = Vec::new();
        let mut frac_acc = 0.0f32;
        for (k, tile_rect) in laid_out.into_iter().enumerate() {
            let frac = (normalized[k] / rect_area).clamp(0.0, 1.0);
            let sub_c0 = c0 + (c1 - c0) * frac_acc;
            let sub_c1 = c0 + (c1 - c0) * (frac_acc + frac);
            frac_acc += frac;
            let mid_c = (sub_c0 + sub_c1) * 0.5;

            if has_tail_tile && k + 1 == normalized.len() {
                let skip_idx = base_skip + shown_count;
                out.push(TreemapTile {
                    key: make_group_key(parent_id, skip_idx),
                    node: parent_id,
                    role: SliceRole::TailGroup {
                        parent: parent_id,
                        skip: skip_idx,
                        count: items.len().saturating_sub(shown_count),
                    },
                    rect: tile_rect,
                    depth,
                    color: theme.aggregate_tile,
                    size: tail_bytes,
                    has_nested_children: false,
                });
                continue;
            }

            if k >= items.len() {
                continue;
            }
            let cid = items[k];
            let n = tree.get(cid);
            let has_kids = n.first_child != NO_NODE;
            let should_nest = (depth as usize) < max_depth
                && n.kind.can_drill_down(has_kids)
                && tile_rect.width() >= NEST_MIN_W
                && tile_rect.height() >= NEST_MIN_H;

            out.push(TreemapTile {
                key: cid as u64,
                node: cid,
                role: SliceRole::Node(n.kind),
                rect: tile_rect,
                depth,
                color: slice_color_for_kind(theme, n.kind, mid_c, depth as usize),
                size: n.size,
                has_nested_children: should_nest,
            });

            if should_nest {
                let child_area = Rect::from_min_max(
                    Pos2::new(tile_rect.left() + NEST_PAD, tile_rect.top() + HEADER_HEIGHT),
                    Pos2::new(tile_rect.right() - NEST_PAD, tile_rect.bottom() - NEST_PAD),
                );
                if child_area.width() > 8.0 && child_area.height() > 8.0 {
                    child_to_expand.push((
                        tree.sorted_children(cid),
                        0,
                        n.size.max(1),
                        child_area,
                        (sub_c0, sub_c1),
                        depth + 1,
                    ));
                }
            }
        }

        for item in child_to_expand.into_iter().rev() {
            stack.push(item);
        }
    }

    out
}

fn squarify_rects(areas: &[f32], bounds: Rect) -> Vec<Rect> {
    let mut out = Vec::with_capacity(areas.len());
    let mut rem = bounds;
    let mut idx = 0usize;

    while idx < areas.len() {
        let short_side = rem.width().min(rem.height()).max(1e-3);
        let worst_aspect = |slice: &[f32]| -> f32 {
            let s: f32 = slice.iter().sum();
            if s <= 1e-6 {
                return f32::MAX;
            }
            let mut hi = 0.0f32;
            let mut lo = f32::MAX;
            for &v in slice {
                hi = hi.max(v);
                lo = lo.min(v);
            }
            let s2 = s * s;
            let w2 = short_side * short_side;
            ((w2 * hi) / s2).max(s2 / (w2 * lo.max(1e-6)))
        };

        let mut end = idx + 1;
        while end < areas.len() && worst_aspect(&areas[idx..=end]) <= worst_aspect(&areas[idx..end]) {
            end += 1;
        }

        let row = &areas[idx..end];
        let row_sum: f32 = row.iter().sum();
        if rem.width() >= rem.height() {
            let col_w = (row_sum / rem.height().max(1e-3)).min(rem.width());
            let mut y = rem.top();
            for &a in row {
                let h = a / col_w.max(1e-3);
                out.push(Rect::from_min_size(Pos2::new(rem.left(), y), Vec2::new(col_w, h)));
                y += h;
            }
            rem = Rect::from_min_max(Pos2::new(rem.left() + col_w, rem.top()), rem.max);
        } else {
            let row_h = (row_sum / rem.width().max(1e-3)).min(rem.height());
            let mut x = rem.left();
            for &a in row {
                let w = a / row_h.max(1e-3);
                out.push(Rect::from_min_size(Pos2::new(x, rem.top()), Vec2::new(w, row_h)));
                x += w;
            }
            rem = Rect::from_min_max(Pos2::new(rem.left(), rem.top() + row_h), rem.max);
        }
        idx = end;
    }

    out
}
