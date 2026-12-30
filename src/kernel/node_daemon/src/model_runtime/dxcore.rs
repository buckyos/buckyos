use std::ffi::c_void;
use std::mem::{size_of, transmute, MaybeUninit};
use std::ptr::null_mut;
use windows_sys::core::{GUID, HRESULT};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const FACTORY: GUID = GUID::from_u128(0x78ee5945_c36e_4b13_a669_005dd11c0f06);
const ADAPTER_LIST: GUID = GUID::from_u128(0x526c7776_40e9_459b_b711_f32ad76dfc28);
const ADAPTER: GUID = GUID::from_u128(0xf0db4c7f_fe5a_42a2_bd62_f2a6cf6fc83e);
const D3D11_GRAPHICS: GUID = GUID::from_u128(0x8c47866b_7583_450d_f0f0_6bada895af4b);

const HARDWARE_ID: u32 = 3;
const SHARED_SYSTEM_MEMORY: u32 = 9;
const IS_INTEGRATED: u32 = 12;

type CreateFactory = unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT;

#[repr(C)]
struct UnknownVtbl {
    query_interface: *const c_void,
    add_ref: *const c_void,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct FactoryVtbl {
    base: UnknownVtbl,
    create_adapter_list: unsafe extern "system" fn(*mut c_void, u32, *const GUID, *const GUID, *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
struct AdapterListVtbl {
    base: UnknownVtbl,
    get_adapter: unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> HRESULT,
    get_adapter_count: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct AdapterVtbl {
    base: UnknownVtbl,
    is_valid: *const c_void,
    is_attribute_supported: *const c_void,
    is_property_supported: unsafe extern "system" fn(*mut c_void, u32) -> bool,
    get_property: unsafe extern "system" fn(*mut c_void, u32, usize, *mut c_void) -> HRESULT,
}

struct Com(*mut c_void);

impl Com {
    fn create(make: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Option<Self> {
        let mut raw = null_mut();
        (make(&mut raw) >= 0 && !raw.is_null()).then(|| Self(raw))
    }
    unsafe fn vtbl<T>(&self) -> &T {
        &**self.0.cast::<*const T>()
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { (self.vtbl::<UnknownVtbl>().release)(self.0) };
    }
}

unsafe fn property<T: Copy>(adapter: &Com, id: u32) -> Option<T> {
    let vtbl = adapter.vtbl::<AdapterVtbl>();
    if !(vtbl.is_property_supported)(adapter.0, id) {
        return None;
    }
    let mut value = MaybeUninit::<T>::zeroed();
    ((vtbl.get_property)(adapter.0, id, size_of::<T>(), value.as_mut_ptr().cast()) >= 0).then(|| value.assume_init())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DxAdapter {
    pub vendor_id: u32,
    pub device_id: u32,
    pub integrated: bool,
    pub shared_mb: Option<u64>,
}

pub(crate) fn adapters() -> Vec<DxAdapter> {
    unsafe { list().unwrap_or_default() }
}

unsafe fn list() -> Option<Vec<DxAdapter>> {
    let name: Vec<u16> = "dxcore.dll\0".encode_utf16().collect();
    let library = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
    if library.is_null() {
        return None;
    }
    let create: CreateFactory = transmute(GetProcAddress(library, c"DXCoreCreateAdapterFactory".as_ptr().cast())?);
    let factory = Com::create(|out| create(&FACTORY, out))?;
    let list = Com::create(|out| (factory.vtbl::<FactoryVtbl>().create_adapter_list)(factory.0, 1, &D3D11_GRAPHICS, &ADAPTER_LIST, out))?;
    let vtbl = list.vtbl::<AdapterListVtbl>();
    let mut adapters = Vec::new();
    for index in 0..(vtbl.get_adapter_count)(list.0) {
        let Some(adapter) = Com::create(|out| (vtbl.get_adapter)(list.0, index, &ADAPTER, out)) else {
            continue;
        };
        let (Some([vendor_id, device_id, _, _]), Some(integrated)) = (property::<[u32; 4]>(&adapter, HARDWARE_ID), property::<u8>(&adapter, IS_INTEGRATED)) else {
            continue;
        };
        let shared_mb = property::<u64>(&adapter, SHARED_SYSTEM_MEMORY).map(|b| b >> 20);
        adapters.push(DxAdapter { vendor_id, device_id, integrated: integrated != 0, shared_mb });
    }
    Some(adapters)
}
