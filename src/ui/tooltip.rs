//! Rich Storage Block Explainer Tooltip Card shared across Sunburst, Treemap, and Workspace Lists.

use super::sunburst::SliceRole;
use super::theme::{font_mono, with_alpha, Theme};
use crate::explain::{
    self, BlockAdviceKind, BlockExplanation,
};
use crate::model::{
    format_age_ago, format_bytes, format_count, format_date_ymd, unix_now_secs, FileTree, NodeId,
    NodeKind,
};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Ui};
use std::path::Path;

pub struct BlockTooltipMeta<'a> {
    pub display_name: &'a str,
    pub size_bytes: u64,
    pub share_pct: Option<f64>,
    pub file_count: Option<u32>,
    pub last_activity_ts: i64,
    pub path_str: Option<&'a str>,
    pub interaction_hint: Option<&'a str>,
}

/// Renders a rich, human-friendly block explainer tooltip inside an `egui` hover popup.
pub fn render_block_explanation_ui(
    ui: &mut Ui,
    exp: &BlockExplanation,
    meta: &BlockTooltipMeta<'_>,
    theme: &Theme,
) {
    ui.set_max_width(395.0);
    ui.spacing_mut().item_spacing.y = 4.0;

    // 1. Header: Icon + Hovered Block Name + Size (& Share %)
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!("{} {}", exp.icon, meta.display_name))
                .size(13.5)
                .strong()
                .color(theme.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size_label = match meta.share_pct {
                Some(pct) => format!("{} ({pct:.1}%)", format_bytes(meta.size_bytes)),
                None => format_bytes(meta.size_bytes),
            };
            ui.label(
                RichText::new(size_label)
                    .size(12.5)
                    .strong()
                    .color(theme.accent),
            );
        });
    });

    // 2. Identified Role & Owning Application / Subsystem
    ui.label(
        RichText::new(&exp.kind_title)
            .size(12.0)
            .strong()
            .color(theme.accent),
    );
    ui.label(
        RichText::new(format!("Used by: {}", exp.used_by))
            .size(11.0)
            .color(theme.text_secondary),
    );

    ui.add_space(2.0);

    // 3. Plain-English Explanation of Purpose
    ui.label(
        RichText::new(&exp.purpose)
            .size(11.8)
            .color(theme.text_primary),
    );

    // 4. Color-Coded Cleanup / Relocation / Safety Guidance Card
    let advice_col = advice_color(exp.advice_kind, theme);
    if !exp.advice_detail.is_empty() {
        ui.add_space(2.0);
        egui::Frame::new()
            .fill(with_alpha(advice_col, if theme.dark_mode { 28 } else { 22 }))
            .stroke(Stroke::new(1.0_f32, with_alpha(advice_col, 115)))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!("● {}", exp.advice_kind.badge()))
                        .size(11.2)
                        .strong()
                        .color(advice_col),
                );
                ui.label(
                    RichText::new(&exp.advice_detail)
                        .size(11.2)
                        .color(theme.text_primary),
                );
            });
    }

    // 5. Metadata Footer (File Count, Activity Age, Path & Click Hint)
    let now_ts = unix_now_secs();
    let mut stats_parts: Vec<String> = Vec::new();
    if let Some(fc) = meta.file_count {
        if fc > 0 {
            stats_parts.push(format!("{} files", format_count(fc as u64)));
        }
    }
    if meta.last_activity_ts > 0 {
        stats_parts.push(format!(
            "Last activity: {} ({})",
            format_date_ymd(meta.last_activity_ts),
            format_age_ago(meta.last_activity_ts, now_ts)
        ));
    }
    if !stats_parts.is_empty() {
        ui.label(
            RichText::new(stats_parts.join("  ·  "))
                .size(10.8)
                .color(theme.text_secondary),
        );
    }

    if let Some(p) = meta.path_str {
        if !p.is_empty() {
            ui.label(
                RichText::new(p)
                    .font(font_mono(10.3))
                    .color(theme.text_muted),
            );
        }
    }

    if let Some(hint) = meta.interaction_hint {
        ui.label(
            RichText::new(hint)
                .size(10.5)
                .color(theme.text_muted),
        );
    }
}

