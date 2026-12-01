//! Collage layout algorithms ("Bento Grid") for arranging multiple images.
//!
//! Each image preserves its current display aspect ratio while preserving the
//! selection's combined content area. Supports four layout patterns via
//! [`BentoPattern`], defaulting to [`BentoPattern::Justified`] (balanced
//! equal-width rows partitioned to keep row heights uniform).

use crate::ObjectId;
use crate::math::{Transform2D, Vec2};

/// Default gap between images (in canvas units).
pub const DEFAULT_BENTO_GAP: f32 = 16.0;

const MIN_CELL: f32 = 1.0;
const DP_EXACT_LIMIT: usize = 96;

/// Selectable arrangement patterns for the image Bento Grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BentoPattern {
    /// Balanced row-justified grid using optimal row partitioning to keep row heights uniform.
    #[default]
    Justified,
    /// Equal-width vertical waterfall columns placed into the shortest column.
    Masonry,
    /// Equal-size matrix cells with each image aspect-fitted and centered inside its cell.
    UniformGrid,
    /// Editorial hero layout: the lead image spans the left height beside balanced rows.
    Featured,
}

/// All [`BentoPattern`] choices in UI display order.
pub const ALL_BENTO_PATTERNS: [BentoPattern; 4] = [
    BentoPattern::Justified,
    BentoPattern::Masonry,
    BentoPattern::UniformGrid,
    BentoPattern::Featured,
];

impl BentoPattern {
    /// Stable identifier slug used for element IDs.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Justified => "justified",
            Self::Masonry => "masonry",
            Self::UniformGrid => "uniform-grid",
            Self::Featured => "featured",
        }
    }

    /// Short user-facing label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Justified => "Bento",
            Self::Masonry => "Masonry",
            Self::UniformGrid => "Grid",
            Self::Featured => "Hero",
        }
    }

    /// One-line description shown in tooltips.
    pub const fn description(self) -> &'static str {
        match self {
            Self::Justified => "Balanced justified rows with uniform height",
            Self::Masonry => "Equal-width waterfall columns",
            Self::UniformGrid => "Equal-size cells with centered fit",
            Self::Featured => "Lead hero image beside balanced rows",
        }
    }

    /// Tabler outline icon name for this pattern.
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Justified => "layout-grid",
            Self::Masonry => "layout-board",
            Self::UniformGrid => "apps",
            Self::Featured => "layout-sidebar",
        }
    }
}

/// One image entry fed into [`compute_bento_layout`] or [`compute_bento_layout_with`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BentoItem {
    pub id: ObjectId,
    /// Display width / height (current on-canvas aspect ratio).
    pub aspect: f32,
    /// Current on-canvas area — used to preserve overall collage size.
    pub area: f32,
}

/// Output rectangle for one image inside a Bento layout, with collage top-left at `(0, 0)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BentoPlacement {
    pub id: ObjectId,
    pub origin: Vec2,
    pub size: Vec2,
}

/// Packs `items` (in order) using the default [`BentoPattern::Justified`] layout with `gap` spacing.
///
/// Returned placements have their combined top-left at `(0, 0)`.
pub fn compute_bento_layout(items: &[BentoItem], gap: f32) -> Vec<BentoPlacement> {
    compute_bento_layout_with(items, gap, BentoPattern::Justified)
}

/// Packs `items` (in order) using `pattern` and `gap` spacing.
///
/// Each item keeps its display aspect ratio (`aspect`) and the collage stays close to the
/// original combined area (`sum(area)`). Returned placements have combined top-left at `(0, 0)`.
pub fn compute_bento_layout_with(
    items: &[BentoItem],
    gap: f32,
    pattern: BentoPattern,
) -> Vec<BentoPlacement> {
    let n = items.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        let aspect = sanitize_aspect(items[0].aspect);
        let area = items[0].area.max(MIN_CELL);
        let h = (area / aspect).sqrt().max(MIN_CELL);
        let w = (h * aspect).max(MIN_CELL);
        return vec![BentoPlacement {
            id: items[0].id,
            origin: Vec2::ZERO,
            size: Vec2::new(w, h),
        }];
    }

    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    let total_area: f32 = items
        .iter()
        .map(|item| {
            if item.area.is_finite() {
                item.area.max(MIN_CELL)
            } else {
                MIN_CELL
            }
        })
        .sum::<f32>()
        .max(MIN_CELL);

    match pattern {
        BentoPattern::Justified => layout_justified(items, gap, total_area),
        BentoPattern::Masonry => layout_masonry(items, gap, total_area),
        BentoPattern::UniformGrid => layout_uniform_grid(items, gap, total_area),
        BentoPattern::Featured => layout_featured(items, gap, total_area),
    }
}

