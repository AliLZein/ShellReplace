//! NPUs (#1013): compute-only adapters. DXGI does not list them, but the GPU counters of PDH have them under their LUID like
//! any video adapter, so an NPU only has to be found: a device of the class ComputeAccelerator with an adapter at its PCI address.
use super::*;
use winapi::shared::guiddef::GUID;

const COMPUTE_ACCELERATOR: GUID = GUID { Data1: 0xf01a9d53, Data2: 0x3ff6, Data3: 0x48d2, Data4: [0x9f, 0x97, 0xc8, 0xa7, 0x00, 0x4b, 0xe1, 0x0c] };
const COMPUTE_ONLY: u32 = 1 << 11; // D3DKMT_ADAPTERTYPE::ComputeOnly

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AdapterInfo { handle: u32, low: u32, high: i32, sources: u32, precise: i32 }

#[repr(C)]
struct EnumAdapters3 { filter: u64, count: u32, adapters: *mut AdapterInfo }

/// What the kernel tells about an adapter: its LUID, the bits of D3DKMT_ADAPTERTYPE, its PCI address and its shared memory.
struct Found { luid: (u32, i32), ty: u32, address: Option<(u32, u32, u32)>, shared: u64 }

/// The NPUs that are not among `known`. A PC without a ComputeAccelerator device asks nothing further.
pub fn npus(known: &[Adapter]) -> Vec<Adapter> {
    let devices = devices(COMPUTE_ACCELERATOR);
    if devices.is_empty() {
        return vec![];
    }
    pick(&compute_adapters(), devices, known)
}

/// Each device with the compute-only adapter at its address. One without an adapter (no MCDM driver) has no counters: left out.
fn pick(found: &[Found], devices: Vec<Device>, known: &[Adapter]) -> Vec<Adapter> {
    devices.into_iter().filter_map(|(name, address, location)| {
        let a = found.iter().find(|a| a.ty & COMPUTE_ONLY != 0 && a.address == Some(address) && !known.iter().any(|k| k.luid == a.luid))?;
        Some(Adapter { name, location, luid: a.luid, shared: a.shared, npu: true, ..Default::default() })
    }).collect()
}

/// All adapters, the compute-only ones included. Empty before Windows 10 2004, which has no D3DKMTEnumAdapters3.
fn compute_adapters() -> Vec<Found> {
    unsafe {
        let lib = LoadLibraryExW(wide("gdi32.dll").as_ptr(), null_mut(), 0x800); // stays loaded: this program links to it
        let f = if lib.is_null() { null_mut() } else { GetProcAddress(lib, c"D3DKMTEnumAdapters3".as_ptr()) };
        if f.is_null() {
            return vec![];
        }
        let enum3: unsafe extern "system" fn(*mut EnumAdapters3) -> i32 = std::mem::transmute(f);
        let mut q = EnumAdapters3 { filter: 1 /*IncludeComputeOnly*/, count: 0, adapters: null_mut() };
        if enum3(&mut q) != 0 || q.count == 0 {
            return vec![];
        }
        let mut list = vec![AdapterInfo::default(); q.count as usize];
        q.adapters = list.as_mut_ptr();
        if enum3(&mut q) != 0 {
            return vec![];
        }
        list.truncate(q.count as usize);
        list.into_iter().map(|a| {
            let luid = (a.low, a.high);
            let (mut ty, mut memory) = (0u32, [0u64; 3]); // D3DKMT_SEGMENTSIZEINFO: dedicated video, dedicated system, shared
            let info = |ty: u32, data: *mut c_void, size: u32| D3DKMTQueryAdapterInfo(&mut QueryInfo { handle: a.handle, ty, data, size }) == 0;
            info(15 /*KMTQAITYPE_ADAPTERTYPE*/, &mut ty as *mut _ as *mut c_void, 4);
            info(3 /*KMTQAITYPE_GETSEGMENTSIZE*/, memory.as_mut_ptr() as *mut c_void, 24);
            let mut handle = a.handle;
            D3DKMTCloseAdapter(&mut handle);
            Found { luid, ty, address: adapter_address(luid), shared: memory[2] }
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_npu_is_a_compute_only_adapter_at_the_address_of_an_accelerator() {
        let found = |low: u32, ty: u32, bus: u32| Found { luid: (low, 0), ty, address: Some((bus, 0, 1)), shared: 16 << 30 };
        let npu = || vec![("NPU Compute Accelerator Device".to_string(), (5, 0, 1), "PCI 5".to_string())];
        let gpu = Adapter { luid: (1, 0), ..Default::default() };
        let all = [found(1, 0b1011, 4), found(2, COMPUTE_ONLY | 1, 5)];
        let got = pick(&all, npu(), std::slice::from_ref(&gpu));
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].name.as_str(), got[0].luid, got[0].shared, got[0].npu), ("NPU Compute Accelerator Device", (2, 0), 16 << 30, true));
        // a compute-only card that is no accelerator device, a device whose adapter also renders, one without an adapter
        assert!(pick(&all, vec![], &[]).is_empty());
        assert!(pick(&[found(2, 1, 5)], npu(), &[]).is_empty());
        assert!(pick(&[found(2, COMPUTE_ONLY, 6)], npu(), &[]).is_empty());
        // DXGI listed it already
        assert!(pick(&all, npu(), &[Adapter { luid: (2, 0), ..Default::default() }]).is_empty());
    }

    #[test]
    fn asking_the_kernel_for_adapters_does_no_harm() {
        for a in compute_adapters() {
            eprintln!("{:?} type={:#x} {:?} shared={}", a.luid, a.ty, a.address, a.shared);
        }
    }
}
