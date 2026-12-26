//! Incremental `(parent, name) -> slot` side-table owned by the ReFS watcher thread so live
//! creates, deletes, and renames update `Index` without duplicating name strings.
use super::watch::{Action, Change};
use crate::*;
use std::collections::{HashMap, hash_map::Entry};

fn name_key(parent: u32, name: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut feed = |b: u8| {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    };
    for b in parent.to_le_bytes() { feed(b); }
    if name.is_ascii() {
        for &b in name.as_bytes() { feed(b.to_ascii_lowercase()); }
    } else {
        for c in name.chars() {
            for lc in c.to_lowercase() {
                let mut tmp = [0u8; 4];
                for &b in lc.encode_utf8(&mut tmp).as_bytes() { feed(b); }
            }
        }
    }
    h
}

fn eq_ci(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() { a.eq_ignore_ascii_case(b) } else { a.to_lowercase() == b.to_lowercase() }
}

pub(crate) struct RefsTracker {
    by_key: HashMap<u64, u32>,
    collisions: Vec<(u64, u32)>,
    children: HashMap<u32, u32>, // live child count for non-root directories
    free: Vec<u32>,
    next: u32,
}

impl RefsTracker {
    pub(crate) fn from_index(idx: &Index) -> Self {
        let mut t = Self {
            by_key: HashMap::with_capacity(idx.len()),
            collisions: Vec::new(),
            children: HashMap::new(),
            free: Vec::new(),
            next: idx.ents.len().max(1) as u32,
        };
        for slot in 1..idx.ents.len() {
            let s = slot as u32;
            if let Some((parent, name)) = idx.get(s) {
                t.put_key(name_key(parent, name), s);
                if parent != 0 { *t.children.entry(parent).or_default() += 1; }
            } else {
                t.free.push(s);
            }
        }
        t
    }

    fn put_key(&mut self, k: u64, slot: u32) {
        match self.by_key.entry(k) {
            Entry::Vacant(v) => { v.insert(slot); }
            Entry::Occupied(o) if *o.get() != slot && !self.collisions.contains(&(k, slot)) => {
                self.collisions.push((k, slot));
            }
            Entry::Occupied(_) => {}
        }
    }

    fn del_key(&mut self, k: u64, slot: u32) {
        if self.by_key.get(&k) == Some(&slot) {
            self.by_key.remove(&k);
            if let Some(pos) = self.collisions.iter().position(|&(ck, _)| ck == k) {
                let (_, promoted) = self.collisions.swap_remove(pos);
                self.by_key.insert(k, promoted);
            }
        } else if let Some(pos) = self.collisions.iter().position(|&pair| pair == (k, slot)) {
            self.collisions.swap_remove(pos);
        }
    }

    fn inc_child(&mut self, parent: u32) {
        if parent != 0 { *self.children.entry(parent).or_default() += 1; }
    }

    fn dec_child(&mut self, parent: u32) {
        if parent == 0 { return; }
        if let Entry::Occupied(mut o) = self.children.entry(parent) {
            if *o.get() <= 1 { o.remove(); } else { *o.get_mut() -= 1; }
        }
    }

    fn alloc_slot(&mut self) -> Option<u32> {
        if let Some(s) = self.free.pop() { return Some(s); }
        if (self.next as usize) >= MAX_REC { return None; }
        let s = self.next;
        self.next += 1;
        Some(s)
    }

    fn find(&self, idx: &Index, parent: u32, name: &str) -> Option<u32> {
        let k = name_key(parent, name);
        let matches = |slot: u32| idx.get(slot).is_some_and(|(p, n)| p == parent && eq_ci(n, name));
        if let Some(&slot) = self.by_key.get(&k) {
            if matches(slot) { return Some(slot); }
        }
        self.collisions.iter().find_map(|&(ck, slot)| (ck == k && matches(slot)).then_some(slot))
    }

    fn lookup_path(&self, idx: &Index, parts: &[&str]) -> Option<u32> {
        let mut cur = 0u32;
        for &part in parts { cur = self.find(idx, cur, part)?; }
        Some(cur)
    }

    fn ensure_parents(&mut self, idx: &mut Index, parts: &[&str]) -> Option<u32> {
        let mut cur = 0u32;
        for &part in parts {
            cur = match self.find(idx, cur, part) {
                Some(slot) => slot,
                None => self.insert_one(idx, cur, part)?,
            };
        }
        Some(cur)
    }