/// Computes the [`Transform2D`] that places an object with `local_size` and `current_scale`
/// exactly into `(target_origin, target_size)` (preserving flip signs and resetting rotation to 0).
///
/// Accounts for [`Transform2D::map_point`] pivoting around `local_size * 0.5`.
pub fn bento_transform_for_box(
    local_size: Vec2,
    current_scale: Vec2,
    target_origin: Vec2,
    target_size: Vec2,
) -> Transform2D {
    let sign_x = if current_scale.x < 0.0 { -1.0 } else { 1.0 };
    let sign_y = if current_scale.y < 0.0 { -1.0 } else { 1.0 };
    let target_w = target_size.x.max(MIN_CELL);
    let target_h = target_size.y.max(MIN_CELL);
    let sx = sign_x * (target_w / local_size.x.max(1e-4));
    let sy = sign_y * (target_h / local_size.y.max(1e-4));
    Transform2D {
        translation: Vec2::new(
            target_origin.x + (target_w - local_size.x) * 0.5,
            target_origin.y + (target_h - local_size.y) * 0.5,
        ),
        rotation: 0.0,
        scale: Vec2::new(sx, sy),
    }
}

fn sanitize_aspect(aspect: f32) -> f32 {
    if aspect.is_finite() {
        aspect.max(1e-4)
    } else {
        1.0
    }
}

fn build_aspect_prefix(items: &[BentoItem]) -> Vec<f32> {
    let mut prefix = Vec::with_capacity(items.len() + 1);
    prefix.push(0.0);
    let mut acc = 0.0_f32;
    for item in items {
        acc += sanitize_aspect(item.aspect);
        prefix.push(acc);
    }
    prefix
}

fn candidate_counts(n: usize, ideal: usize, head_limit: usize, radius: usize) -> Vec<usize> {
    let mut candidates = Vec::new();
    let max_head = n.min(head_limit);
    for c in 1..=max_head {
        candidates.push(c);
    }
    let lo = ideal.saturating_sub(radius).max(1);
    let hi = (ideal + radius).min(n);
    for c in lo..=hi {
        candidates.push(c);
    }
    candidates.push(n);
    candidates.sort_unstable();
    candidates.dedup();
    candidates
}

fn row_balance_cost(row_aspect: f32, target_aspect: f32) -> f32 {
    let ratio = row_aspect.max(1e-6) / target_aspect.max(1e-6);
    let d = ratio.ln();
    d * d
}

