//! Align consecutive views using vertical transitions in three independent
//! horizontal strips. Static chrome and uniform margins carry no votes.
const MAX_PIXELS: usize = 32 * 1024 * 1024;
const MAX_HEIGHT: usize = 30_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Added,
    Still,
    NoOverlap,
    Limit,
}

type Row = [u32; 3];

fn signature(row: &[u32]) -> Row {
    // Exclude window borders and the right-hand scrollbar.
    let margin = (row.len() / 24).max(2);
    let third = (row.len() - 2 * margin) / 3;
    std::array::from_fn(|i| {
        let x = margin + third * i;
        row[x..x + third].iter().step_by((third / 56).max(1)).fold(0u32, |sum, p|
            sum.rotate_left(5).wrapping_mul(16777619) ^ (p & 0x00fcfcfc))
    })
}

// Return (scroll distance, splice row in new view). Compare *transitions*
// rather than plain rows: whitespace alone must never determine an offset.
fn align(old: &[Row], new: &[Row]) -> Option<(usize, usize)> {
    let h = old.len();
    let min_overlap = (h / 7).clamp(12, 80);
    let mut best = 0;
    let mut runner_up = 0;
    let mut result = None;
    let step = (h / 480).max(1);
    for shift in 1..=h - min_overlap {
        let (mut hits, mut misses) = (0, 0);
        let (mut first, mut last) = (h, 0);
        for y in (1..h - shift).step_by(step) {
            let prev = y + shift;
            for k in 0..3 {
                if new[y][k] == new[y - 1][k] || new[y][k] == old[y][k] {
                    continue;
                }
                if old[prev][k] == new[y][k] && old[prev - 1][k] == new[y - 1][k] {
                    hits += 1;
                    first = first.min(y);
                    last = y;
                } else {
                    misses += 1;
                }
            }
        }
        if hits < 4 || hits * 2 < misses || last <= first + 2 {
            continue;
        }
        let score = hits * 3 - misses;
        if score > best {
            runner_up = best;
            best = score;
            result = Some((shift, (first + last) / 2));
        } else {
            runner_up = runner_up.max(score);
        }
    }
    // Repeated patterns without a unique alignment are safer to retry with
    // a smaller wheel increment than to silently skip a section.
    result.filter(|_| best > runner_up)
}

pub(super) struct Stitch {
    pub pixels: Vec<u32>,
    pub frames: usize,
    width: usize,
    previous: Vec<Row>,
}

impl Stitch {
    pub fn fits(width: usize, height: usize) -> bool {
        height <= MAX_HEIGHT && width * height <= MAX_PIXELS
    }

    pub fn new(width: usize) -> Self {
        Self { pixels: Vec::new(), frames: 0, width, previous: Vec::new() }
    }

    pub fn height(&self) -> usize { self.pixels.len() / self.width }

    pub fn push(&mut self, pixels: &[u32]) -> Change {
        let rows: Vec<_> = pixels.chunks_exact(self.width).map(signature).collect();
        let h = rows.len();
        let (cut, from) = if self.frames == 0 {
            (0, 0)
        } else {
            if rows == self.previous { return Change::Still; }
            let Some((shift, seam)) = align(&self.previous, &rows) else {
                return Change::NoOverlap;
            };
            // Cut INSIDE the moving overlap. This replaces the old sticky
            // footer and skips the new sticky header, including partial rows.
            (self.height() - h + shift + seam, seam)
        };
        let total = cut + h - from;
        if !Self::fits(self.width, total) { return Change::Limit; }
        // Small wheel steps should not reallocate the entire long image.
        let needed = total * self.width;
        if needed > self.pixels.capacity() {
            let len = self.pixels.len();
            let target = needed.max(len + len / 2).min(MAX_PIXELS);
            if self.pixels.try_reserve_exact(target - len).is_err() { return Change::Limit; }
        }
        self.pixels.truncate(cut * self.width);
        self.pixels.extend_from_slice(&pixels[from * self.width..]);
        self.previous = rows;
        self.frames += 1;
        Change::Added
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 96;
    const H: usize = 160;
    fn page(start: usize, height: usize) -> Vec<u32> {
        (0..height).flat_map(|y| (0..W).map(move |x| {
            if y < 23 { 0xfe0101 }
            else if y >= height - 17 { 0x431192 }
            else if (y + start)%21 < 9 { 0xffffff }
            else { (((y + start) as u32 * 17837) ^ (x as u32 * 789)) & 0xffffff }
        })).collect()
    }

    #[test]
    fn sticky_edges_appear_once_and_small_final_steps_are_preserved() {
        let mut s = Stitch::new(W);
        for y in [0, 47, 100, 171, 173] {
            let frame = page(y, H);
            assert_eq!(s.push(&frame), Change::Added);
            assert_eq!(s.push(&frame), Change::Still);
            assert_eq!(s.pixels, page(0, H + y));
        }
        assert_eq!(s.frames, 5);
    }

    #[test]
    fn ignores_a_fixed_sidebar_and_a_changing_scrollbar() {
        let mut s = Stitch::new(W);
        for y in [0, 39, 74] {
            let mut view = page(y, H);
            for (i, row) in view.chunks_exact_mut(W).enumerate() {
                row[..W / 3].fill((i * 47741) as u32);
                row[W - 2..].fill((y * 4721) as u32);
            }
            assert_eq!(s.push(&view), Change::Added);
            assert_eq!(s.height(), H + y);
        }
    }

    #[test]
    fn missed_or_reverse_scroll_does_not_poison_the_last_good_view() {
        let mut s = Stitch::new(W);
        s.push(&page(0, H));
        s.push(&page(60, H));
        assert_eq!(s.push(&page(40, H)), Change::NoOverlap);
        assert_eq!(s.push(&page(900, H)), Change::NoOverlap);
        assert_eq!(s.push(&page(90, H)), Change::Added);
        assert_eq!(s.pixels, page(0, H + 90));
        assert!(!Stitch::fits(5000, 8500));
        assert!(!Stitch::fits(100, 30001));
    }
}
