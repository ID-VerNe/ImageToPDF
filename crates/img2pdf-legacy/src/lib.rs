//! 原版 `Image2PDF.dll` 的 ABI 探针。
//!
//! 结论来自 Ghidra 反编译（见 `analysis/REPORT.md`）：
//!
//! * `Image2PDF.dll` 是真正的转换引擎（导入 `pdflib.dll` + `cximageu.dll`），
//!   `image2pdf.exe` 只是 SOUI 壳。
//! * 唯一导出函数是 `bool CreateObject(int type, void** out)`，
//!   `type` 0..4 分别对应 5 个 COM 风格的 C++ 对象（RTTI 类名可读）。
//! * 对象通过虚表调用，`thiscall` 约定，没有 C 导出函数。
//!
//! 本 crate 只实现**已经验证过**的那部分调用（CreateObject / GetSettings /
//! 属性读写 / IsSupported），用于证明「Rust 可以直接把这套对象拉起来」。
//! 真正执行转换的槽位（AddImage / Save）尚未确认，故意不提供，避免瞎调用。
//!
//! 必须在 32 位进程里跑：
//! `rustup target add i686-pc-windows-msvc`
//! `cargo run -p img2pdf-legacy --target i686-pc-windows-msvc --bin legacy-probe`

pub const DLL_NAME: &str = "Image2PDF.dll";

/// 工厂类型（按 `CreateObject` 里的 `new` 尺寸排序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectType {
    /// 0x104 字节，`CImageToPDF`（实现 `IImage2PDF`）——转换器
    Converter = 0,
    /// 0x84 字节，`CImageToPDFSettings`（实现 `IImage2PDFSettings`）
    Settings = 1,
    /// 0x24 字节，`CTextWatermark`
    TextWatermark = 2,
    /// 0x1c 字节，`CImageWatermark`
    ImageWatermark = 3,
    /// 0x1c 字节，`CGDIPLUSImage`（实现 `IXImage`）
    Image = 4,
}

/// 属性槽位：`IImage2PDFSettings` 的字符串属性索引（与注册表 PDFxxx 一一对应）。
pub mod string_id {
    pub const TITLE: i32 = 0;
    pub const SUBJECT: i32 = 1;
    pub const AUTHOR: i32 = 2;
    pub const CREATOR: i32 = 3;
    pub const KEYWORDS: i32 = 4;
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("当前进程是 64 位，32 位的 Image2PDF.dll 无法加载；请用 i686-pc-windows-msvc 目标编译")]
    WrongArchitecture,
    #[error("找不到 {0}（可用 IMAGE2PDF_DIR 环境变量指定目录）")]
    DllNotFound(String),
    #[error("加载 {0} 失败（Win32 {1}），常见原因是 VC9 运行时或依赖 DLL 缺失")]
    LoadFailed(String, u32),
    #[error("导出函数 CreateObject 不存在")]
    MissingExport,
    #[error("CreateObject({0}) 返回失败")]
    CreateFailed(i32),
}

#[cfg(target_arch = "x86")]
pub use imp::{Probe, SettingsHandle};
#[cfg(not(target_arch = "x86"))]
pub use stub::{Probe, SettingsHandle};

#[cfg(not(target_arch = "x86"))]
mod stub {
    use super::Error;

    pub struct SettingsHandle;
    pub struct Probe;

    impl Probe {
        pub fn load(_dir: Option<&std::path::Path>) -> Result<Self, Error> {
            Err(Error::WrongArchitecture)
        }
        pub fn create(&mut self, _t: i32) -> Result<(), Error> {
            Err(Error::WrongArchitecture)
        }
        pub fn settings(&mut self) -> Result<SettingsHandle, Error> {
            Err(Error::WrongArchitecture)
        }
        pub fn is_supported(&mut self, _path: &str) -> bool {
            false
        }
        pub fn get_string(&mut self, _id: i32) -> String {
            String::new()
        }
    }
}

