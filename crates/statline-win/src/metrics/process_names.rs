//! Display names for the small set of processes retained after ranking.
//!
//! Grouping always uses the kernel image name. File descriptions are untrusted
//! display text, not identifiers. Never keep an executable path or open handle
//! in the cache, and never load a target executable as code.

use super::filetime_to_u64;
use crate::to_wide;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, FILETIME};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW, GetFileAttributesW, GetFileVersionInfoSizeW,
    GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::core::{Owned, PCWSTR, PWSTR};

const CACHE_SIZE: usize = 128;
const MAX_LOOKUPS: usize = 24;
const LOOKUP_BUDGET: Duration = Duration::from_millis(8);
const MAX_RESOURCE_BYTES: u32 = 256 * 1024;

/// Owned by the detail sampler. An unused cache allocates nothing.
#[derive(Default)]
pub struct ProcessNames {
    cache: VecDeque<(u32, u64, String)>,
    resource: Vec<u32>,
    started: Option<Instant>,
    remaining: usize,
}

impl ProcessNames {
    /// Called once per process query, only when a detail view is visible.
    pub fn begin_sample(&mut self) {
        self.started = Some(Instant::now());
        self.remaining = MAX_LOOKUPS;
    }

    /// Resolve a representative PID once, including when the lookup fails.
    /// Stop starting new reads after the time budget. Deferred rows get a
    /// readable basename now and another chance at the next process query.
    pub fn display_name(&mut self, pid: u32, created: u64, image: &str) -> String {
        if let Some((_, _, name)) = self
            .cache
            .iter()
            .find(|(id, start, _)| (*id, *start) == (pid, created))
        {
            return name.clone();
        }
        if pid <= 4
            || created == 0
            || self.remaining == 0
            || self.started.is_none_or(|t| t.elapsed() >= LOOKUP_BUDGET)
        {
            return basename(image);
        }
        self.remaining -= 1;
        let name =
            resolve(pid, created, image, &mut self.resource).unwrap_or_else(|| basename(image));
        if self.cache.len() == CACHE_SIZE {
            self.cache.pop_front();
        }
        self.cache.push_back((pid, created, name.clone()));
        name
    }
}

fn basename(image: &str) -> String {
    let stem = image
        .rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("exe"))
        .map_or(image, |(stem, _)| stem);
    // Some inaccessible services use the entire display name as a single
    // PascalCase image stem. Split only long multiword stems, keeping initialisms.
    if stem.len() >= 14 && stem.bytes().all(|c| c.is_ascii_alphanumeric()) {
        let bytes = stem.as_bytes();
        let mut label = String::with_capacity(stem.len() + 4);
        let mut boundaries = 0;
        for (i, &c) in bytes.iter().enumerate() {
            if i > 0
                && c.is_ascii_uppercase()
                && (bytes[i - 1].is_ascii_lowercase()
                    || (bytes[i - 1].is_ascii_uppercase()
                        && bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase)))
            {
                boundaries += 1;
                label.push(' ');
            }
            label.push(c as char);
        }
        if boundaries >= 2 {
            return label;
        }
    }
    stem.chars().filter(|&c| safe_char(c)).collect()
}

fn safe_char(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A few common hosts have inaccessible or generic version resources.
/// An access-denied fallback is a best-effort label, not a verified identity.
fn windows_label(image: &str) -> Option<&'static str> {
    const HOSTS: &[(&str, &str)] = &[
        ("MsMpEng.exe", "Antimalware Service Executable"),
        ("svchost.exe", "Service Host"),
        ("dwm.exe", "Desktop Window Manager"),
        ("csrss.exe", "Client Server Runtime Process"),
        ("lsass.exe", "Local Security Authority Process"),
        ("SearchHost.exe", "Windows Search"),
        ("SearchIndexer.exe", "Microsoft Windows Search Indexer"),
        ("TiWorker.exe", "Windows Modules Installer Worker"),
        ("MoUsoCoreWorker.exe", "MoUSO Core Worker Process"),
        ("PhoneExperienceHost.exe", "Phone Link"),
        ("TextInputHost.exe", "Windows Input Experience"),
        (
            "StartMenuExperienceHost.exe",
            "Windows Start Experience Host",
        ),
        ("RuntimeBroker.exe", "Runtime Broker"),
        ("WmiPrvSE.exe", "WMI Provider Host"),
        ("WUDFHost.exe", "Windows Driver Foundation"),
        ("mscorsvw.exe", ".NET Runtime Optimization Service"),
        ("taskhostw.exe", "Host Process for Windows Tasks"),
        ("sihost.exe", "Shell Infrastructure Host"),
        ("audiodg.exe", "Windows Audio Device Graph Isolation"),
        ("dllhost.exe", "COM Surrogate"),
        ("spoolsv.exe", "Print Spooler"),
        ("winlogon.exe", "Windows Logon Application"),
        ("services.exe", "Services and Controller app"),
    ];
    HOSTS
        .iter()
        .find_map(|(exe, label)| image.eq_ignore_ascii_case(exe).then_some(*label))
}