    fn insert_one(&mut self, idx: &mut Index, parent: u32, name: &str) -> Option<u32> {
        let slot = self.alloc_slot()?;
        idx.insert(u64::from(slot), u64::from(parent), name);
        if idx.get(slot).is_none() {
            self.free.push(slot);
            return None;
        }
        self.put_key(name_key(parent, name), slot);
        self.inc_child(parent);
        Some(slot)
    }

    fn remove_one(&mut self, idx: &mut Index, slot: u32) {
        let Some((parent, name)) = idx.get(slot) else { return };
        let k = name_key(parent, name);
        self.del_key(k, slot);
        self.dec_child(parent);
        idx.remove(u64::from(slot));
        self.free.push(slot);
    }

    fn remove_subtree(&mut self, idx: &mut Index, root_slot: u32) {
        if self.children.get(&root_slot).copied().unwrap_or(0) == 0 {
            return self.remove_one(idx, root_slot);
        }
        let n = idx.ents.len();
        let mut mark = vec![0u8; n]; // 0 = unknown, 1 = keep, 2 = remove
        if (root_slot as usize) < n { mark[root_slot as usize] = 2; }
        let mut chain = Vec::with_capacity(32);
        for s in 1..n {
            if mark[s] != 0 { continue; }
            let Some((mut p, _)) = idx.get(s as u32) else { mark[s] = 1; continue; };
            chain.clear();
            chain.push(s);
            let res = loop {
                if p == 0 || (p as usize) >= n || chain.len() > 256 { break 1; }
                if mark[p as usize] != 0 { break mark[p as usize]; }
                chain.push(p as usize);
                match idx.get(p) { Some((gp, _)) => p = gp, None => break 1 }
            };
            for &node in &chain { mark[node] = res; }
        }
        for s in 1..n {
            if mark[s] == 2 { self.remove_one(idx, s as u32); }
        }
    }

    fn split_rel(rel: &str) -> Option<(Vec<&str>, &str)> {
        let mut parts: Vec<&str> = rel.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
        let leaf = parts.pop()?;
        Some((parts, leaf))
    }

    fn add(&mut self, idx: &mut Index, rel: &str) -> bool {
        let Some((parents, leaf)) = Self::split_rel(rel) else { return false };
        let Some(parent) = self.ensure_parents(idx, &parents) else { return false };
        if let Some(existing) = self.find(idx, parent, leaf) {
            if idx.get(existing).is_some_and(|(_, n)| n != leaf) {
                idx.insert(u64::from(existing), u64::from(parent), leaf);
                return true;
            }
            return false;
        }
        self.insert_one(idx, parent, leaf).is_some()
    }

    fn remove(&mut self, idx: &mut Index, rel: &str) -> bool {
        let Some((parents, leaf)) = Self::split_rel(rel) else { return false };
        let Some(parent) = self.lookup_path(idx, &parents) else { return false };
        let Some(slot) = self.find(idx, parent, leaf) else { return false };
        self.remove_subtree(idx, slot);
        true
    }

    fn rename(&mut self, idx: &mut Index, old_rel: &str, new_rel: &str) -> bool {
        let Some((old_parents, old_leaf)) = Self::split_rel(old_rel) else { return self.add(idx, new_rel) };
        let Some(old_parent) = self.lookup_path(idx, &old_parents) else { return self.add(idx, new_rel) };
        let Some(slot) = self.find(idx, old_parent, old_leaf) else { return self.add(idx, new_rel) };
        let Some((new_parents, new_leaf)) = Self::split_rel(new_rel) else {
            self.remove_subtree(idx, slot);
            return true;
        };
        let Some(new_parent) = self.ensure_parents(idx, &new_parents) else { return false };
        if let Some(existing) = self.find(idx, new_parent, new_leaf) {
            if existing != slot { self.remove_subtree(idx, existing); }
        }
        self.del_key(name_key(old_parent, old_leaf), slot);
        if old_parent != new_parent {
            self.dec_child(old_parent);
            self.inc_child(new_parent);
        }
        idx.insert(u64::from(slot), u64::from(new_parent), new_leaf);
        self.put_key(name_key(new_parent, new_leaf), slot);
        true
    }

