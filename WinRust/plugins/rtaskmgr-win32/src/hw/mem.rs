use std::ptr::null_mut;

// ======================= память: SMBIOS =======================
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Dimm {
    pub size_mb: u64,
    pub form: &'static str,
    pub kind: &'static str,
    pub speed: u16,     // МТ/с по паспорту модуля
    pub cfg_speed: u16, // МТ/с, на которой модуль реально работает
    pub locator: String,
    pub mfr: String,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct MemHw {
    pub dimms: Vec<Dimm>,
    pub slots: u32,
}

impl MemHw {
    pub fn installed_mb(&self) -> u64 {
        self.dimms.iter().map(|d| d.size_mb).sum()
    }
    pub fn kind(&self) -> &'static str {
        self.dimms.first().map_or("", |d| d.kind)
    }
    pub fn speed(&self) -> u16 {
        self.dimms.iter().map(|d| if d.cfg_speed > 0 { d.cfg_speed } else { d.speed }).max().unwrap_or(0)
    }
    pub fn form(&self) -> &'static str {
        self.dimms.first().map_or("", |d| d.form)
    }
}

fn form_name(v: u8) -> &'static str {
    match v {
        0x09 => "DIMM",
        0x0C => "RIMM",
        0x0D => "SODIMM",
        0x0F => "FB-DIMM",
        0x03 => "SIMM",
        0x10 => "Die",
        _ => "—",
    }
}

fn kind_name(v: u8) -> &'static str {
    match v {
        0x13 => "DDR",
        0x14 => "DDR2",
        0x18 => "DDR3",
        0x1A => "DDR4",
        0x1B => "LPDDR",
        0x1C => "LPDDR2",
        0x1D => "LPDDR3",
        0x1E => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => "",
    }
}

/// Разбор таблицы SMBIOS (без 8-байтового заголовка RawSMBIOSData): типы 16 (массив памяти) и 17 (модуль памяти).
pub fn parse_smbios(data: &[u8]) -> MemHw {
    let mut hw = MemHw::default();
    let mut i = 0;
    while i + 4 <= data.len() {
        let (ty, l) = (data[i], data[i + 1] as usize);
        if l < 4 || i + l > data.len() {
            break;
        }
        let f = &data[i..i + l];
        // строки идут сразу за форматированной частью и заканчиваются двумя нулями
        let start = i + l;
        let mut j = start;
        while j + 1 < data.len() && !(data[j] == 0 && data[j + 1] == 0) {
            j += 1;
        }
        let strings: Vec<&[u8]> = if j > start { data[start..j].split(|&b| b == 0).collect() } else { vec![] };
        let s = |n: u8| -> String { if n == 0 { String::new() } else { strings.get(n as usize - 1).map(|b| String::from_utf8_lossy(b).trim().to_string()).unwrap_or_default() } };
        let u16_at = |o: usize| if l >= o + 2 { u16::from_le_bytes([f[o], f[o + 1]]) } else { 0 };
        match ty {
            16 => hw.slots += u16_at(0x0D) as u32,
            17 => {
                let raw = u16_at(0x0C);
                let size_mb = match raw {
                    0 | 0xFFFF => 0, // слот пуст / неизвестно
                    0x7FFF => if l >= 0x20 { u32::from_le_bytes([f[0x1C], f[0x1D], f[0x1E], f[0x1F]]) as u64 } else { 0 },
                    r if r & 0x8000 != 0 => (r & 0x7FFF) as u64 / 1024,
                    r => r as u64,
                };
                if size_mb > 0 {
                    hw.dimms.push(Dimm {
                        size_mb,
                        form: form_name(f.get(0x0E).copied().unwrap_or(0)),
                        kind: kind_name(f.get(0x12).copied().unwrap_or(0)),
                        speed: u16_at(0x15),
                        cfg_speed: u16_at(0x20),
                        locator: s(f.get(0x10).copied().unwrap_or(0)),
                        mfr: s(f.get(0x17).copied().unwrap_or(0)),
                    });
                }
            }
            127 => break,
            _ => {}
        }
        i = j + 2;
    }
    hw
}

pub fn memory_hw() -> MemHw {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemFirmwareTable(sig: u32, id: u32, buf: *mut u8, size: u32) -> u32;
    }
    let sig = u32::from_be_bytes(*b"RSMB");
    let size = unsafe { GetSystemFirmwareTable(sig, 0, null_mut(), 0) };
    if size < 8 {
        return MemHw::default();
    }
    let mut buf = vec![0u8; size as usize];
    if unsafe { GetSystemFirmwareTable(sig, 0, buf.as_mut_ptr(), size) } == 0 {
        return MemHw::default();
    }
    let len = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]) as usize;
    parse_smbios(&buf[8..(8 + len).min(buf.len())])
}
