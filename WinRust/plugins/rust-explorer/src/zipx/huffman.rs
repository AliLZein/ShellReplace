use super::*;

// ---------- deflate ----------

/// Code lengths (at most `limit`) of a canonical Huffman code for these frequencies; the code is complete.
pub(super) fn code_lengths(freq: &[u32], limit: u32) -> Vec<u8> {
    let mut len = vec![0u8; freq.len()];
    let used: Vec<usize> = (0..freq.len()).filter(|&i| freq[i] > 0).collect();
    match used.len() {
        0 => return len,
        1 => {
            len[used[0]] = 1;
            return len;
        }
        _ => {}
    }
    // Huffman tree by a heap; the depth of a leaf is its length
    let mut parent = vec![usize::MAX; freq.len() + used.len()];
    let mut heap = std::collections::BinaryHeap::new();
    for &i in &used {
        heap.push(std::cmp::Reverse((freq[i] as u64, i)));
    }
    let mut next = freq.len();
    while heap.len() > 1 {
        let std::cmp::Reverse((fa, a)) = heap.pop().unwrap();
        let std::cmp::Reverse((fb, b)) = heap.pop().unwrap();
        parent[a] = next;
        parent[b] = next;
        heap.push(std::cmp::Reverse((fa + fb, next)));
        next += 1;
    }
    for &i in &used {
        let (mut d, mut n) = (0u32, i);
        while parent[n] != usize::MAX {
            n = parent[n];
            d += 1;
        }
        len[i] = d.min(limit) as u8;
    }
    // the clamp can oversubscribe the code: lengthen the cheapest codes until it fits, then spend the slack on the commonest
    let unit = |l: u8| 1u64 << (limit - l as u32);
    let mut kraft: u64 = used.iter().map(|&i| unit(len[i])).sum();
    let full = 1u64 << limit;
    let mut by_freq = used.clone();
    by_freq.sort_by_key(|&i| std::cmp::Reverse(freq[i]));
    while kraft > full {
        let i = *used.iter().filter(|&&i| (len[i] as u32) < limit).max_by_key(|&&i| (len[i], std::cmp::Reverse(freq[i]))).unwrap();
        kraft -= unit(len[i]) / 2; // len -> len + 1 halves its share
        len[i] += 1;
    }
    loop {
        let mut changed = false;
        for &i in &by_freq {
            if kraft < full && len[i] > 1 && full - kraft >= unit(len[i]) {
                kraft += unit(len[i]); // len -> len - 1 doubles its share: adds one more of the same
                len[i] -= 1;
                changed = true;
            }
        }
        if kraft == full || !changed {
            break;
        }
    }
    len
}

/// Canonical codes for the lengths, already bit-reversed for the LSB-first stream.
pub(super) fn codes(len: &[u8]) -> Vec<u32> {
    let mut count = [0u32; 16];
    for &l in len {
        count[l as usize] += 1;
    }
    count[0] = 0;
    let (mut next, mut code) = ([0u32; 16], 0u32);
    for b in 1..16 {
        code = (code + count[b - 1]) << 1;
        next[b] = code;
    }
    len.iter()
        .map(|&l| {
            if l == 0 {
                return 0;
            }
            let c = next[l as usize];
            next[l as usize] += 1;
            rev_bits(c, l as u32)
        })
        .collect()
}

pub(super) struct BitW {
    pub(super) acc: u64,
    pub(super) n: u32,
}

impl BitW {
    pub(super) fn put(&mut self, out: &mut Vec<u8>, v: u32, bits: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += bits;
        while self.n >= 8 {
            out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    pub(super) fn align(&mut self, out: &mut Vec<u8>) {
        if self.n > 0 {
            out.push(self.acc as u8);
            self.acc = 0;
            self.n = 0;
        }
    }
}

pub(super) const WIN: usize = 32768;
pub(super) const HASH_BITS: u32 = 15;
pub(super) const MAX_CHAIN: u32 = 16;
pub(super) const LAZY_BELOW: u32 = 16;