    /// Applies a batch of `ReadDirectoryChangesW` events. Returns the number of mutations applied.
    pub(crate) fn apply(&mut self, idx: &mut Index, changes: &[Change]) -> usize {
        let (mut count, mut i) = (0usize, 0usize);
        while i < changes.len() {
            match changes[i].action {
                Action::Added => { count += usize::from(self.add(idx, &changes[i].path)); i += 1; }
                Action::Removed => { count += usize::from(self.remove(idx, &changes[i].path)); i += 1; }
                Action::RenamedOld => {
                    if changes.get(i + 1).is_some_and(|n| n.action == Action::RenamedNew) {
                        count += usize::from(self.rename(idx, &changes[i].path, &changes[i + 1].path));
                        i += 2;
                    } else {
                        count += usize::from(self.remove(idx, &changes[i].path));
                        i += 1;
                    }
                }
                Action::RenamedNew => { count += usize::from(self.add(idx, &changes[i].path)); i += 1; }
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_handles_creates_renames_moves_overwrites_and_subtree_deletes() {
        let mut idx = Index::new();
        let mut tr = RefsTracker::from_index(&idx);

        tr.apply(&mut idx, &[
            Change { action: Action::Added, path: "proj\\src\\main.rs".into() },
            Change { action: Action::Added, path: "proj\\src\\main.rs".into() },
            Change { action: Action::Added, path: "proj\\src\\util.rs".into() },
        ]);
        assert_eq!(idx.len(), 4);
        assert_eq!(query(&idx, 'E', &["main.rs".into()], &[]).0, vec![r"E:\proj\src\main.rs"]);

        tr.apply(&mut idx, &[
            Change { action: Action::RenamedOld, path: "proj\\src\\main.rs".into() },
            Change { action: Action::RenamedNew, path: "proj\\src\\Main.RS".into() },
        ]);
        assert_eq!(idx.len(), 4);
        assert_eq!(query(&idx, 'E', &["main.rs".into()], &[]).0, vec![r"E:\proj\src\Main.RS"]);

        tr.apply(&mut idx, &[
            Change { action: Action::RenamedOld, path: "proj\\src\\util.rs".into() },
            Change { action: Action::RenamedNew, path: "proj\\src\\Main.RS".into() },
        ]);
        assert_eq!(idx.len(), 3);
        assert_eq!(query(&idx, 'E', &["util.rs".into()], &[]).1, 0);
        assert_eq!(query(&idx, 'E', &["main.rs".into()], &[]).0, vec![r"E:\proj\src\Main.RS"]);

        tr.apply(&mut idx, &[
            Change { action: Action::RenamedOld, path: "proj\\src".into() },
            Change { action: Action::RenamedNew, path: "workspace\\core".into() },
        ]);
        assert_eq!(query(&idx, 'E', &["main.rs".into()], &[]).0, vec![r"E:\workspace\core\Main.RS"]);

        tr.apply(&mut idx, &[Change { action: Action::Removed, path: "workspace".into() }]);
        assert_eq!(query(&idx, 'E', &["main.rs".into()], &[]).1, 0);
        assert_eq!(idx.len(), 1);
        let cap_before = idx.ents.len();
        tr.apply(&mut idx, &[Change { action: Action::Added, path: "fresh.txt".into() }]);
        assert_eq!(idx.ents.len(), cap_before, "freed slot should be reused");
        assert_eq!(query(&idx, 'E', &["fresh.txt".into()], &[]).0, vec![r"E:\fresh.txt"]);
    }

    #[test]
    fn tracker_handles_forced_hash_collisions() {
        let mut idx = Index::new();
        idx.insert(1, 0, "first.txt");
        idx.insert(2, 0, "second.txt");
        let mut tr = RefsTracker::from_index(&idx);
        let shared = name_key(0, "first.txt");
        tr.by_key.clear();
        tr.collisions.clear();
        tr.put_key(shared, 1);
        tr.put_key(shared, 2);
        assert_eq!(tr.collisions, vec![(shared, 2)]);
        tr.del_key(shared, 1);
        assert_eq!(tr.by_key.get(&shared), Some(&2));
        assert!(tr.collisions.is_empty());
    }
}