/// Partitions `n` items (with aspect-ratio `prefix` sums) into `rows` contiguous non-empty rows
/// whose aspect sums stay as close as possible to `total_aspect / rows`, avoiding thin/tall
/// orphan rows.
fn partition_rows_balanced(prefix: &[f32], n: usize, rows: usize) -> Vec<(usize, usize)> {
    if rows <= 1 || n <= 1 {
        return vec![(0, n)];
    }
    if rows >= n {
        return (0..n).map(|i| (i, i + 1)).collect();
    }

    let target = (prefix[n] / (rows as f32)).max(1e-6);

    if n <= DP_EXACT_LIMIT {
        let stride = n + 1;
        let mut dp = vec![f32::INFINITY; (rows + 1) * stride];
        let mut split = vec![0usize; (rows + 1) * stride];
        dp[0] = 0.0;

        for r in 1..=rows {
            let i_max = n - (rows - r);
            for i in r..=i_max {
                let mut best = f32::INFINITY;
                let mut best_j = r - 1;
                for j in (r - 1)..i {
                    let prev = dp[(r - 1) * stride + j];
                    if !prev.is_finite() {
                        continue;
                    }
                    let cost = prev + row_balance_cost(prefix[i] - prefix[j], target);
                    if cost < best {
                        best = cost;
                        best_j = j;
                    }
                }
                dp[r * stride + i] = best;
                split[r * stride + i] = best_j;
            }
        }

        let mut ranges = Vec::with_capacity(rows);
        let mut cur = n;
        for r in (1..=rows).rev() {
            let start = split[r * stride + cur];
            ranges.push((start, cur));
            cur = start;
        }
        ranges.reverse();
        return ranges;
    }

    // Greedy prefix split + pairwise boundary relaxation for large selections (> 96 images).
    let mut cuts = Vec::with_capacity(rows + 1);
    cuts.push(0);
    for r in 1..rows {
        let desired = (r as f32) * target;
        let min_k = cuts[r - 1] + 1;
        let max_k = n - (rows - r);
        let mut best_k = min_k;
        let mut best_err = f32::INFINITY;
        for (k, &val) in prefix.iter().enumerate().take(max_k + 1).skip(min_k) {
            let err = (val - desired).abs();
            if err < best_err {
                best_err = err;
                best_k = k;
            } else if val > desired {
                break;
            }
        }
        cuts.push(best_k);
    }
    cuts.push(n);

    for _ in 0..16 {
        let mut changed = false;
        for r in 1..rows {
            let left_start = cuts[r - 1];
            let right_end = cuts[r + 1];
            loop {
                let k = cuts[r];
                let cur_cost = row_balance_cost(prefix[k] - prefix[left_start], target)
                    + row_balance_cost(prefix[right_end] - prefix[k], target);
                if k > left_start + 1 {
                    let left_cost = row_balance_cost(prefix[k - 1] - prefix[left_start], target)
                        + row_balance_cost(prefix[right_end] - prefix[k - 1], target);
                    if left_cost + 1e-6 < cur_cost {
                        cuts[r] = k - 1;
                        changed = true;
                        continue;
                    }
                }
                if k + 1 < right_end {
                    let right_cost = row_balance_cost(prefix[k + 1] - prefix[left_start], target)
                        + row_balance_cost(prefix[right_end] - prefix[k + 1], target);
                    if right_cost + 1e-6 < cur_cost {
                        cuts[r] = k + 1;
                        changed = true;
                        continue;
                    }
                }
                break;
            }
        }
        if !changed {
            break;
        }
    }

    (0..rows).map(|r| (cuts[r], cuts[r + 1])).collect()
}

fn layout_justified(items: &[BentoItem], gap: f32, total_area: f32) -> Vec<BentoPlacement> {
    let n = items.len();
    let prefix = build_aspect_prefix(items);
    let ideal_rows = (prefix[n].sqrt().round() as usize).clamp(1, n);
    let row_candidates = candidate_counts(n, ideal_rows, 24, 12);

    let mut best_score = f32::INFINITY;
    let mut best_size_delta = f32::INFINITY;
    let mut best: Vec<BentoPlacement> = Vec::new();

    for rows in row_candidates {
        let ranges = partition_rows_balanced(&prefix, n, rows);
        let row_meta: Vec<(f32, usize)> = ranges
            .iter()
            .map(|&(start, end)| ((prefix[end] - prefix[start]).max(1e-4), end - start))
            .collect();
        let max_row_gap = row_meta
            .iter()
            .map(|&(_, k)| ((k as f32) - 1.0).max(0.0) * gap)
            .fold(0.0_f32, f32::max);
        let min_width = max_row_gap + MIN_CELL;
        let width = solve_width_for_area(&row_meta, gap, total_area, min_width);
        let (placements, width, height, min_row_h, max_row_h) =
            layout_rows_at_width(items, &ranges, gap, width);
        if placements.is_empty() || width <= 0.0 || height <= 0.0 {
            continue;
        }

        let outer_ratio = width.max(height) / width.min(height).max(1e-6);
        let height_spread = max_row_h / min_row_h.max(1e-6);
        let score = outer_ratio * (1.0 + 0.85 * (height_spread - 1.0));
        let content_area: f32 = placements.iter().map(|p| p.size.x * p.size.y).sum();
        let size_delta = (content_area - total_area).abs() / total_area;

        if score < best_score - 1e-4
            || ((score - best_score).abs() <= 1e-4 && size_delta < best_size_delta)
        {
            best_score = score;
            best_size_delta = size_delta;
            best = placements;
        }
    }

    best
}