fn resolve(pid: u32, created: u64, image: &str, resource: &mut Vec<u32>) -> Option<String> {
    if pid == super::process::current_pid() && image.eq_ignore_ascii_case("statline.exe") {
        return Some(statline_core::APP_NAME.to_owned());
    }
    // SAFETY: only query access is requested. A successful call transfers a
    // new, non-inheritable handle to Owned, which closes it on every exit.
    let process = unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(handle) => Owned::new(handle),
            Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
                return windows_label(image).map(String::from);
            }
            Err(_) => return None,
        }
    };
    let mut start = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: this handle has query rights and the four outputs are distinct.
    unsafe { GetProcessTimes(*process, &mut start, &mut exit, &mut kernel, &mut user) }.ok()?;
    if filetime_to_u64(start) != created {
        return None; // PID recycled since the process table was sampled.
    }
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: len is the capacity in WCHARs. The handle stays alive until
    // the query completes. Long paths simply fall back to the image name.
    unsafe {
        QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    let path = path.get(..=len as usize)?;
    if !local_file(path) {
        return None;
    }
    let host = windows_label(image).filter(|_| in_system_folder(path));
    version_label(path, resource, host.is_none()).or_else(|| host.map(String::from))
}

fn local_file(path: &[u16]) -> bool {
    // Only conventional absolute drive paths. UNC, device and mapped network
    // paths must never reach the version reader. Skip cloud placeholders too.
    if path.len() < 5
        || path.last() != Some(&0)
        || path[..path.len() - 1].contains(&0)
        || !u8::try_from(path[0]).is_ok_and(|letter| letter.is_ascii_alphabetic())
        || path[1..3] != [b':' as u16, b'\\' as u16]
    {
        return false;
    }
    let root = [path[0], path[1], path[2], 0];
    // SAFETY: both paths have a trailing NUL and live through their calls.
    unsafe {
        GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED
            && GetFileAttributesW(PCWSTR(path.as_ptr()))
                & (FILE_ATTRIBUTE_OFFLINE.0
                    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
                    | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
                    | FILE_ATTRIBUTE_REPARSE_POINT.0)
                == 0
    }
}

fn in_system_folder(path: &[u16]) -> bool {
    let mut root = [0u16; 260];
    // SAFETY: the binding passes the capacity of our writable array.
    let len = unsafe { GetWindowsDirectoryW(Some(&mut root)) } as usize;
    if len == 0 || len >= root.len() || path.get(len) != Some(&(b'\\' as u16)) {
        return false;
    }
    if !String::from_utf16_lossy(&path[..len])
        .eq_ignore_ascii_case(&String::from_utf16_lossy(&root[..len]))
    {
        return false;
    }
    // Exclude writable locations like Windows\Temp, even with a familiar filename.
    let rest = String::from_utf16_lossy(&path[len + 1..]);
    rest.split_once('\\').is_some_and(|(folder, _)| {
        [
            "System32",
            "SysWOW64",
            "SystemApps",
            "WinSxS",
            "Microsoft.NET",
        ]
        .iter()
        .any(|candidate| folder.eq_ignore_ascii_case(candidate))
    })
}

fn version_label(path: &[u16], resource: &mut Vec<u32>, allow_product: bool) -> Option<String> {
    const TRANSLATION: &str = r"\VarFileInfo\Translation";
    if path.last() != Some(&0) {
        return None;
    }
    let path = PCWSTR(path.as_ptr());
    // SAFETY: the path is NUL-terminated and is borrowed only for these calls.
    let bytes = unsafe { GetFileVersionInfoSizeW(path, None) };
    if bytes == 0 || bytes > MAX_RESOURCE_BYTES {
        return None;
    }
    resource.clear();
    resource.resize((bytes as usize).div_ceil(4), 0);
    // SAFETY: the DWORD-aligned scratch buffer holds the full reported size.
    unsafe { GetFileVersionInfoW(path, None, bytes, resource.as_mut_ptr().cast()) }.ok()?;
    let query = |key: &str| {
        let name = to_wide(OsStr::new(key));
        let mut value = std::ptr::null_mut();
        let mut length = 0;
        // SAFETY: resource holds a successful GetFileVersionInfoW result, name
        // is terminated and the output variables live through the call.
        let found = unsafe {
            VerQueryValueW(
                resource.as_ptr().cast(),
                PCWSTR(name.as_ptr()),
                &mut value,
                &mut length,
            )
        };
        if !found.as_bool() {
            return None;
        }
        // Translation sizes are bytes, string sizes are WCHARs. Validate both
        // the offset and length before taking a slice of the owned allocation.
        let offset = (value as usize).checked_sub(resource.as_ptr() as usize)?;
        if offset % 2 != 0 {
            return None;
        }
        let units = if key == TRANSLATION {
            length / 2
        } else {
            length
        } as usize;
        // SAFETY: a u32 array is aligned for u16 and contains twice as many
        // initialized u16 values. The reference cannot outlive resource.
        let data = unsafe {
            std::slice::from_raw_parts(resource.as_ptr().cast::<u16>(), resource.len() * 2)
        };
        data.get(offset / 2..)?.get(..units)
    };
    let pairs = query(TRANSLATION).unwrap_or_default().chunks_exact(2);
    // Some apps omit or misreport the translation table. Try conventional
    // Unicode and Windows-1252 English blocks after the advertised languages.
    for field in std::iter::once("FileDescription").chain(allow_product.then_some("ProductName")) {
        for (lang, cp) in pairs
            .clone()
            .take(4)
            .map(|p| (p[0], p[1]))
            .chain([(0x0409, 1200), (0x0409, 1252)])
        {
            let key = format!(r"\StringFileInfo\{lang:04x}{cp:04x}\{field}");
            if let Some(label) = query(&key).and_then(clean_label) {
                return Some(label);
            }
        }
    }
    None
}

