//! WMI queries and Defender preference mutations (`root\Microsoft\Windows\Defender` and DeviceGuard).

use super::*;

pub(super) fn wmi_connect_ns(ns: &str) -> Option<windows::Win32::System::Wmi::IWbemServices> {
    use windows::{
        Win32::System::{
            Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE},
            Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
            Wmi::{IWbemLocator, WbemLocator},
        },
        core::BSTR,
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let svc = loc.ConnectServer(&BSTR::from(ns), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None).ok()?;
        CoSetProxyBlanket(&svc, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE).ok()?;
        Some(svc)
    }
}

pub(super) fn wmi_first(svc: &windows::Win32::System::Wmi::IWbemServices, wql: &str) -> Option<windows::Win32::System::Wmi::IWbemClassObject> {
    use windows::{
        Win32::System::Wmi::{IEnumWbemClassObject, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE},
        core::BSTR,
    };
    unsafe {
        let e: IEnumWbemClassObject = svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from(wql), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
        let mut objs = [None];
        let mut n = 0;
        let _ = e.Next(WBEM_INFINITE, &mut objs, &mut n);
        objs[0].take()
    }
}

pub(super) fn wmi_get(o: &windows::Win32::System::Wmi::IWbemClassObject, prop: &str) -> Option<windows::Win32::System::Variant::VARIANT> {
    use windows::Win32::System::Variant::VARIANT;
    let mut v = VARIANT::default();
    unsafe { o.Get(&windows::core::HSTRING::from(prop), 0, &mut v, None, None).ok().map(|_| v) }
}

pub(super) fn wmi_bool(o: &windows::Win32::System::Wmi::IWbemClassObject, prop: &str) -> Option<bool> {
    use windows::Win32::System::Variant::{VARIANT_NOVALUEPROP, VT_BOOL, VT_EMPTY, VT_NULL, VariantChangeType};
    let v = wmi_get(o, prop)?;
    if matches!(v.vt(), VT_EMPTY | VT_NULL) {
        return None;
    }
    let mut out = windows::Win32::System::Variant::VARIANT::default();
    unsafe {
        VariantChangeType(&mut out, &v, VARIANT_NOVALUEPROP, VT_BOOL).ok()?;
        Some(out.Anonymous.Anonymous.Anonymous.boolVal.as_bool())
    }
}

pub(super) fn wmi_u8(o: &windows::Win32::System::Wmi::IWbemClassObject, prop: &str) -> Option<u8> {
    use windows::Win32::System::Variant::{VARIANT_NOVALUEPROP, VT_EMPTY, VT_I8, VT_NULL, VariantChangeType};
    let v = wmi_get(o, prop)?;
    if matches!(v.vt(), VT_EMPTY | VT_NULL) {
        return None;
    }
    let mut out = windows::Win32::System::Variant::VARIANT::default();
    unsafe {
        VariantChangeType(&mut out, &v, VARIANT_NOVALUEPROP, VT_I8).ok()?;
        u8::try_from(out.Anonymous.Anonymous.Anonymous.llVal).ok()
    }
}

pub(super) fn wmi_str(o: &windows::Win32::System::Wmi::IWbemClassObject, prop: &str) -> Option<String> {
    use windows::Win32::System::Variant::{VARIANT_NOVALUEPROP, VT_BSTR, VT_EMPTY, VT_NULL, VariantChangeType};
    let v = wmi_get(o, prop)?;
    if matches!(v.vt(), VT_EMPTY | VT_NULL) {
        return None;
    }
    let mut out = windows::Win32::System::Variant::VARIANT::default();
    unsafe {
        VariantChangeType(&mut out, &v, VARIANT_NOVALUEPROP, VT_BSTR).ok()?;
        let s = String::from_utf16(&out.Anonymous.Anonymous.Anonymous.bstrVal).ok()?;
        (!s.is_empty()).then_some(s)
    }
}

pub(super) fn wmi_i32_list(o: &windows::Win32::System::Wmi::IWbemClassObject, prop: &str) -> Option<Vec<i32>> {
    use windows::Win32::System::{
        Ole::{SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound},
        Variant::{VT_ARRAY, VT_I4, VT_UI4},
    };
    let v = wmi_get(o, prop)?;
    let vt = v.vt();
    if vt != (VT_ARRAY | VT_I4) && vt != (VT_ARRAY | VT_UI4) {
        return None;
    }
    unsafe {
        let sa = v.Anonymous.Anonymous.Anonymous.parray;
        if sa.is_null() {
            return Some(vec![]);
        }
        let lo = SafeArrayGetLBound(sa, 1).ok()?;
        let hi = SafeArrayGetUBound(sa, 1).ok()?;
        let mut out = Vec::new();
        for i in lo..=hi {
            let mut val = 0i32;
            if SafeArrayGetElement(sa, &i, &mut val as *mut _ as *mut c_void).is_ok() {
                out.push(val);
            }
        }
        Some(out)
    }
}