/// Renders a rich tooltip for a chart slice or tile (`Node`, `TailGroup`, or `FreeSpace`).
#[allow(clippy::too_many_arguments)]
pub fn show_chart_slice_tooltip(
    ui: &mut Ui,
    tree: &FileTree,
    role: SliceRole,
    node_id: NodeId,
    display_name: &str,
    size_bytes: u64,
    view_total_bytes: u64,
    theme: &Theme,
) {
    let pct = (view_total_bytes > 0).then(|| (size_bytes as f64 / view_total_bytes as f64 * 100.0).min(100.0));

    match role {
        SliceRole::FreeSpace => {
            let exp = explain::explain_free_space();
            let meta = BlockTooltipMeta {
                display_name,
                size_bytes,
                share_pct: pct,
                file_count: None,
                last_activity_ts: 0,
                path_str: None,
                interaction_hint: None,
            };
            render_block_explanation_ui(ui, &exp, &meta, theme);
        }

        SliceRole::TailGroup { parent, count, .. } => {
            let parent_name = if tree.is_alive(parent) {
                tree.get(parent).name.to_string()
            } else {
                "current directory".into()
            };
            let exp = explain::explain_tail_group(count, &parent_name);
            let meta = BlockTooltipMeta {
                display_name,
                size_bytes,
                share_pct: pct,
                file_count: None,
                last_activity_ts: 0,
                path_str: None,
                interaction_hint: Some("Left-click to zoom into these smaller items"),
            };
            render_block_explanation_ui(ui, &exp, &meta, theme);
        }

        SliceRole::Node(kind) => {
            let exp = explain::explain_tree_node(tree, node_id);
            let (file_count, last_ts, path_opt) = if tree.is_alive(node_id) {
                let n = tree.get(node_id);
                let fc = matches!(
                    kind,
                    NodeKind::Directory
                        | NodeKind::VolumeRoot
                        | NodeKind::SystemRoot
                        | NodeKind::SmallFiles
                )
                .then_some(n.file_count);
                let p = tree
                    .node_path(node_id)
                    .map(|pb| pb.to_string_lossy().into_owned());
                (fc, n.last_activity, p)
            } else {
                (None, 0, None)
            };

            let hint = match kind {
                NodeKind::Directory | NodeKind::VolumeRoot | NodeKind::SystemRoot => {
                    Some("Left-click to drill in · Right-click to Move, Symlink, Trash or Delete")
                }
                NodeKind::SmallFiles => Some("Left-click to expand individual small files from disk"),
                NodeKind::File => Some("Right-click to Reveal in Finder, Move, Stage or Trash"),
                _ => None,
            };

            let meta = BlockTooltipMeta {
                display_name,
                size_bytes,
                share_pct: pct,
                file_count,
                last_activity_ts: last_ts,
                path_str: path_opt.as_deref(),
                interaction_hint: hint,
            };
            render_block_explanation_ui(ui, &exp, &meta, theme);
        }
    }
}

/// Renders a rich tooltip for a filesystem path row in Search, Unused, or Reclaimable panels.
pub fn show_path_row_tooltip(
    ui: &mut Ui,
    path: &Path,
    display_name: &str,
    is_dir: bool,
    size_bytes: u64,
    file_count: Option<u32>,
    last_activity_ts: i64,
    theme: &Theme,
) {
    let exp = explain::explain_path_cached(path, is_dir);
    let p_str = path.to_string_lossy();
    let meta = BlockTooltipMeta {
        display_name,
        size_bytes,
        share_pct: None,
        file_count,
        last_activity_ts,
        path_str: Some(p_str.as_ref()),
        interaction_hint: None,
    };
    render_block_explanation_ui(ui, &exp, &meta, theme);
}

fn advice_color(kind: BlockAdviceKind, theme: &Theme) -> Color32 {
    match kind {
        BlockAdviceKind::SafeToClean => theme.success,
        BlockAdviceKind::GoodToRelocate => theme.accent,
        BlockAdviceKind::ReviewCarefully => theme.warning,
        BlockAdviceKind::ProtectedKeep => theme.danger,
        BlockAdviceKind::Informational => theme.text_secondary,
    }
}