fn layout_masonry(items: &[BentoItem], gap: f32, total_area: f32) -> Vec<BentoPlacement> {
    let n = items.len();
    let sum_inv_aspect: f32 = items
        .iter()
        .map(|item| 1.0 / sanitize_aspect(item.aspect))
        .sum::<f32>()
        .max(1e-6);
    let col_w = (total_area / sum_inv_aspect).sqrt().max(MIN_CELL);

    let ideal_cols = ((n as f32).sqrt().round() as usize).clamp(1, n);
    let col_candidates = candidate_counts(n, ideal_cols, 24, 8);

    let mut best_score = f32::INFINITY;
    let mut best: Vec<BentoPlacement> = Vec::new();

    for cols in col_candidates {
        let mut col_y = vec![0.0_f32; cols];
        let mut col_count = vec![0usize; cols];
        let mut placements = Vec::with_capacity(n);

        for item in items {
            let mut best_col = 0usize;
            for c in 1..cols {
                if col_y[c] < col_y[best_col] - 1e-4 {
                    best_col = c;
                }
            }
            let aspect = sanitize_aspect(item.aspect);
            let h = (col_w / aspect).max(MIN_CELL);
            let w = (h * aspect).max(MIN_CELL);
            let x = (best_col as f32) * (col_w + gap);
            let y = col_y[best_col];
            placements.push(BentoPlacement {
                id: item.id,
                origin: Vec2::new(x, y),
                size: Vec2::new(w, h),
            });
            col_y[best_col] = y + h + gap;
            col_count[best_col] += 1;
        }

        if col_count.contains(&0) {
            continue;
        }

        let mut min_col_h = f32::INFINITY;
        let mut max_col_h = 0.0_f32;
        for &y_end in &col_y {
            let h = (y_end - gap).max(MIN_CELL);
            min_col_h = min_col_h.min(h);
            max_col_h = max_col_h.max(h);
        }
        let width = ((cols as f32) * col_w + ((cols - 1) as f32) * gap).max(MIN_CELL);
        let height = max_col_h.max(MIN_CELL);
        let outer_ratio = width.max(height) / width.min(height).max(1e-6);
        let col_spread = max_col_h / min_col_h.max(1e-6);
        let score = outer_ratio * (1.0 + 0.5 * (col_spread - 1.0));

        if score < best_score {
            best_score = score;
            best = placements;
        }
    }

    best
}

