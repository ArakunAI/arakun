//! Loads CEF the first time a browser tab needs it.
//!
//! Linux: the `cef` crate calls the CEF C API as ordinary extern functions, which would
//! make `libcef.so` a startup dependency of arakun: measured, that alone doubles the PSS of
//! a window with no browser tab (51 → 105 MB) because the dynamic linker relocates the
//! whole 270 MB library. Instead every C entry point the crate uses is defined here as a
//! two-instruction trampoline that jumps through a slot filled in by [`load`]. At build
//! time `-lcef` resolves to the empty stub from `tools/install-cef.sh`, which `--as-needed`
//! then drops, so a symbol missing from the list below shows up as a link error rather
//! than as a silent runtime dependency.
//!
//! macOS: the `cef` crate links CEF's wrapper, whose entry points stay unresolved until
//! [`load`] hands it the framework (`cef_load_library`), so nothing extra is needed here.
//!
//! Windows: the linker delay-loads `libcef.dll` (see build.rs), so the first CEF call
//! loads it. [`load`] loads it first by full path, so that call finds this copy and a
//! missing runtime is an error message instead of a crash.

use std::path::PathBuf;

#[cfg(target_os = "linux")]
pub use linux::load;
#[cfg(target_os = "macos")]
pub use macos::load;
#[cfg(windows)]
pub use windows::{load, warm};

/// Where the CEF runtime lives: `$ARAKUN_CEF_DIR`, else the folder of the build this
/// binary was made with ([`builds`](super::builds)), else the files of whatever build is
/// installed: on Linux in a `cef` folder next to the binary (the release archive has one,
/// so it runs where it was unpacked) or `${XDG_DATA_HOME:-~/.local/share}/arakun/cef`
/// (filled by `tools/install-cef.sh`), on Windows next to arakun.exe (where the build
/// copies them). macOS takes `Contents/Frameworks` of Arakun.app (tools/install.sh puts
/// CEF there), else the data folder.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ARAKUN_CEF_DIR") {
        return dir.into();
    }
    // Canonical, so a link to the binary finds the folder next to the real one: started
    // through the `arakun` link in ~/.local/bin on macOS, current_exe is the link.
    #[cfg(not(windows))]
    let exe = std::env::current_exe().and_then(std::fs::canonicalize);
    #[cfg(windows)]
    let exe = std::env::current_exe();
    let exe_dir = exe.ok().and_then(|exe| exe.parent().map(PathBuf::from));
    #[cfg(target_os = "macos")]
    return exe_dir
        .and_then(|dir| Some(dir.parent()?.join("Frameworks")))
        // l10n: a folder's name
        .filter(|dir| dir.join("Chromium Embedded Framework.framework").is_dir())
        .unwrap_or_else(|| data_home().join("arakun/cef"));
    #[cfg(not(target_os = "macos"))]
    {
        let places = super::builds::Places {
            exe_dir: exe_dir.unwrap_or_default(),
            app_dir: crate::platform::app_dir(),
        };
        super::runtime_build()
            .and_then(|build| places.find(build))
            .unwrap_or_else(|| places.loose())
    }
}

/// Why the runtime at `path` can't load. A release says how to get it back: the
/// updater of a release from before the browser left it out. A build from
/// source gets `dev_hint`.
fn missing(path: &std::path::Path, dev_hint: &str) -> String {
    // As crate::update::release_build(), which the browser demo does not build.
    if option_env!("ARAKUN_RELEASE_BUILD") != Some("1") {
        // l10n: for someone who builds Arakun from source
        return format!("CEF runtime not found at {} ({dev_hint})", path.display());
    }
    let install = if cfg!(windows) {
        // l10n: a command to run
        "irm https://arakun.ai/install.ps1 | iex"
    } else {
        // l10n: a command to run
        "curl -fsSL https://arakun.ai/install | sh"
    };
    crate::t!(
        "browser-no-runtime",
        path = path.display().to_string(),
        command = install
    )
    .to_string()
}

