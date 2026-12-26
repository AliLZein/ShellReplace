//! Определение гетерогенной топологии ядер ЦП (P / E / LP-E) через GetLogicalProcessorInformationEx.

use std::mem::{offset_of, size_of};
use winapi::shared::winerror::ERROR_INSUFFICIENT_BUFFER;
use winapi::um::{
    errhandlingapi::GetLastError,
    processthreadsapi::GetCurrentThread,
    processtopologyapi::GetThreadGroupAffinity,
    sysinfoapi::GetLogicalProcessorInformationEx,
    winnt::{GROUP_AFFINITY, PROCESSOR_RELATIONSHIP, RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX},
};

/// Тип ядра гибридного процессора относительно остальных ядер системы.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CoreKind {
    Perf,
    Eff,
    LowPower,
}

const REC_HEAD: usize = 8;
const PROC_OFF: usize = offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, u);
const EFF_OFF: usize = PROC_OFF + offset_of!(PROCESSOR_RELATIONSHIP, EfficiencyClass);
const GROUP_COUNT_OFF: usize = PROC_OFF + offset_of!(PROCESSOR_RELATIONSHIP, GroupCount);
const GROUP_MASK_OFF: usize = PROC_OFF + offset_of!(PROCESSOR_RELATIONSHIP, GroupMask);
const GA_SIZE: usize = size_of::<GROUP_AFFINITY>();
const GA_GROUP_OFF: usize = offset_of!(GROUP_AFFINITY, Group);
const MASK_SIZE: usize = size_of::<usize>();

/// Разбирает сырой буфер `GetLogicalProcessorInformationEx(RelationProcessorCore, ...)` для указанной группы
/// процессоров: возвращает `EfficiencyClass` по номеру логического процессора в группе.
pub fn parse_core_efficiency(buf: &[u8], group: u16) -> Vec<u8> {
    let mut classes = Vec::new();
    let mut off = 0usize;
    while off.saturating_add(REC_HEAD) <= buf.len() {
        let rel = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
        let size = u32::from_le_bytes([buf[off + 4], buf[off + 5], buf[off + 6], buf[off + 7]]) as usize;
        if size < REC_HEAD || off.saturating_add(size) > buf.len() {
            break;
        }
        let rec = &buf[off..off + size];
        if rel == RelationProcessorCore && rec.len() >= GROUP_MASK_OFF {
            let eff = rec[EFF_OFF];
            let gcount = u16::from_le_bytes([rec[GROUP_COUNT_OFF], rec[GROUP_COUNT_OFF + 1]]) as usize;
            for gi in 0..gcount {
                let base = GROUP_MASK_OFF.saturating_add(gi.saturating_mul(GA_SIZE));
                if base.saturating_add(GA_SIZE) > rec.len() {
                    break;
                }
                let Ok(mask_bytes) = <[u8; MASK_SIZE]>::try_from(&rec[base..base + MASK_SIZE]) else {
                    break;
                };
                let mut mask = usize::from_le_bytes(mask_bytes);
                let g = u16::from_le_bytes([rec[base + GA_GROUP_OFF], rec[base + GA_GROUP_OFF + 1]]);
                if g != group {
                    continue;
                }
                while mask != 0 {
                    let bit = mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    if bit >= classes.len() {
                        classes.resize(bit + 1, 0);
                    }
                    classes[bit] = eff;
                }
            }
        }
        off += size;
    }
    classes
}

/// Переводит значения `EfficiencyClass` в роли ядер (по документации Windows выше класс — выше производительность).
/// Возвращает `None` для однородных ЦП (0 или 1 уникальный класс).
pub fn classify_cores(classes: &[u8]) -> Option<Vec<CoreKind>> {
    let mut distinct: Vec<u8> = classes.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() <= 1 {
        return None;
    }
    let lo = distinct[0];
    let hi = *distinct.last()?;
    let three_tier = distinct.len() >= 3;
    Some(
        classes
            .iter()
            .map(|&c| {
                if c == hi {
                    CoreKind::Perf
                } else if three_tier && c == lo {
                    CoreKind::LowPower
                } else {
                    CoreKind::Eff
                }
            })
            .collect(),
    )
}

/// Читает типы ядер логических процессоров в группе текущего потока (соответствует `sys::cpu_times_each`).
pub fn cpu_core_kinds() -> Option<Vec<CoreKind>> {
    let mut aff: GROUP_AFFINITY = unsafe { std::mem::zeroed() };
    let group = if unsafe { GetThreadGroupAffinity(GetCurrentThread(), &mut aff) } != 0 { aff.Group } else { 0 };
    let mut len = 0u32;
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut len) };
    if len == 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
        return None;
    }
    // u64-буфер обеспечивает 8-байтное выравнивание для SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX
    // (в winapi 0.3.9 сигнатура ошибочно просит *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION, поэтому cast())
    let mut raw = vec![0u64; (len as usize).div_ceil(8)];
    let ok = unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, raw.as_mut_ptr().cast(), &mut len) };
    if ok == 0 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(raw.as_ptr().cast::<u8>(), (len as usize).min(raw.len() * 8)) };
    classify_cores(&parse_core_efficiency(bytes, group))
}

#[cfg(test)]
mod tests {
    use super::*;
    use winapi::um::winnt::RelationCache;