#[cfg(target_arch = "x86")]
mod imp {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    use super::{Error, ObjectType, DLL_NAME};

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(file: *const u16, h_file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    /// LOAD_WITH_ALTERED_SEARCH_PATH：让 DLL 的依赖（cximageu.dll 等）从它自己所在目录找。
    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 虚表指针：对象首字段指向 vtable，vtable 里是函数地址数组。
    pub struct RawObject {
        pub ptr: *mut *mut c_void,
    }

    #[allow(dead_code)]
    impl RawObject {
        /// thiscall 调用某个槽位。
        ///
        /// # Safety
        /// 槽位索引与参数类型必须和 DLL 内部实现一致。
        pub unsafe fn call(&self, slot: usize) -> usize {            let vtable = *self.ptr as *const *const c_void;
            let f: extern "thiscall" fn(*mut c_void) -> usize =
                std::mem::transmute(*vtable.add(slot));
            f(self.ptr as *mut c_void)
        }

        pub unsafe fn call1(&self, slot: usize, a: usize) -> usize {
            let vtable = *self.ptr as *const *const c_void;
            let f: extern "thiscall" fn(*mut c_void, usize) -> usize =
                std::mem::transmute(*vtable.add(slot));
            f(self.ptr as *mut c_void, a)
        }

        pub unsafe fn call2(&self, slot: usize, a: usize, b: usize) -> usize {
            let vtable = *self.ptr as *const *const c_void;
            let f: extern "thiscall" fn(*mut c_void, usize, usize) -> usize =
                std::mem::transmute(*vtable.add(slot));
            f(self.ptr as *mut c_void, a, b)
        }
    }

    pub struct SettingsHandle;
    pub struct Probe {
        module: *mut c_void,
        create: extern "C" fn(i32, *mut *mut *mut c_void) -> i32,
        objects: Vec<(i32, RawObject)>,
        settings: Option<RawObject>,
    }

    impl Probe {
        pub fn load(dir: Option<&Path>) -> Result<Self, Error> {
            let path = match dir {
                Some(d) => d.join(DLL_NAME),
                None => {
                    let env = std::env::var("IMAGE2PDF_DIR").unwrap_or_else(|_| {
                        r"C:\Program Files (x86)\ningos\ImagesToPDF".to_string()
                    });
                    PathBuf::from(env).join(DLL_NAME)
                }
            };
            if !path.exists() {
                return Err(Error::DllNotFound(path.display().to_string()));
            }
            let name = wide(&path.to_string_lossy());
            let module = unsafe {
                LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH)
            };
            if module.is_null() {
                let code = unsafe { GetLastError() };
                return Err(Error::LoadFailed(path.display().to_string(), code));
            }
            let proc = unsafe { GetProcAddress(module, b"CreateObject\0".as_ptr()) };
            if proc.is_null() {
                return Err(Error::MissingExport);
            }
            let create: extern "C" fn(i32, *mut *mut *mut c_void) -> i32 =
                unsafe { std::mem::transmute(proc) };
            Ok(Self {
                module,
                create,
                objects: Vec::new(),
                settings: None,
            })
        }

        pub fn create(&mut self, t: i32) -> Result<(), Error> {
            let mut out: *mut *mut c_void = std::ptr::null_mut();
            let ok = (self.create)(t, &mut out);
            if ok == 0 || out.is_null() {
                return Err(Error::CreateFailed(t));
            }
            self.objects.push((t, RawObject { ptr: out }));
            Ok(())
        }

        fn converter(&self) -> Option<&RawObject> {
            self.objects
                .iter()
                .find(|(t, _)| *t == ObjectType::Converter as i32)
                .map(|(_, o)| o)
        }

        /// `IImage2PDF` 虚表槽 4（字节偏移 0x10）= `GetSettings()`。
        pub fn settings(&mut self) -> Result<SettingsHandle, Error> {
            let conv = self
                .converter()
                .ok_or(Error::CreateFailed(ObjectType::Converter as i32))?;
            let raw = unsafe { conv.call(4) } as *mut *mut c_void;
            if raw.is_null() {
                return Err(Error::CreateFailed(ObjectType::Converter as i32));
            }
            self.settings = Some(RawObject { ptr: raw });
            Ok(SettingsHandle)
        }

        /// `IImage2PDF` 虚表槽 1（字节偏移 0x04）= 判断扩展名是否支持。
        pub fn is_supported(&mut self, path: &str) -> bool {
            let Some(conv) = self.converter() else {
                return false;
            };
            let w = wide(path);
            unsafe { conv.call1(1, w.as_ptr() as usize) != 0 }
        }

        /// `IImage2PDFSettings` 槽 2（偏移 0x08）= `GetString(id)`。
        pub fn get_string(&mut self, id: i32) -> String {
            let Some(s) = self.settings.as_ref() else {
                return String::new();
            };
            let p = unsafe { s.call1(2, id as usize) } as *const u16;
            if p.is_null() {
                return String::new();
            }
            let mut len = 0usize;
            unsafe {
                while *p.add(len) != 0 && len < 4096 {
                    len += 1;
                }
                String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
            }
        }

        pub fn module_handle(&self) -> *mut c_void {
            self.module
        }
    }
}