fn layout_uniform_grid(items: &[BentoItem], gap: f32, total_area: f32) -> Vec<BentoPlacement> {
    let n = items.len();
    let mean_ln_aspect: f32 = items
        .iter()
        .map(|item| sanitize_aspect(item.aspect).ln())
        .sum::<f32>()
        / (n as f32);
    let cell_aspect = mean_ln_aspect.exp().clamp(0.5, 2.0);

    let mut unit_sizes = Vec::with_capacity(n);
    let mut unit_total_area = 0.0_f32;
    for item in items {
        let aspect = sanitize_aspect(item.aspect);
        let (uw, uh) = if aspect >= cell_aspect {
            (cell_aspect, cell_aspect / aspect)
        } else {
            (aspect, 1.0)
        };
        unit_total_area += uw * uh;
        unit_sizes.push((uw, uh));
    }
    let scale = (total_area / unit_total_area.max(1e-6)).sqrt();
    let cell_w = (cell_aspect * scale).max(MIN_CELL);
    let cell_h = scale.max(MIN_CELL);

    let ideal_cols = ((n as f32).sqrt().round() as usize).clamp(1, n);
    let col_candidates = candidate_counts(n, ideal_cols, 24, 8);

    let mut best_cols = 1usize;
    let mut best_score = f32::INFINITY;
    for cols in col_candidates {
        let rows = n.div_ceil(cols);
        let empty_slots = rows * cols - n;
        let width = ((cols as f32) * cell_w + ((cols - 1) as f32) * gap).max(MIN_CELL);
        let height = ((rows as f32) * cell_h + ((rows - 1) as f32) * gap).max(MIN_CELL);
        let outer_ratio = width.max(height) / width.min(height).max(1e-6);
        let score = outer_ratio * (1.0 + 0.15 * (empty_slots as f32) / ((rows * cols) as f32));
        if score < best_score {
            best_score = score;
            best_cols = cols;
        }
    }

    let mut placements = Vec::with_capacity(n);
    for (idx, (item, &(uw, uh))) in items.iter().zip(&unit_sizes).enumerate() {
        let col = idx % best_cols;
        let row = idx / best_cols;
        let aspect = sanitize_aspect(item.aspect);
        let mut h = (uh * scale).max(MIN_CELL);
        let mut w = (h * aspect).max(MIN_CELL);
        if uw * scale > w {
            w = (uw * scale).max(MIN_CELL);
            h = (w / aspect).max(MIN_CELL);
        }
        let cell_x = (col as f32) * (cell_w + gap);
        let cell_y = (row as f32) * (cell_h + gap);
        let x = cell_x + (cell_w - w).max(0.0) * 0.5;
        let y = cell_y + (cell_h - h).max(0.0) * 0.5;
        placements.push(BentoPlacement {
            id: item.id,
            origin: Vec2::new(x, y),
            size: Vec2::new(w, h),
        });
    }
    let min_x = placements
        .iter()
        .map(|p| p.origin.x)
        .fold(f32::INFINITY, f32::min);
    let min_y = placements
        .iter()
        .map(|p| p.origin.y)
        .fold(f32::INFINITY, f32::min);
    if min_x.is_finite() && min_y.is_finite() && (min_x > 0.0 || min_y > 0.0) {
        for p in &mut placements {
            p.origin.x -= min_x;
            p.origin.y -= min_y;
        }
    }
    placements
}

fn layout_featured(items: &[BentoItem], gap: f32, total_area: f32) -> Vec<BentoPlacement> {
    if items.len() <= 2 {
        return layout_justified(items, gap, total_area);
    }

    let hero = items[0];
    let hero_aspect = sanitize_aspect(hero.aspect);
    let side = &items[1..];
    let side_prefix = build_aspect_prefix(side);
    let ideal_side_rows = (side_prefix[side.len()].sqrt().round() as usize).clamp(1, side.len());
    let row_candidates = candidate_counts(side.len(), ideal_side_rows, 16, 6);

    let mut best_score = f32::INFINITY;
    let mut best_placements: Vec<BentoPlacement> = Vec::new();

    for side_rows in row_candidates {
        let ranges = partition_rows_balanced(&side_prefix, side.len(), side_rows);
        let side_meta: Vec<(f32, usize)> = ranges
            .iter()
            .map(|&(start, end)| {
                (
                    (side_prefix[end] - side_prefix[start]).max(1e-4),
                    end - start,
                )
            })
            .collect();
        let max_side_gap = side_meta
            .iter()
            .map(|&(_, k)| ((k as f32) - 1.0).max(0.0) * gap)
            .fold(0.0_f32, f32::max);
        let min_right_w = max_side_gap + MIN_CELL;
        let right_w =
            solve_featured_right_width(hero_aspect, &side_meta, gap, total_area, min_right_w);
        let (side_placements, actual_right_w, h, min_row_h, max_row_h) =
            layout_rows_at_width(side, &ranges, gap, right_w);
        if side_placements.is_empty() || h <= 0.0 {
            continue;
        }

        let hero_h = h.max(MIN_CELL);
        let hero_w = (hero_aspect * hero_h).max(MIN_CELL);
        let total_w = hero_w + gap + actual_right_w;
        let hero_share = hero_w / total_w.max(1e-6);
        let outer_ratio = total_w.max(hero_h) / total_w.min(hero_h).max(1e-6);
        let side_spread = max_row_h / min_row_h.max(1e-6);
        let share_penalty = if hero_share < 0.25 {
            (0.25 - hero_share) * 4.0
        } else if hero_share > 0.65 {
            (hero_share - 0.65) * 4.0
        } else {
            0.0
        };
        let score = outer_ratio * (1.0 + 0.75 * (side_spread - 1.0) + share_penalty);

        if score < best_score {
            best_score = score;
            let mut combined = Vec::with_capacity(items.len());
            combined.push(BentoPlacement {
                id: hero.id,
                origin: Vec2::ZERO,
                size: Vec2::new(hero_w, hero_h),
            });
            let right_offset_x = hero_w + gap;
            for mut p in side_placements {
                p.origin.x += right_offset_x;
                combined.push(p);
            }
            best_placements = combined;
        }
    }

    if best_placements.is_empty() {
        layout_justified(items, gap, total_area)
    } else {
        best_placements
    }
}

