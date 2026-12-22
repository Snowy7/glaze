use super::*;
use std::collections::HashMap;

/// Bruls, Huizing & van Wijk. Grow a strip along the short edge while its worst
/// aspect ratio improves. The last rectangle absorbs floating point remainder.
fn squarify(mut area: Rect, weights: &[u64]) -> Vec<Rect> {
    let mut result = Vec::new();
    let unit = area.width() as f64 * area.height() as f64
        / weights.iter().map(|v| *v as f64).sum::<f64>().max(1.);
    let sizes: Vec<_> = weights.iter().map(|v| *v as f64 * unit).collect();
    let mut i = 0;
    while i < sizes.len() {
        let vertical = area.width() > area.height();
        let edge = area.width().min(area.height()) as f64;
        let mut sum = 0.;
        let mut worst = f64::INFINITY;
        let start = i;
        while i < sizes.len() {
            let next = sum + sizes[i];
            let square = (next / edge).powi(2);
            let ratio = (sizes[start] / square).max(square / sizes[i]);
            if ratio > worst {
                break;
            }
            sum = next;
            worst = ratio;
            i += 1;
        }
        let width = (sum / edge) as f32;
        let (mut strip, rest) = if vertical {
            area.take_left(width, 0.)
        } else {
            area.take_top(width, 0.)
        };
        area = rest;
        for (j, size) in sizes[start..i].iter().enumerate() {
            let len = (*size / width as f64) as f32;
            let (r, tail) = if vertical {
                strip.take_top(len, 0.)
            } else {
                strip.take_left(len, 0.)
            };
            result.push(if j + start + 1 == i { strip } else { r });
            strip = tail;
        }
    }
    result
}

pub struct Tile {
    pub index: Option<usize>,
    pub rect: Rect,
    pub header: bool,
    pub parent: u64,
    pub size: u64,
    pub count: usize,
}
pub fn layout(st: &Storage, root: &SizeTree, area: Rect, s: f32) -> Vec<Tile> {
    let ids: HashMap<_, _> = st
        .items
        .iter()
        .enumerate()
        .map(|(i, h)| (h.path.as_str(), i))
        .collect();
    struct Layout<'a> {
        st: &'a Storage,
        ids: HashMap<&'a str, usize>,
        tiles: Vec<Tile>,
        s: f32,
    }
    impl Layout<'_> {
        fn folder(&mut self, n: &SizeTree, area: Rect) {
            let s = self.s;
            let mut rest = n.remaining_bytes;
            let mut count = n.remaining;
            let mut children: Vec<_> = n
                .children
                .iter()
                .filter(|c| c.entry.size > 0 && !self.st.hidden(&c.entry.path))
                .collect();
            let threshold = (n.entry.size as f64 * 800. * (s * s) as f64
                / (area.width() * area.height()).max(1.) as f64) as u64;
            while children.len() > 1 && children.last().is_some_and(|c| c.entry.size < threshold) {
                rest += children.pop().unwrap().entry.size;
                count += 1;
            }
            let mut pieces: Vec<_> = children
                .into_iter()
                .map(|c| (c.entry.size, Some(c)))
                .collect();
            if rest > 0 {
                pieces.push((rest, None));
            }
            pieces.sort_by_key(|p| std::cmp::Reverse(p.0));
            loop {
                let weights: Vec<_> = pieces.iter().map(|p| p.0).collect();
                let rects = squarify(area, &weights);
                if pieces.len() > 1 && rects.iter().any(|r| r.width().min(r.height()) < 15. * s) {
                    let last = pieces.pop().unwrap();
                    if let Some(merged) = pieces.iter_mut().find(|p| p.1.is_none()) {
                        merged.0 += last.0;
                        count += 1;
                    } else {
                        let prev = pieces.pop().unwrap();
                        count += 1 + usize::from(last.1.is_some());
                        pieces.push((last.0 + prev.0, None));
                    }
                    pieces.sort_by_key(|p| std::cmp::Reverse(p.0));
                    continue;
                }
                for ((size, child), r) in pieces.into_iter().zip(rects) {
                    let rect = r.inflate(-1.6 * s);
                    let header = child.is_some_and(|c| !c.children.is_empty())
                        && rect.height() > 68. * s
                        && rect.width() > 82. * s;
                    self.tiles.push(Tile {
                        index: child.and_then(|c| self.ids.get(c.entry.path.as_str()).copied()),
                        rect,
                        header,
                        parent: n.entry.size,
                        size,
                        count,
                    });
                    if header && let Some(c) = child {
                        self.folder(
                            c,
                            rect.take_top(25. * s, 0.)
                                .1
                                .inset(Insets::xy(3. * s, 3. * s)),
                        );
                    }
                }
                break;
            }
        }
    }
    let mut layout = Layout {
        st,
        ids,
        tiles: Vec::new(),
        s,
    };
    layout.folder(root, area);
    layout.tiles
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strips_partition_the_canvas_without_overlap() {
        let weights = [59, 28, 11, 1, 1];
        for (w, h) in [(411., 365.), (880., 440.), (303., 620.)] {
            let boxes = squarify(Rect::new(0., 0., w, h), &weights);
            for (i, r) in boxes.iter().enumerate() {
                assert!(
                    (r.width() * r.height() / (w * h) - weights[i] as f32 / 100.).abs() < 0.0001
                );
                assert!(!boxes[..i].iter().any(|o| o.intersects(&r.inflate(-0.01))));
            }
        }
    }
}