pub(super) fn wmi_str_list(o: &windows::Win32::System::Wmi::IWbemClassObject, prop: &str) -> Option<Vec<String>> {
    use windows::{
        Win32::System::{
            Ole::{SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound},
            Variant::{VT_ARRAY, VT_BSTR},
        },
        core::BSTR,
    };
    let v = wmi_get(o, prop)?;
    if v.vt() != (VT_ARRAY | VT_BSTR) {
        return None;
    }
    unsafe {
        let sa = v.Anonymous.Anonymous.Anonymous.parray;
        if sa.is_null() {
            return Some(vec![]);
        }
        let lo = SafeArrayGetLBound(sa, 1).ok()?;
        let hi = SafeArrayGetUBound(sa, 1).ok()?;
        let mut out = Vec::new();
        for i in lo..=hi {
            let mut raw = BSTR::new();
            if SafeArrayGetElement(sa, &i, &mut raw as *mut _ as *mut c_void).is_ok() {
                let s = raw.to_string();
                if s.starts_with("N/A:") {
                    return None; // Defender masks exclusions for non-admin callers
                }
                if !s.is_empty() {
                    out.push(s);
                }
            }
        }
        Some(out)
    }
}

pub(super) fn wmi_exec_mp(method: &str, prop: &str, val: windows::Win32::System::Variant::VARIANT) -> bool {
    use windows::{
        Win32::System::Wmi::IWbemClassObject,
        core::{BSTR, HSTRING},
    };
    let Some(svc) = wmi_connect_ns(DEFENDER_NS) else { return false };
    unsafe {
        let mut cls: Option<IWbemClassObject> = None;
        if svc.GetObject(&BSTR::from("MSFT_MpPreference"), Default::default(), None, Some(&mut cls), None).is_err() {
            return false;
        }
        let Some(cls) = cls else { return false };
        let mut in_sig: Option<IWbemClassObject> = None;
        if cls.GetMethod(&HSTRING::from(method), 0, &mut in_sig, std::ptr::null_mut()).is_err() {
            return false;
        }
        let Some(in_sig) = in_sig else { return false };
        let Ok(in_inst) = in_sig.SpawnInstance(0) else { return false };
        if in_inst.Put(&HSTRING::from(prop), 0, &val, 0).is_err() {
            return false;
        }
        let mut out: Option<IWbemClassObject> = None;
        if svc.ExecMethod(&BSTR::from("MSFT_MpPreference"), &BSTR::from(method), Default::default(), None, &in_inst, Some(&mut out), None).is_err() {
            return false;
        }
        // Defender returns S_OK on COM even when Tamper Protection or policy refuses the change: check ReturnValue.
        out.is_some_and(|o| wmi_u8(&o, "ReturnValue") == Some(0))
    }
}

pub(super) fn wmi_set_mp_bool(prop: &str, value: bool) -> bool {
    use windows::Win32::System::Variant::{VARIANT, VT_BOOL};
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_BOOL;
        inner.Anonymous.boolVal = value.into();
    }
    wmi_exec_mp("Set", prop, v)
}

pub(super) fn wmi_set_mp_u8(prop: &str, value: u8) -> bool {
    use windows::Win32::System::Variant::{VARIANT, VT_UI1};
    let mut v = VARIANT::default();
    unsafe {
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_UI1;
        inner.Anonymous.bVal = value;
    }
    wmi_exec_mp("Set", prop, v)
}

pub(super) fn wmi_mp_exclusion(add: bool, path: &str) -> bool {
    use windows::{
        Win32::System::{
            Ole::{SafeArrayCreateVector, SafeArrayPutElement},
            Variant::{VARIANT, VT_ARRAY, VT_BSTR},
        },
        core::BSTR,
    };
    unsafe {
        let sa = SafeArrayCreateVector(VT_BSTR, 0, 1);
        if sa.is_null() {
            return false;
        }
        let b = BSTR::from(path);
        let raw = b.into_raw();
        let idx = 0i32;
        let put = SafeArrayPutElement(sa, &idx, raw as *const c_void);
        drop(BSTR::from_raw(raw));
        if put.is_err() {
            let _ = windows::Win32::System::Ole::SafeArrayDestroy(sa);
            return false;
        }
        let mut v = VARIANT::default();
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VT_ARRAY | VT_BSTR;
        inner.Anonymous.parray = sa; // VARIANT::drop calls VariantClear, freeing the SAFEARRAY
        wmi_exec_mp(if add { "Add" } else { "Remove" }, "ExclusionPath", v)
    }
}