fn solve_featured_right_width(
    hero_aspect: f32,
    side_meta: &[(f32, usize)],
    gap: f32,
    total_area: f32,
    min_right_w: f32,
) -> f32 {
    let row_gaps = ((side_meta.len() as f32) - 1.0).max(0.0) * gap;
    let area_at = |w_right: f32| -> f32 {
        let mut side_h = row_gaps;
        let mut side_area = 0.0_f32;
        for &(a, k) in side_meta {
            let inner = (w_right - ((k as f32) - 1.0).max(0.0) * gap).max(MIN_CELL);
            side_h += inner / a;
            side_area += (inner * inner) / a;
        }
        hero_aspect * side_h * side_h + side_area
    };

    let mut lo = min_right_w;
    if area_at(lo) >= total_area {
        return lo;
    }
    let mut hi = (lo + total_area.sqrt() * 2.0).max(lo * 2.0);
    for _ in 0..32 {
        if area_at(hi) >= total_area {
            break;
        }
        hi *= 2.0;
    }
    for _ in 0..32 {
        let mid = 0.5 * (lo + hi);
        if area_at(mid) < total_area {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Solves `sum_r ((W - (k_r - 1)*gap)^2 / A_r) = total_area` monotonically above `min_width`.
fn solve_width_for_area(
    row_meta: &[(f32, usize)],
    gap: f32,
    total_area: f32,
    min_width: f32,
) -> f32 {
    let area_at = |w: f32| -> f32 {
        row_meta
            .iter()
            .map(|(a, k)| {
                let inner = (w - ((*k as f32) - 1.0).max(0.0) * gap).max(MIN_CELL);
                (inner * inner) / a
            })
            .sum()
    };

    let mut lo = min_width;
    if area_at(lo) >= total_area {
        return lo;
    }
    let mut hi = (lo + total_area.sqrt() * 2.0).max(lo * 2.0);
    for _ in 0..32 {
        if area_at(hi) >= total_area {
            break;
        }
        hi *= 2.0;
    }
    for _ in 0..32 {
        let mid = 0.5 * (lo + hi);
        if area_at(mid) < total_area {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn layout_rows_at_width(
    items: &[BentoItem],
    ranges: &[(usize, usize)],
    gap: f32,
    width: f32,
) -> (Vec<BentoPlacement>, f32, f32, f32, f32) {
    let mut placements = Vec::with_capacity(items.len());
    let mut y = 0.0_f32;
    let mut max_row_width = 0.0_f32;
    let mut min_row_h = f32::INFINITY;
    let mut max_row_h = 0.0_f32;

    for &(start, end) in ranges {
        let row = &items[start..end];
        if row.is_empty() {
            continue;
        }
        let aspect_sum: f32 = row
            .iter()
            .map(|item| sanitize_aspect(item.aspect))
            .sum::<f32>()
            .max(1e-4);
        let k = row.len() as f32;
        let inner_w = (width - (k - 1.0).max(0.0) * gap).max(MIN_CELL);
        let row_h = (inner_w / aspect_sum).max(MIN_CELL);
        min_row_h = min_row_h.min(row_h);
        max_row_h = max_row_h.max(row_h);

        let mut x = 0.0_f32;
        for item in row {
            let w = (sanitize_aspect(item.aspect) * row_h).max(MIN_CELL);
            placements.push(BentoPlacement {
                id: item.id,
                origin: Vec2::new(x, y),
                size: Vec2::new(w, row_h),
            });
            x += w + gap;
        }
        max_row_width = max_row_width.max((x - gap).max(0.0));
        y += row_h + gap;
    }

    let height = (y - gap).max(MIN_CELL);
    (
        placements,
        max_row_width.max(MIN_CELL),
        height,
        min_row_h,
        max_row_h,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(index: u32) -> ObjectId {
        ObjectId::from_parts(index, 1).unwrap()
    }

    fn assert_valid_layout(items: &[BentoItem], placements: &[BentoPlacement], label: &str) {
        assert_eq!(placements.len(), items.len(), "{label}: count mismatch");
        if items.is_empty() {
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        for (item, p) in items.iter().zip(placements) {
            assert!(
                p.size.x.is_finite()
                    && p.size.y.is_finite()
                    && p.size.x >= MIN_CELL - 1e-3
                    && p.size.y >= MIN_CELL - 1e-3,
                "{label}: invalid size {:?}",
                p.size
            );
            assert!(
                p.origin.x.is_finite() && p.origin.y.is_finite(),
                "{label}: invalid origin {:?}",
                p.origin
            );
            assert!(
                ((p.size.x / p.size.y) - item.aspect).abs() < 1e-2,
                "{label}: aspect drift {} vs {}",
                p.size.x / p.size.y,
                item.aspect
            );
            min_x = min_x.min(p.origin.x);
            min_y = min_y.min(p.origin.y);
        }
        assert!(min_x.abs() < 1e-2, "{label}: min_x = {min_x}");
        assert!(min_y.abs() < 1e-2, "{label}: min_y = {min_y}");

        for i in 0..placements.len() {
            for j in (i + 1)..placements.len() {
                let a = placements[i];
                let b = placements[j];
                let overlap_x = a.origin.x < b.origin.x + b.size.x - 1e-3
                    && b.origin.x < a.origin.x + a.size.x - 1e-3;
                let overlap_y = a.origin.y < b.origin.y + b.size.y - 1e-3
                    && b.origin.y < a.origin.y + a.size.y - 1e-3;
                assert!(
                    !(overlap_x && overlap_y),
                    "{label}: overlap between {i} ({a:?}) and {j} ({b:?})"
                );
            }
        }
    }

    #[test]
    fn empty_and_single_item_preserve_area_and_aspect() {
        for pattern in ALL_BENTO_PATTERNS {
            assert!(compute_bento_layout_with(&[], 16.0, pattern).is_empty());

            let single = compute_bento_layout_with(
                &[BentoItem {
                    id: id(1),
                    aspect: 2.0,
                    area: 20_000.0,
                }],
                16.0,
                pattern,
            );
            assert_eq!(single.len(), 1);
            assert_eq!(single[0].origin, Vec2::ZERO);
            let p = single[0].size;
            assert!((p.x / p.y - 2.0).abs() < 1e-3);
            assert!((p.x * p.y - 20_000.0).abs() < 1e-1);
        }
    }

    #[test]
    fn seventy_eight_images_have_no_giant_orphan_bottom_row() {
        // Reproduces 77 landscape thumbnails + 1 square/tall image at the bottom.
        let mut items = Vec::with_capacity(78);
        for i in 0..77u32 {
            items.push(BentoItem {
                id: id(i + 1),
                aspect: 16.0 / 9.0,
                area: 24_000.0,
            });
        }
        items.push(BentoItem {
            id: id(78),
            aspect: 1.0,
            area: 24_000.0,
        });

        let placements = compute_bento_layout(&items, DEFAULT_BENTO_GAP);
        assert_valid_layout(&items, &placements, "78-justified");

        let min_h = placements
            .iter()
            .map(|p| p.size.y)
            .fold(f32::INFINITY, f32::min);
        let max_h = placements.iter().map(|p| p.size.y).fold(0.0_f32, f32::max);
        assert!(
            max_h / min_h < 2.0,
            "row height spread too wide: min_h={min_h}, max_h={max_h}"
        );

        let total_w = placements
            .iter()
            .map(|p| p.origin.x + p.size.x)
            .fold(0.0_f32, f32::max);
        let total_h = placements
            .iter()
            .map(|p| p.origin.y + p.size.y)
            .fold(0.0_f32, f32::max);
        let outer_ratio = total_w.max(total_h) / total_w.min(total_h);
        assert!(
            outer_ratio < 1.5,
            "expected balanced near-square frame, got {total_w}x{total_h} (ratio {outer_ratio})"
        );
    }

    #[test]
    fn justified_handles_large_count_above_dp_threshold() {
        let items: Vec<BentoItem> = (0..120u32)
            .map(|i| BentoItem {
                id: id(i + 1),
                aspect: match i % 4 {
                    0 => 16.0 / 9.0,
                    1 => 4.0 / 3.0,
                    2 => 1.0,
                    _ => 3.0 / 4.0,
                },
                area: 20_000.0,
            })
            .collect();

        let placements = compute_bento_layout_with(&items, 12.0, BentoPattern::Justified);
        assert_valid_layout(&items, &placements, "120-justified");
        let min_h = placements
            .iter()
            .map(|p| p.size.y)
            .fold(f32::INFINITY, f32::min);
        let max_h = placements.iter().map(|p| p.size.y).fold(0.0_f32, f32::max);
        assert!(
            max_h / min_h < 2.0,
            "large justified height spread too wide: min_h={min_h}, max_h={max_h}"
        );
    }

    #[test]
    fn all_patterns_preserve_aspect_and_avoid_overlap() {
        let base = [
            16.0 / 9.0,
            3.0 / 4.0,
            1.0,
            4.0 / 3.0,
            9.0 / 16.0,
            21.0 / 9.0,
        ];
        for count in [2usize, 3, 5, 12, 78] {
            let items: Vec<BentoItem> = (0..count)
                .map(|i| BentoItem {
                    id: id((i + 1) as u32),
                    aspect: base[i % base.len()],
                    area: 30_000.0,
                })
                .collect();
            for pattern in ALL_BENTO_PATTERNS {
                let placements = compute_bento_layout_with(&items, 12.0, pattern);
                assert_valid_layout(&items, &placements, &format!("{pattern:?}-n{count}"));
            }
        }
    }

    #[test]
    fn featured_pattern_aligns_hero_flush_with_side_stack() {
        let items = vec![
            BentoItem {
                id: id(1),
                aspect: 3.0 / 4.0,
                area: 40_000.0,
            },
            BentoItem {
                id: id(2),
                aspect: 16.0 / 9.0,
                area: 25_000.0,
            },
            BentoItem {
                id: id(3),
                aspect: 4.0 / 3.0,
                area: 25_000.0,
            },
            BentoItem {
                id: id(4),
                aspect: 1.0,
                area: 25_000.0,
            },
            BentoItem {
                id: id(5),
                aspect: 16.0 / 9.0,
                area: 25_000.0,
            },
        ];
        let gap = 16.0;
        let placements = compute_bento_layout_with(&items, gap, BentoPattern::Featured);
        assert_valid_layout(&items, &placements, "featured-flush");
        let hero = placements[0];
        assert_eq!(hero.origin, Vec2::ZERO);
        let side_max_y = placements[1..]
            .iter()
            .map(|p| p.origin.y + p.size.y)
            .fold(0.0_f32, f32::max);
        assert!((hero.size.y - side_max_y).abs() < 1e-2);
        for p in &placements[1..] {
            assert!(p.origin.x >= hero.size.x + gap - 1e-3);
        }
    }

    #[test]
    fn bento_transform_for_box_matches_world_aabb() {
        let local = Vec2::new(320.0, 180.0);
        let target_origin = Vec2::new(150.0, -40.0);
        let target_size = Vec2::new(240.0, 135.0);
        let t = bento_transform_for_box(local, Vec2::new(-1.2, 0.8), target_origin, target_size);
        assert!(t.scale.x < 0.0);
        assert!(t.scale.y > 0.0);
        let aabb = t.world_aabb(local);
        assert!((aabb.min.x - target_origin.x).abs() < 1e-3);
        assert!((aabb.min.y - target_origin.y).abs() < 1e-3);
        assert!((aabb.max.x - (target_origin.x + target_size.x)).abs() < 1e-3);
        assert!((aabb.max.y - (target_origin.y + target_size.y)).abs() < 1e-3);
    }
}
