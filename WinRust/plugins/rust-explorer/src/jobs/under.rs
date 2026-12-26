use super::walk::Entry;
use std::path::Path;

/// Finds the walked entries that lie under one top-level source of a move.
/// Testing every entry for every top is quadratic: moving 20 000 selected files cross-volume ran 400 million prefix
/// tests. With many tops the sources are sorted once by path. A path and everything under it form one run in path
/// order (components compare one by one, so `a b` and `a.txt` never fall inside the run of `a`), and binary search
/// finds that run. A few tops keep the plain scan, which needs no sort.
pub(super) struct Under<'a> {
    entries: &'a [Entry],
    pub(super) sorted: Option<Vec<usize>>,
}

impl<'a> Under<'a> {
    pub(super) fn new(entries: &'a [Entry], tops: usize) -> Self {
        let log2 = (usize::BITS - entries.len().leading_zeros()) as usize; // a sort costs about log2(n) scans
        Self::with_index(entries, tops > log2.max(1))
    }

    pub(super) fn with_index(entries: &'a [Entry], index: bool) -> Self {
        let sorted = index.then(|| {
            let mut order: Vec<usize> = (0..entries.len()).collect();
            order.sort_by(|&a, &b| entries[a].0.cmp(&entries[b].0));
            order
        });
        Self { entries, sorted }
    }

    /// Indices of the entries whose source is `root` or lies under it, in reverse walk order (contents before their
    /// folders), exactly as a scan of `entries.iter().rev()` with `strip_prefix(root)` finds them.
    pub(super) fn of(&self, root: &Path) -> Vec<usize> {
        let Some(order) = &self.sorted else {
            return (0..self.entries.len()).rev().filter(|&i| self.entries[i].0.starts_with(root)).collect();
        };
        let start = order.partition_point(|&i| self.entries[i].0.as_path() < root);
        let mut found: Vec<usize> = order[start..].iter().copied().take_while(|&i| self.entries[i].0.starts_with(root)).collect();
        found.sort_unstable_by(|a, b| b.cmp(a));
        found
    }
}
