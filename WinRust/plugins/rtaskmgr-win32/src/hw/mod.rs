//! Сведения об «железе» для страниц «Память», «Диск» и GPU: таблица SMBIOS, запросы к диску, NVML (температура NVIDIA), реестр видеоадаптера.

mod cpu;
mod disk;
pub mod drivepool;
mod gpu;
mod mem;

pub use cpu::{CoreKind, cpu_core_kinds};
#[cfg(test)]
pub use disk::disk_info;
pub use disk::{DiskInfo, disk_info_for, disk_info_for_formatted, has_page_file, volumes_total};
pub use drivepool::{PoolTopology, StorageTopology, discover_topology};
pub use gpu::{GpuReg, Nvml, gpu_registry};
#[cfg(test)]
pub use mem::{Dimm, parse_smbios};
pub use mem::{MemHw, memory_hw};

pub(super) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Синтетическая таблица: массив памяти на 2 слота + два модуля (один пустой слот не считается).
    fn table() -> Vec<u8> {
        let mut t = vec![];
        // Type 16, длина 0x17
        let mut a = vec![0u8; 0x17];
        a[0] = 16;
        a[1] = 0x17;
        a[0x0D] = 2;
        t.extend(a);
        t.extend([0, 0]);
        // Type 17, DDR5 SODIMM 16 ГБ, 5600/5600, с двумя строками
        let mut m = vec![0u8; 0x22];
        m[0] = 17;
        m[1] = 0x22;
        m[0x0C] = 0x00;
        m[0x0D] = 0x40; // 16384 МБ
        m[0x0E] = 0x0D;
        m[0x10] = 1;
        m[0x12] = 0x22;
        m[0x15] = 0xE0;
        m[0x16] = 0x15; // 5600
        m[0x17] = 2;
        m[0x20] = 0xE0;
        m[0x21] = 0x15;
        t.extend(m);
        t.extend(b"DIMM A\0Samsung\0\0");
        // пустой слот
        let mut e = vec![0u8; 0x22];
        e[0] = 17;
        e[1] = 0x22;
        t.extend(e);
        t.extend([0, 0]);
        // Type 127 — конец таблицы
        t.extend([127, 4, 0, 0, 0, 0]);
        t
    }

    #[test]
    fn smbios_parser_reads_modules_slots_and_strings() {
        let hw = parse_smbios(&table());
        assert_eq!(hw.slots, 2);
        assert_eq!(hw.dimms.len(), 1, "пустой слот не считается модулем");
        let d = &hw.dimms[0];
        assert_eq!((d.size_mb, d.form, d.kind, d.speed, d.cfg_speed), (16384, "SODIMM", "DDR5", 5600, 5600));
        assert_eq!((d.locator.as_str(), d.mfr.as_str()), ("DIMM A", "Samsung"));
        assert_eq!(hw.installed_mb(), 16384);
    }

    #[test]
    fn smbios_parser_survives_garbage() {
        assert_eq!(parse_smbios(&[]), MemHw::default());
        assert_eq!(parse_smbios(&[17, 200, 0, 0, 1, 2, 3]), MemHw::default());
    }

    #[test]
    fn real_hardware_is_readable() {
        if std::env::var_os("CI").is_some() {
            return; // GitHub's VMs vary: virtual disks without a type, no GPU memory; this checks real machines
        }
        let m = memory_hw();
        assert!(m.installed_mb() >= 1024, "память из SMBIOS: {m:?}");
        assert!(m.slots >= m.dimms.len() as u32);
        let d = disk_info();
        assert!(d.capacity > 10_000_000_000 && d.formatted > 10_000_000_000, "{d:?}");
        assert!(!d.model.is_empty(), "{d:?}");
        assert!(d.kind == "SSD" || d.kind == "HDD", "{d:?}");
        eprintln!("RAM: {:?}\nDISK: {:?}", m, d);
        let name = crate::perf::static_info().gpu_name;
        let g = gpu_registry(&name, false);
        eprintln!("GPU reg: {:?}", g);
        if !name.is_empty() {
            assert!(!g.driver_version.is_empty(), "{g:?}");
        }
        if let Some(n) = Nvml::new() {
            let t = n.temp().expect("температура");
            assert!((15..=110).contains(&t), "t={t}");
            eprintln!("GPU temp: {t} °C");
        }
    }
}