    /// Собирает синтетическую запись `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` для одного физического ядра.
    fn core_rec(eff: u8, groups: &[(u16, usize)]) -> Vec<u8> {
        let size = GROUP_MASK_OFF + groups.len() * GA_SIZE;
        let mut rec = vec![0u8; size];
        rec[0..4].copy_from_slice(&RelationProcessorCore.to_le_bytes());
        rec[4..8].copy_from_slice(&(size as u32).to_le_bytes());
        rec[EFF_OFF] = eff;
        rec[GROUP_COUNT_OFF..GROUP_COUNT_OFF + 2].copy_from_slice(&(groups.len() as u16).to_le_bytes());
        for (i, &(group, mask)) in groups.iter().enumerate() {
            let base = GROUP_MASK_OFF + i * GA_SIZE;
            rec[base..base + MASK_SIZE].copy_from_slice(&mask.to_le_bytes());
            rec[base + GA_GROUP_OFF..base + GA_GROUP_OFF + 2].copy_from_slice(&group.to_le_bytes());
        }
        rec
    }

    #[test]
    fn parse_two_tier_smt_p_and_e_cores() {
        // 2 P-ядра с SMT (потоки 0..4, class 1) + 4 E-ядра без SMT (потоки 4..8, class 0)
        let mut buf = Vec::new();
        buf.extend(core_rec(1, &[(0, 0b0000_0011)]));
        buf.extend(core_rec(1, &[(0, 0b0000_1100)]));
        for bit in 4..8 {
            buf.extend(core_rec(0, &[(0, 1usize << bit)]));
        }
        let classes = parse_core_efficiency(&buf, 0);
        assert_eq!(classes, vec![1, 1, 1, 1, 0, 0, 0, 0]);
        assert_eq!(
            classify_cores(&classes),
            Some(vec![CoreKind::Perf, CoreKind::Perf, CoreKind::Perf, CoreKind::Perf, CoreKind::Eff, CoreKind::Eff, CoreKind::Eff, CoreKind::Eff]),
        );
    }

    #[test]
    fn parse_three_tier_core_ultra_and_skips_other_records() {
        // Core Ultra: P (class 2, SMT) + E (class 1) + LP-E (class 0), вперемешку с записью кэша
        let mut buf = Vec::new();
        let mut cache_rec = vec![0u8; 48];
        cache_rec[0..4].copy_from_slice(&RelationCache.to_le_bytes());
        cache_rec[4..8].copy_from_slice(&48u32.to_le_bytes());
        buf.extend(cache_rec);
        buf.extend(core_rec(2, &[(0, 0b0000_0011)]));
        buf.extend(core_rec(1, &[(0, 0b0000_0100)]));
        buf.extend(core_rec(1, &[(0, 0b0000_1000)]));
        buf.extend(core_rec(0, &[(0, 0b0001_0000)]));
        buf.extend(core_rec(0, &[(0, 0b0010_0000)]));
        let classes = parse_core_efficiency(&buf, 0);
        assert_eq!(classes, vec![2, 2, 1, 1, 0, 0]);
        assert_eq!(
            classify_cores(&classes),
            Some(vec![CoreKind::Perf, CoreKind::Perf, CoreKind::Eff, CoreKind::Eff, CoreKind::LowPower, CoreKind::LowPower]),
        );
    }

    #[test]
    fn parse_filters_by_processor_group() {
        let mut buf = Vec::new();
        buf.extend(core_rec(1, &[(0, 0b01), (1, 0b10)]));
        buf.extend(core_rec(0, &[(0, 0b10), (1, 0b01)]));
        assert_eq!(parse_core_efficiency(&buf, 0), vec![1, 0]);
        assert_eq!(parse_core_efficiency(&buf, 1), vec![0, 1]);
        assert!(parse_core_efficiency(&buf, 2).is_empty());
    }

    #[test]
    fn parse_survives_truncated_and_corrupt_buffers() {
        assert!(parse_core_efficiency(&[], 0).is_empty());
        assert!(parse_core_efficiency(&[0, 0, 0], 0).is_empty());
        // нулевой размер записи не должен зацикливать парсер
        assert!(parse_core_efficiency(&[0; 16], 0).is_empty());
        // размер меньше заголовка
        let mut tiny = [0u8; 16];
        tiny[4..8].copy_from_slice(&4u32.to_le_bytes());
        assert!(parse_core_efficiency(&tiny, 0).is_empty());
        // обрезанная запись после валидной: валидная сохраняется, битый хвост игнорируется
        let mut buf = core_rec(1, &[(0, 0b11)]);
        let mut broken = core_rec(0, &[(0, 0b100)]);
        broken.truncate(broken.len() - 3);
        buf.extend(broken);
        assert_eq!(parse_core_efficiency(&buf, 0), vec![1, 1]);
        // завышенный GroupCount внутри короткой записи не вызывает панику
        let mut bad_gcount = core_rec(1, &[(0, 0b01)]);
        bad_gcount[GROUP_COUNT_OFF..GROUP_COUNT_OFF + 2].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!(parse_core_efficiency(&bad_gcount, 0), vec![1]);
    }

    #[test]
    fn classify_handles_homogeneous_and_non_contiguous_classes() {
        assert_eq!(classify_cores(&[]), None);
        assert_eq!(classify_cores(&[0]), None);
        assert_eq!(classify_cores(&[0, 0, 0, 0]), None);
        assert_eq!(classify_cores(&[1, 1, 1, 1]), None);
        // 2-уровневый ЦП с классами 0 и 2 (без 1)
        assert_eq!(classify_cores(&[2, 2, 0, 0]), Some(vec![CoreKind::Perf, CoreKind::Perf, CoreKind::Eff, CoreKind::Eff]));
        // 4 класса: старший -> Perf, младший -> LowPower, промежуточные -> Eff
        assert_eq!(classify_cores(&[3, 2, 1, 0]), Some(vec![CoreKind::Perf, CoreKind::Eff, CoreKind::Eff, CoreKind::LowPower]));
    }
}
