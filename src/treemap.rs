//! The treemap's layout (#35): where each candidate's block goes on the
//! screen, sized by its reclaimable size. Pure (an area and sizes in,
//! cell rectangles out), so it is unit-tested; `src/tui.rs` draws it.
//!
//! It is a squarified treemap (Bruls, Huizing and van Wijk): blocks are laid
//! out in rows along the shorter side, a row growing while that keeps its
//! blocks closer to square. A terminal cell is about twice as tall as it is
//! wide, so the layout runs on a grid of half-height units and blocks look
//! square on screen. Edges are rounded to whole cells; neighbours share the
//! same edge before rounding, so blocks never overlap and fill the area.

use ratatui::layout::Rect;

/// Where each block goes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tiles {
    /// One block per size, for the first `blocks.len()` sizes, in order.
    pub blocks: Vec<Rect>,
    /// The `N more` block, holding every size after those, when some sizes
    /// were too small to get a block of their own.
    pub more: Option<Rect>,
}

/// Lays out `sizes`, largest first, over `area`. A size too small for a
/// block of at least 1x1 cell is folded, with every size after it, into one
/// `N more` block. That block gets at least about two cells' worth of area,
/// so it shows even when the sizes it holds are tiny; every other block's
/// area is proportional to its size within rounding.
///
/// A zero size counts as one byte, so it still has a weight.
#[must_use]
pub fn layout(area: Rect, sizes: &[u64]) -> Tiles {
    debug_assert!(
        sizes.windows(2).all(|w| w[0] >= w[1]),
        "sizes go largest first"
    );
    if sizes.is_empty() || area.is_empty() {
        return Tiles::default();
    }
    let cells = f64::from(area.width) * f64::from(area.height);
    let mut shown = sizes.len();
    // The least area the `N more` block gets, in cells.
    let mut floor_cells = 2.0;
    loop {
        let mut weights: Vec<f64> = sizes[..shown].iter().map(|&s| weight(s)).collect();
        let folding = shown < sizes.len();
        if folding {
            let rest: f64 = sizes[shown..].iter().map(|&s| weight(s)).sum();
            let floor = weights.iter().sum::<f64>() / cells * floor_cells;
            weights.push(rest.max(floor));
        }
        let mut rects = squarify(area, &weights);
        match rects.iter().position(|r| r.is_empty()) {
            None => {
                let more = if folding { rects.pop() } else { None };
                return Tiles {
                    blocks: rects,
                    more,
                };
            }
            // A candidate's block is empty: fold it and everything after.
            Some(i) if i < shown => shown = i,
            // Only the `N more` block is empty: give it more room, and once
            // that would take the whole area, one more size instead.
            Some(_) => {
                floor_cells *= 2.0;
                if floor_cells > cells {
                    floor_cells = 2.0;
                    shown = shown.saturating_sub(1);
                }
            }
        }
    }
}

/// A size as a layout weight.
#[expect(clippy::cast_precision_loss, reason = "a layout needs no exact bytes")]
fn weight(size: u64) -> f64 {
    size.max(1) as f64
}

/// The squarified layout of `weights` (largest first) over `area`, one cell
/// rectangle per weight, in order. A weight too small for a cell gets an
/// empty rectangle.
fn squarify(area: Rect, weights: &[f64]) -> Vec<Rect> {
    // Half-height units: a cell is 1 wide and 2 tall.
    let (mut x0, mut y0) = (f64::from(area.x), 2.0 * f64::from(area.y));
    let (x_end, y_end) = (f64::from(area.right()), 2.0 * f64::from(area.bottom()));
    let total: f64 = weights.iter().sum();
    let scale = (x_end - x0) * (y_end - y0) / total;
    let areas: Vec<f64> = weights.iter().map(|w| w * scale).collect();
    let mut rects = Vec::with_capacity(areas.len());
    let mut start = 0;
    while start < areas.len() {
        let (w, h) = (x_end - x0, y_end - y0);
        let short = w.min(h);
        let mut end = start + 1;
        while end < areas.len()
            && worst(&areas[start..=end], short) <= worst(&areas[start..end], short)
        {
            end += 1;
        }
        let row = &areas[start..end];
        let last_row = end == areas.len();
        let thickness = row.iter().sum::<f64>() / short;
        if w >= h {
            // A column at the left, its blocks top to bottom.
            let x1 = if last_row { x_end } else { x0 + thickness };
            let mut y = y0;
            for (k, a) in row.iter().enumerate() {
                let y1 = if k + 1 == row.len() {
                    y_end
                } else {
                    y + a / thickness
                };
                rects.push(cell_rect(x0, y, x1, y1));
                y = y1;
            }
            x0 = x1;
        } else {
            // A row at the top, its blocks left to right.
            let y1 = if last_row { y_end } else { y0 + thickness };
            let mut x = x0;
            for (k, a) in row.iter().enumerate() {
                let x1 = if k + 1 == row.len() {
                    x_end
                } else {
                    x + a / thickness
                };
                rects.push(cell_rect(x, y0, x1, y1));
                x = x1;
            }
            y0 = y1;
        }
        start = end;
    }
    rects
}

/// How far from square a row's worst block is, laid along a side of length
/// `short`: 1 is square, more is worse.
fn worst(row: &[f64], short: f64) -> f64 {
    let sum: f64 = row.iter().sum();
    let max = row.iter().copied().fold(f64::MIN, f64::max);
    let min = row.iter().copied().fold(f64::MAX, f64::min);
    let s2 = short * short;
    (s2 * max / (sum * sum)).max(sum * sum / (s2 * min))
}

