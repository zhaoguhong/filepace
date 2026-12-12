use crate::usage::Report;

pub(super) const WIDTH: f32 = 636.;
pub(super) const HEIGHT: f32 = 266.;

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Rect {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

pub(super) struct Tile {
    pub(super) index: Option<usize>,
    pub(super) bytes: u64,
    pub(super) rect: Rect,
}

// Split near half the total weight along the longer side. Each split tiles
// its parent completely; internal gutters are added only when painting.
fn partition(tiles: &mut [Tile], rect: Rect) {
    if tiles.len() == 1 {
        tiles[0].rect = rect;
        return;
    }
    let total = tiles.iter().map(|t| t.bytes as f64).sum::<f64>();
    let mut left = tiles[0].bytes as f64;
    let mut split = 1;
    while split < tiles.len() - 1 {
        let next = left + tiles[split].bytes as f64;
        if (next - total / 2.).abs() > (left - total / 2.).abs() {
            break;
        }
        left = next;
        split += 1;
    }
    let ratio = (left / total) as f32;
    let (mut a, mut b) = (rect, rect);
    if rect.w >= rect.h {
        a.w *= ratio;
        b.x += a.w;
        b.w -= a.w;
    } else {
        a.h *= ratio;
        b.y += a.h;
        b.h -= a.h;
    }
    let (first, second) = tiles.split_at_mut(split);
    partition(first, a);
    partition(second, b);
}

pub(super) fn layout(report: &Report) -> Vec<Tile> {
    let mut tiles = Vec::new();
    let mut remaining = report.bytes;
    for (i, item) in report.children.iter().take(16).enumerate() {
        if item.bytes == 0 || u128::from(item.bytes) * 400 < u128::from(report.bytes) {
            break;
        }
        tiles.push(Tile {
            index: Some(i),
            bytes: item.bytes,
            rect: Rect::default(),
        });
        remaining = remaining.saturating_sub(item.bytes);
    }
    if remaining > 0 {
        tiles.push(Tile {
            index: None,
            bytes: remaining,
            rect: Rect::default(),
        });
    }
    if !tiles.is_empty() {
        partition(
            &mut tiles,
            Rect {
                w: WIDTH,
                h: HEIGHT,
                ..Rect::default()
            },
        );
    }
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Cancel;
    use std::fs;

    #[test]
    fn tiles_preserve_area_and_do_not_overlap_even_with_tail_and_empty_entries() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("empty")).unwrap();
        assert!(layout(&crate::usage::scan(root, &Cancel::default()).unwrap()).is_empty());
        for i in 1..=110 {
            fs::write(root.join(i.to_string()), vec![0; i]).unwrap();
        }
        let report = crate::usage::scan(root, &Cancel::default()).unwrap();
        let tiles = layout(&report);
        assert_eq!(tiles.len(), 17);
        assert!(tiles[16].index.is_none());
        assert_eq!(tiles.iter().map(|t| t.bytes).sum::<u64>(), report.bytes);
        for (index, tile) in tiles.iter().enumerate() {
            let a = tile.rect;
            assert!(a.w > 0. && a.h > 0. && a.x >= 0. && a.y >= 0.);
            assert!(a.x + a.w <= WIDTH + 0.01 && a.y + a.h <= HEIGHT + 0.01);
            assert!(
                (a.w * a.h / (WIDTH * HEIGHT) - tile.bytes as f32 / report.bytes as f32).abs()
                    < 0.00001
            );
            for other in &tiles[..index] {
                let b = other.rect;
                assert!(
                    a.x + a.w <= b.x + 0.01
                        || b.x + b.w <= a.x + 0.01
                        || a.y + a.h <= b.y + 0.01
                        || b.y + b.h <= a.y + 0.01
                );
            }
        }
    }
}
