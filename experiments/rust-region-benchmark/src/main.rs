#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x: u64,
    y: u64,
    w: u64,
    h: u64,
}

fn make_rect(index: u64, seed: u64) -> Rect {
    Rect {
        x: (index * 37 + seed * 13) % 2048,
        y: (index * 53 + seed * 7) % 2048,
        w: 20 + (index * 11) % 180,
        h: 20 + (index * 17) % 180,
    }
}

fn intersection_over_union(a: Rect, b: Rect) -> u64 {
    let left = a.x.max(b.x);
    let top = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    let intersection = right.saturating_sub(left) * bottom.saturating_sub(top);
    let union = a.w * a.h + b.w * b.h - intersection;

    intersection
        .checked_mul(1_000_000)
        .and_then(|scaled| scaled.checked_div(union))
        .unwrap_or(0)
}

fn best_match_score(old_region: Rect, revised_regions: &[Rect]) -> u64 {
    revised_regions
        .iter()
        .map(|candidate| intersection_over_union(old_region, *candidate))
        .max()
        .unwrap_or(0)
}

fn benchmark_score() -> u64 {
    let mut total = 0;
    for _ in 0..4 {
        let old_regions: Vec<Rect> = (0..320).map(|i| make_rect(i, 11)).collect();
        let revised_regions: Vec<Rect> = (0..320).map(|i| make_rect(i, 29)).collect();
        for old_region in old_regions {
            total += best_match_score(old_region, &revised_regions);
        }
    }
    total
}

fn main() {
    println!("checksum={}", benchmark_score());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_rectangles_have_full_overlap() {
        let rect = Rect {
            x: 10,
            y: 20,
            w: 30,
            h: 40,
        };
        assert_eq!(intersection_over_union(rect, rect), 1_000_000);
    }

    #[test]
    fn disjoint_rectangles_have_zero_overlap() {
        let a = Rect {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        };
        let b = Rect {
            x: 20,
            y: 20,
            w: 10,
            h: 10,
        };
        assert_eq!(intersection_over_union(a, b), 0);
    }

    #[test]
    fn zero_area_rectangles_have_zero_overlap() {
        let empty = Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
        assert_eq!(intersection_over_union(empty, empty), 0);
    }

    #[test]
    fn partial_overlap_uses_integer_millionths() {
        let a = Rect {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        };
        let b = Rect {
            x: 5,
            y: 0,
            w: 10,
            h: 10,
        };
        assert_eq!(intersection_over_union(a, b), 333_333);
    }

    #[test]
    fn benchmark_matches_python_reference() {
        assert_eq!(benchmark_score(), 244_074_480);
    }
}