/// The cells between edges in half-height units, each edge rounded to the
/// nearest cell.
fn cell_rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Rect {
    let (left, right) = (cell(x0), cell(x1));
    let (top, bottom) = (cell(y0 / 2.0), cell(y1 / 2.0));
    Rect::new(
        left,
        top,
        right.saturating_sub(left),
        bottom.saturating_sub(top),
    )
}

/// An edge rounded to a cell. Edges stay within a `Rect`, so in `u16`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "edges lie within a Rect, so 0..=u16::MAX"
)]
fn cell(edge: f64) -> u16 {
    edge.round() as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many blocks cover each cell of `area`.
    fn coverage(area: Rect, tiles: &Tiles) -> Vec<Vec<u32>> {
        let mut grid = vec![vec![0; usize::from(area.width)]; usize::from(area.height)];
        for r in tiles.blocks.iter().chain(&tiles.more) {
            for y in r.top()..r.bottom() {
                for x in r.left()..r.right() {
                    grid[usize::from(y - area.y)][usize::from(x - area.x)] += 1;
                }
            }
        }
        grid
    }

    fn assert_tiles(area: Rect, sizes: &[u64], tiles: &Tiles) {
        for r in tiles.blocks.iter().chain(&tiles.more) {
            assert!(!r.is_empty(), "{sizes:?}: an empty block {r:?}");
            assert!(area.contains(r.as_position()), "{r:?} outside {area:?}");
            assert!(r.right() <= area.right() && r.bottom() <= area.bottom());
        }
        let grid = coverage(area, tiles);
        assert!(
            grid.iter().flatten().all(|&n| n == 1),
            "{sizes:?} in {area:?}: every cell in exactly one block: {grid:?}"
        );
    }

    const AREAS: [Rect; 4] = [
        Rect::new(0, 0, 78, 20),
        Rect::new(3, 2, 61, 13),
        Rect::new(0, 0, 10, 40),
        Rect::new(1, 1, 7, 3),
    ];

    #[test]
    fn blocks_fill_the_area_without_overlap() {
        let lists: [&[u64]; 5] = [
            &[1],
            &[5, 5, 5, 5],
            &[12_400, 6_000, 3_200, 2_100, 1_300, 850, 640],
            &[100, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
            &[9, 0, 0],
        ];
        for area in AREAS {
            for sizes in lists {
                let tiles = layout(area, sizes);
                assert_tiles(area, sizes, &tiles);
                let held = tiles.blocks.len() + usize::from(tiles.more.is_some());
                assert!(held >= 1 && tiles.blocks.len() <= sizes.len());
            }
        }
    }

    #[test]
    fn block_areas_are_proportional_to_size_within_rounding() {
        let sizes = [12_400, 6_000, 3_200, 2_100, 1_300, 850, 640];
        for area in [AREAS[0], AREAS[1], AREAS[2]] {
            let tiles = layout(area, &sizes);
            assert_eq!(tiles.blocks.len(), sizes.len(), "{area:?}: all fit");
            assert_eq!(tiles.more, None);
            let cells = f64::from(area.width) * f64::from(area.height);
            let total: u64 = sizes.iter().sum();
            for (r, &size) in tiles.blocks.iter().zip(&sizes) {
                let want = cells * f64::from(u32::try_from(size).unwrap())
                    / f64::from(u32::try_from(total).unwrap());
                let got = f64::from(r.width) * f64::from(r.height);
                // Rounding each edge moves it at most half a cell.
                let slack = f64::from(r.width) + f64::from(r.height) + 1.0;
                assert!(
                    (got - want).abs() <= slack,
                    "{area:?} size {size}: {got} cells, want {want:.1} ± {slack}"
                );
            }
        }
    }

    #[test]
    fn largest_goes_first_and_blocks_look_squarish() {
        let tiles = layout(AREAS[0], &[4, 4, 4, 4]);
        // 78x20 cells is 78x40 half-height units: four equal blocks of about
        // 39x20 units, so about 39x10 cells each.
        for r in &tiles.blocks {
            assert!((37..=41).contains(&r.width) && r.height == 10, "{r:?}");
        }
    }

    #[test]
    fn too_small_sizes_fold_into_one_more_block() {
        let area = Rect::new(0, 0, 20, 5);
        let sizes = [1_000_000, 500_000, 3, 2, 1, 1];
        let tiles = layout(area, &sizes);
        assert_eq!(tiles.blocks.len(), 2, "{tiles:?}");
        assert!(tiles.more.is_some(), "the 4 tiny sizes share a block");
        assert_tiles(area, &sizes, &tiles);
        // Two sizes, one of them far too small: it still gets a block.
        let tiles = layout(Rect::new(0, 0, 4, 2), &[1000, 1]);
        assert_eq!(tiles.blocks.len(), 1);
        assert!(tiles.more.is_some());
    }

    #[test]
    fn nothing_to_lay_out() {
        assert_eq!(layout(Rect::new(0, 0, 10, 10), &[]), Tiles::default());
        assert_eq!(layout(Rect::new(0, 0, 0, 10), &[5]), Tiles::default());
    }

    #[test]
    fn one_cell_holds_everything() {
        let tiles = layout(Rect::new(4, 4, 1, 1), &[9, 8, 7]);
        let all = tiles.blocks.iter().chain(&tiles.more).count();
        assert_eq!(all, 1, "{tiles:?}");
    }
}