pub fn data_home() -> PathBuf {
    crate::platform::data_home()
}

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::runtime_dir;

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    compile_error!("the browser loader only has x86_64 and aarch64 Linux trampolines");

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }

    const RTLD_NOW: c_int = 2;

    extern "C" fn unloaded() -> ! {
        eprintln!("arakun: a CEF function was called before libcef.so was loaded");
        std::process::abort();
    }

    macro_rules! trampolines {
        ($($name:ident),* $(,)?) => {
            #[allow(non_upper_case_globals)]
            mod slots {
                $(pub static $name: super::AtomicUsize = super::AtomicUsize::new(0);)*
            }
            // r11 and x16 are scratch registers at a call, so the trampoline can use them
            // without touching the caller's arguments.
            $(
                #[cfg(target_arch = "x86_64")]
                core::arch::global_asm!(
                    concat!(".globl ", stringify!($name)),
                    concat!(".type ", stringify!($name), ",@function"),
                    concat!(stringify!($name), ":"),
                    "mov r11, qword ptr [rip + {slot}]",
                    "test r11, r11",
                    "jz {unloaded}",
                    "jmp r11",
                    concat!(".size ", stringify!($name), ", . - ", stringify!($name)),
                    slot = sym slots::$name,
                    unloaded = sym unloaded,
                );
                // `cbz` only reaches 1 MB, so it skips over a `b`, which reaches 128 MB
                // and gets a linker veneer beyond that.
                #[cfg(target_arch = "aarch64")]
                core::arch::global_asm!(
                    concat!(".globl ", stringify!($name)),
                    concat!(".type ", stringify!($name), ",%function"),
                    concat!(stringify!($name), ":"),
                    "adrp x16, {slot}",
                    "ldr x16, [x16, :lo12:{slot}]",
                    "cbz x16, 2f",
                    "br x16",
                    "2:",
                    "b {unloaded}",
                    concat!(".size ", stringify!($name), ", . - ", stringify!($name)),
                    slot = sym slots::$name,
                    unloaded = sym unloaded,
                );
            )*
            const SYMBOLS: &[(&str, &AtomicUsize)] = &[$((stringify!($name), &slots::$name)),*];
        };
    }

    trampolines!(
        cef_api_hash,
        cef_browser_host_create_browser_sync,
        cef_command_line_create,
        cef_do_message_loop_work,
        cef_execute_process,
        cef_initialize,
        cef_shutdown,
        cef_string_list_alloc,
        cef_string_list_append,
        cef_string_list_free,
        cef_string_list_size,
        cef_string_list_value,
        cef_string_userfree_utf16_free,
        cef_string_utf16_clear,
        cef_string_utf16_set,
        cef_string_utf16_to_utf8,
        cef_string_utf8_clear,
        cef_string_utf8_to_utf16,
        cef_write_json,
    );

    /// Loads libcef.so once per process; later calls return the first result.
    pub fn load() -> Result<(), String> {
        static LOADED: OnceLock<Result<(), String>> = OnceLock::new();
        LOADED
            .get_or_init(|| {
                let path = runtime_dir().join("libcef.so");
                if !path.exists() {
                    // l10n: for someone who builds Arakun from source
                    return Err(super::missing(&path, "run tools/install-cef.sh"));
                }
                let c_path =
                    CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
                let handle = unsafe { dlopen(c_path.as_ptr(), RTLD_NOW) };
                if handle.is_null() {
                    return Err(format!("dlopen {}: {}", path.display(), last_error()));
                }
                for (name, slot) in SYMBOLS {
                    let c_name = CString::new(*name).expect("symbol names have no NUL");
                    let addr = unsafe { dlsym(handle, c_name.as_ptr()) };
                    if addr.is_null() {
                        // l10n: a loader error, beside the system's own
                        return Err(format!("{} has no {name}", path.display()));
                    }
                    slot.store(addr as usize, Ordering::Release);
                }
                Ok(())
            })
            .clone()
    }

    fn last_error() -> String {
        let err = unsafe { dlerror() };
        if err.is_null() {
            return "unknown error".into(); // l10n: a loader error
        }
        unsafe { std::ffi::CStr::from_ptr(err) }
            .to_string_lossy()
            .into_owned()
    }
}