fn clean_label(value: &[u16]) -> Option<String> {
    let value = value.strip_suffix(&[0]).unwrap_or(value);
    if value.is_empty() || value.len() > 128 {
        return None;
    }
    let text = String::from_utf16(value).ok()?;
    let text = text.trim();
    if text.is_empty()
        || !text.chars().all(safe_char)
        || text.contains('\\')
        || text.to_ascii_lowercase().ends_with(".exe")
        || text.contains("Windows® Operating System")
        || text.contains("Windows Operating System")
    {
        return None;
    }
    Some(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_localized_windows_file_description() {
        use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut directory = [0u16; 260];
        // SAFETY: the binding passes the size of the writable array.
        let n = unsafe { GetSystemDirectoryW(Some(&mut directory)) } as usize;
        assert!((1..directory.len()).contains(&n));
        let mut path = directory[..n].to_vec();
        path.extend(r"\kernel32.dll".encode_utf16());
        path.push(0);
        assert!(local_file(&path));
        assert!(in_system_folder(&path));
        let label = version_label(&path, &mut Vec::new(), false).expect("kernel32 version");
        assert!(!label.is_empty());
    }

    #[test]
    fn remote_and_malformed_paths_never_reach_the_version_reader() {
        for path in [
            r"\\host\app.exe",
            r"\\?\C:\app.exe",
            r"app.exe",
            r"C:app.exe",
            "",
        ] {
            assert!(!local_file(&to_wide(OsStr::new(path))));
        }
    }

    #[test]
    fn rejects_malformed_or_misleading_metadata() {
        for text in [
            "",
            "  ",
            "bad\0field",
            "app.ExE",
            r"C:\foo",
            "a\nb",
            "a\u{202e}b",
            "Microsoft® Windows® Operating System",
        ] {
            assert_eq!(clean_label(&to_wide(OsStr::new(text))), None);
        }
        assert_eq!(clean_label(&[0xd800]), None);
        assert_eq!(clean_label(&[65; 129]), None);
        assert_eq!(
            clean_label(&to_wide(OsStr::new("  متصفح  "))).as_deref(),
            Some("متصفح")
        );
    }

    #[test]
    fn friendly_fallbacks_preserve_names_and_drop_only_the_final_exe_extension() {
        assert_eq!(basename("A.B.应用.EXE"), "A.B.应用");
        assert_eq!(basename("Memory Compression"), "Memory Compression");
        assert_eq!(basename("foo.exe.bak"), "foo.exe.bak");
        assert_eq!(
            basename("ExamplePDFReaderUpdateService.exe"),
            "Example PDF Reader Update Service"
        );
        assert_eq!(basename("LongProductName-v2.exe"), "LongProductName-v2");
        assert_eq!(basename("PowerShell.exe"), "PowerShell");
        assert_eq!(windows_label("DWM.exe"), Some("Desktop Window Manager"));
        assert_eq!(windows_label("third-party.exe"), None);
    }

    #[test]
    fn cache_distinguishes_pid_reuse_and_deferred_rows_are_not_cached() {
        let mut names = ProcessNames::default();
        names.cache.push_back((17, 42, String::from("First")));
        assert_eq!(names.display_name(17, 42, "one.exe"), "First");
        assert_eq!(names.display_name(17, 43, "two.exe"), "two");
        assert_eq!(names.cache.len(), 1);
        assert!(
            resolve(
                super::super::process::current_pid(),
                1,
                "old.exe",
                &mut Vec::new()
            )
            .is_none()
        );
    }
}
