//! Pure session and Win32 SID helpers (also a test target, std only).

/// Decodes a SID as Windows lays one out in memory: 1 byte revision, 1 byte sub-authority count,
/// 6 bytes identifier authority big-endian, then `count` sub-authorities as little-endian u32.
/// The caller guarantees the buffer covers all of it; a `SECURITY_MAX_SID_SIZE` buffer always does.
pub(crate) fn sid_text(sid: &[u8]) -> String {
    let (revision, count) = (sid[0], sid[1] as usize);
    let mut authority = 0u64;
    for &b in &sid[2..8] {
        authority = authority << 8 | b as u64;
    }
    let mut s = format!("S-{revision}-{authority}");
    for chunk in sid[8..].chunks_exact(4).take(count) {
        let v = u32::from_le_bytes(chunk.try_into().unwrap());
        s.push('-');
        s.push_str(&v.to_string());
    }
    s
}

/// Whether a candidate shell process `(rank, same_session)` should replace the current `best`.
/// Prefers a process in the same session, and within the same session (or both outside it)
/// prefers a lower `rank` (earlier in `NAMES`, e.g. `explorer.exe` = 0 over `topbar.exe` = 1).
pub(crate) fn better_shell_candidate(rank: usize, same_session: bool, best: Option<(usize, bool)>) -> bool {
    match best {
        None => true,
        Some((best_rank, best_same)) => (same_session, std::cmp::Reverse(rank)) > (best_same, std::cmp::Reverse(best_rank)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SID buffer the way Windows writes one: revision, count, authority big-endian, sub-authorities little-endian.
    fn sid(revision: u8, authority: u64, subs: &[u32]) -> Vec<u8> {
        let mut v = vec![revision, subs.len() as u8];
        v.extend_from_slice(&authority.to_be_bytes()[2..]);
        for s in subs {
            v.extend_from_slice(&s.to_le_bytes());
        }
        v
    }

    /// The exact bytes GetTokenInformation and LookupAccountNameW hand back for two well-known SIDs.
    #[test]
    fn golden_bytes() {
        assert_eq!(sid_text(&[0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x12, 0x00, 0x00, 0x00]), "S-1-5-18");
        assert_eq!(
            sid_text(&[0x01, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x20, 0x00, 0x00, 0x00, 0x20, 0x02, 0x00, 0x00]),
            "S-1-5-32-544"
        );
    }

    #[test]
    fn service_and_group_sids() {
        assert_eq!(sid_text(&sid(1, 5, &[18])), "S-1-5-18"); // SYSTEM
        assert_eq!(sid_text(&sid(1, 5, &[19])), "S-1-5-19"); // LOCAL SERVICE
        assert_eq!(sid_text(&sid(1, 5, &[20])), "S-1-5-20"); // NETWORK SERVICE
        assert_eq!(sid_text(&sid(1, 5, &[32, 544])), "S-1-5-32-544"); // Administrators
        assert_eq!(sid_text(&sid(1, 5, &[32, 545])), "S-1-5-32-545"); // Users
    }

    #[test]
    fn user_sid() {
        assert_eq!(
            sid_text(&sid(1, 5, &[21, 2424999217, 72997243, 2763689804, 1006])),
            "S-1-5-21-2424999217-72997243-2763689804-1006"
        );
    }

    #[test]
    fn authority_is_big_endian() {
        assert_eq!(sid_text(&sid(1, 0x010203040506, &[])), "S-1-1108152157446");
    }

    #[test]
    fn subauthorities_are_little_endian() {
        assert_eq!(sid_text(&sid(1, 5, &[0x12345678])), "S-1-5-305419896");
        assert_eq!(sid_text(&sid(1, 5, &[u32::MAX])), "S-1-5-4294967295");
    }

    #[test]
    fn short_and_empty_sids() {
        assert_eq!(sid_text(&sid(1, 5, &[])), "S-1-5");
        assert_eq!(sid_text(&sid(1, 0, &[])), "S-1-0");
    }

    #[test]
    fn padded_buffer_reads_only_the_real_sid() {
        // name_sid hands over a SECURITY_MAX_SID_SIZE buffer: zeros past the real SID must not leak into the text.
        let mut v = vec![0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x12, 0x00, 0x00, 0x00];
        v.resize(68, 0);
        assert_eq!(sid_text(&v), "S-1-5-18");
    }

    fn pick_shell<'a>(candidates: &[(usize, bool, &'a str)]) -> Option<&'a str> {
        let mut best: Option<(usize, bool, &'a str)> = None;
        for &(rank, same, sid) in candidates {
            if better_shell_candidate(rank, same, best.map(|(r, bs, _)| (r, bs))) {
                best = Some((rank, same, sid));
            }
        }
        best.map(|(_, _, sid)| sid)
    }

    fn for_each_permutation<T: Copy>(items: &mut [T], start: usize, f: &mut impl FnMut(&[T])) {
        if start == items.len() {
            f(items);
            return;
        }
        for i in start..items.len() {
            items.swap(start, i);
            for_each_permutation(items, start + 1, f);
            items.swap(start, i);
        }
    }

    #[test]
    fn first_candidate_always_wins_over_none() {
        for same in [false, true] {
            for rank in 0..4 {
                assert!(better_shell_candidate(rank, same, None));
            }
        }
    }

    #[test]
    fn same_session_beats_other_session_regardless_of_rank() {
        for other_rank in 0..4 {
            for same_rank in 0..4 {
                assert!(better_shell_candidate(same_rank, true, Some((other_rank, false))));
                assert!(!better_shell_candidate(other_rank, false, Some((same_rank, true))));
            }
        }
    }

    #[test]
    fn lower_rank_wins_and_higher_rank_never_overwrites() {
        for same in [false, true] {
            for rank in 0..4 {
                for best_rank in 0..4 {
                    assert_eq!(
                        better_shell_candidate(rank, same, Some((best_rank, same))),
                        rank < best_rank,
                        "same={same}, rank={rank}, best_rank={best_rank}"
                    );
                }
            }
        }
        // Regression for #2726: explorer.exe (rank 0) must not be overwritten by topbar / rust-explorer / rs-shell.
        assert!(!better_shell_candidate(1, true, Some((0, true))));
        assert!(!better_shell_candidate(2, true, Some((0, true))));
        assert!(!better_shell_candidate(3, true, Some((0, true))));
    }

    #[test]
    fn equal_rank_and_session_does_not_overwrite() {
        for same in [false, true] {
            for rank in 0..4 {
                assert!(!better_shell_candidate(rank, same, Some((rank, same))));
            }
        }
        assert_eq!(pick_shell(&[(0, true, "S-first"), (0, true, "S-second")]), Some("S-first"));
        assert_eq!(pick_shell(&[(2, false, "S-first"), (2, false, "S-second")]), Some("S-first"));
    }

    #[test]
    fn shell_selection_is_independent_of_enumeration_order() {
        // Same session with all four shell ranks: explorer.exe (0) always wins in all 24 permutations.
        let mut all_same = [(0, true, "S-explorer"), (1, true, "S-topbar"), (2, true, "S-rust-explorer"), (3, true, "S-rs-shell")];
        for_each_permutation(&mut all_same, 0, &mut |perm| {
            assert_eq!(pick_shell(perm), Some("S-explorer"));
        });

        // Same-session rs-shell (3) always beats other-session explorer (0) and topbar (1).
        let mut mixed = [(0, false, "S-other-explorer"), (1, false, "S-other-topbar"), (3, true, "S-same-rs-shell")];
        for_each_permutation(&mut mixed, 0, &mut |perm| {
            assert_eq!(pick_shell(perm), Some("S-same-rs-shell"));
        });

        // When no same-session shell exists, lowest rank among other sessions always wins.
        let mut other_only = [(1, false, "S-topbar"), (2, false, "S-rust-explorer"), (3, false, "S-rs-shell")];
        for_each_permutation(&mut other_only, 0, &mut |perm| {
            assert_eq!(pick_shell(perm), Some("S-topbar"));
        });
    }
}