/// The framework CEF loads on macOS, inside [`runtime_dir`].
#[cfg(target_os = "macos")]
pub fn framework_dir() -> PathBuf {
    // l10n: a folder's name
    runtime_dir().join("Chromium Embedded Framework.framework")
}

#[cfg(target_os = "macos")]
mod macos {
    use std::sync::OnceLock;

    use super::framework_dir;

    /// Loads the framework once per process; later calls return the first result.
    pub fn load() -> Result<(), String> {
        static LOADED: OnceLock<Result<(), String>> = OnceLock::new();
        LOADED
            .get_or_init(|| {
                // l10n: a file's name
                let path = framework_dir().join("Chromium Embedded Framework");
                if !path.exists() {
                    // l10n: for someone who builds Arakun from source
                    return Err(super::missing(&path, "run tools/install-cef.sh"));
                }
                let c_path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
                    .map_err(|e| e.to_string())?;
                // SAFETY: a NUL-terminated path that outlives the call.
                if unsafe { cef::load_library(Some(&*c_path.as_ptr().cast())) } != 1 {
                    // l10n: a loader error, beside the system's own
                    return Err(format!("loading {} failed", path.display()));
                }
                Ok(())
            })
            .clone()
    }
}

#[cfg(windows)]
mod windows {
    use std::fs::File;
    use std::io::Read as _;
    use std::os::windows::ffi::OsStrExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use std::path::Path;
    use std::sync::{Mutex, OnceLock, PoisonError};

    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
    };
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_READ, MEM_COMMIT, MEMORY_BASIC_INFORMATION,
        MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY,
        PrefetchVirtualMemory, SEC_IMAGE, UnmapViewOfFile, VirtualQuery, WIN32_MEMORY_RANGE_ENTRY,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    use super::runtime_dir;

    /// Loads libcef.dll once per process; later calls return the first result.
    pub fn load() -> Result<(), String> {
        static LOADED: OnceLock<Result<(), String>> = OnceLock::new();
        LOADED
            .get_or_init(|| {
                let path = runtime_dir().join("libcef.dll");
                if !path.exists() {
                    return Err(super::missing(
                        &path,
                        // l10n: for someone who builds Arakun from source
                        "`cargo build` copies it next to arakun.exe; \
                         or point ARAKUN_CEF_DIR at a folder that has it",
                    ));
                }
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                // The altered search path finds chrome_elf.dll and the other DLLs it
                // imports next to it, wherever that is.
                let handle = unsafe {
                    LoadLibraryExW(
                        wide.as_ptr(),
                        std::ptr::null_mut(),
                        LOAD_WITH_ALTERED_SEARCH_PATH,
                    )
                };
                if handle.is_null() {
                    return Err(format!(
                        "loading {}: {}",
                        path.display(),
                        std::io::Error::last_os_error()
                    ));
                }
                Ok(())
            })
            .clone()
    }

    /// The DLLs `cef::initialize` runs code from, and the data files it reads.
    const DLLS: [&str; 2] = ["chrome_elf.dll", "libcef.dll"];
    const DATA: [&str; 5] = [
        "icudtl.dat",
        "v8_context_snapshot.bin",
        "resources.pak",
        "chrome_100_percent.pak",
        "chrome_200_percent.pak",
    ];

    /// Reads the runtime's files into memory, so that loading them on the main thread
    /// does not wait for the disk: libcef.dll alone is about 300 MB, many seconds of a
    /// hard disk. Quick when Windows still has them in memory. Blocks; call it off the
    /// main thread. A file it cannot read is left for `load` to report.
    pub fn warm() {
        // A second caller waits for the first instead of making the disk seek between two.
        static READING: Mutex<()> = Mutex::new(());
        let _reading = READING.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = runtime_dir();
        for name in DLLS {
            let _ = warm_dll(&dir.join(name));
        }
        let mut buffer = vec![0; 1024 * 1024];
        for name in DATA {
            if let Ok(mut file) = File::open(dir.join(name)) {
                while matches!(file.read(&mut buffer), Ok(n) if n > 0) {}
            }
        }
    }

    /// Brings every page of a DLL into memory without running any of it, and gives how
    /// many bytes that was. It is mapped the way the loader maps it: Windows keeps the
    /// pages of a file read as data apart from those of one mapped as a program.
    pub(super) fn warm_dll(path: &Path) -> std::io::Result<usize> {
        let file = File::open(path)?;
        // SAFETY: a file handle open for the call; the mapping holds its own reference.
        let mapping = unsafe {
            CreateFileMappingW(
                file.as_raw_handle(),
                std::ptr::null(),
                PAGE_READONLY | SEC_IMAGE,
                0,
                0,
                std::ptr::null(),
            )
        };
        if mapping.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a valid mapping, closed once: the view keeps it alive.
        let (view, error) = unsafe {
            let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
            let error = std::io::Error::last_os_error();
            CloseHandle(mapping);
            (view, error)
        };
        if view.Value.is_null() {
            return Err(error);
        }
        let read = read_view(view);
        // SAFETY: the view mapped above, not used after this.
        unsafe { UnmapViewOfFile(view) };
        Ok(read)
    }

    /// Reads a mapped view, one region of equal protection at a time.
    fn read_view(view: MEMORY_MAPPED_VIEW_ADDRESS) -> usize {
        /// Windows reads a missing page together with the ones around it, so touching
        /// one in each 64 KB is enough, and quick when they are all in memory.
        const STEP: usize = 64 * 1024;
        /// How much is asked of the disk at once.
        const CHUNK: usize = 8 * 1024 * 1024;
        let base = view.Value;
        let mut at = base.cast::<u8>().cast_const();
        let mut read = 0;
        loop {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            // SAFETY: VirtualQuery takes any address and fills a struct of the size given.
            let known = unsafe {
                VirtualQuery(at.cast(), &mut info, size_of::<MEMORY_BASIC_INFORMATION>())
            };
            // Past the end of the view: free memory, or somebody else's.
            if known == 0 || info.AllocationBase != base {
                return read;
            }
            if info.State == MEM_COMMIT && info.Protect & (PAGE_NOACCESS | PAGE_GUARD) == 0 {
                for start in (0..info.RegionSize).step_by(CHUNK) {
                    let len = CHUNK.min(info.RegionSize - start);
                    // SAFETY: `start..start + len` is inside a committed, readable region
                    // of a view that stays mapped until this returns.
                    unsafe {
                        let chunk = at.add(start);
                        let range = WIN32_MEMORY_RANGE_ENTRY {
                            VirtualAddress: chunk.cast_mut().cast(),
                            NumberOfBytes: len,
                        };
                        // Large reads in file order. It is only a hint, so the pages are
                        // also touched: that waits until they are there.
                        PrefetchVirtualMemory(GetCurrentProcess(), 1, &range, 0);
                        for page in (0..len).step_by(STEP) {
                            std::ptr::read_volatile(chunk.add(page));
                        }
                    }
                    read += len;
                }
            }
            at = at.wrapping_add(info.RegionSize);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::windows::warm_dll;

    #[test]
    fn warming_reads_a_whole_dll() {
        let root = std::env::var("SystemRoot").unwrap();
        let dll = std::path::Path::new(&root)
            .join("System32")
            .join("shell32.dll");
        let size = std::fs::metadata(&dll).unwrap().len() as usize;
        // Mapped, sections are rounded up to pages; the signature at the end is left out.
        assert!(warm_dll(&dll).unwrap() > size / 2);
    }

    #[test]
    fn warming_what_is_not_a_dll_is_an_error() {
        let dir = std::env::temp_dir();
        assert!(warm_dll(&dir.join("arakun-no-such.dll")).is_err());
        let text = dir.join(format!("arakun-not-a-dll-{}.dll", std::process::id()));
        std::fs::write(&text, "not a program").unwrap();
        let result = warm_dll(&text);
        let _ = std::fs::remove_file(&text);
        assert!(result.is_err());
    }
}
