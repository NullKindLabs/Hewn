//! Windows OS-enforced network isolation for local inference workers.
//!
//! Spawns worker binaries inside a zero-capability **AppContainer** (kernel-enforced denial of
//! outbound network, listening sockets, DNS, and loopback access) attached to a **Job Object**
//! with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Only the explicit worker binary and caller-specified
//! model/input paths receive read (and execute for the binary) ACL grants; the environment is
//! cleared to minimal system entries and only anonymous stdin/stdout/stderr pipes are inherited.
//!
//! Fails closed with `WorkerError::Isolation` whenever AppContainer or Job Object setup fails.

use std::collections::BTreeMap;
#[cfg(target_os = "windows")]
use std::ffi::OsStr;
#[cfg(target_os = "windows")]
use std::io::Read;
#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;
#[cfg(target_os = "windows")]
use std::os::windows::io::FromRawHandle;
#[cfg(target_os = "windows")]
use std::path::Path;
#[cfg(target_os = "windows")]
use std::ptr;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "windows")]
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, SetHandleInformation, ERROR_ALREADY_EXISTS,
    ERROR_SUCCESS, GENERIC_EXECUTE, GENERIC_READ, HANDLE, HANDLE_FLAG_INHERIT, HLOCAL,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW,
    EXPLICIT_ACCESS_W, GRANT_ACCESS, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, TRUSTEE_IS_SID,
    TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
    GetAppContainerFolderPath,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Security::{
    FreeSid, ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Com::CoTaskMemFree;
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Pipes::CreatePipe;
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

#[cfg(target_os = "windows")]
use crate::workers::{ProcessOutput, WorkerError};

#[cfg(target_os = "windows")]
const APP_CONTAINER_NAME: &str = "NullKindLabs.Afterquill.Worker";
#[cfg(target_os = "windows")]
const APP_CONTAINER_DISPLAY: &str = "Afterquill Local Worker Sandbox";
#[cfg(target_os = "windows")]
const APP_CONTAINER_DESC: &str = "Zero-capability network-denied sandbox for local inference workers";

#[cfg(target_os = "windows")]
const HRESULT_ALREADY_EXISTS: i32 = (0x8007_0000u32 | ERROR_ALREADY_EXISTS) as i32;

#[cfg(target_os = "windows")]
fn wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
fn wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
struct OwnedHandle(HANDLE);

#[cfg(target_os = "windows")]
unsafe impl Send for OwnedHandle {}

#[cfg(target_os = "windows")]
impl OwnedHandle {
    fn is_valid(&self) -> bool {
        !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE
    }

    fn raw(&self) -> HANDLE {
        self.0
    }

    fn into_raw(mut self) -> HANDLE {
        let h = self.0;
        self.0 = ptr::null_mut();
        h
    }
}

#[cfg(target_os = "windows")]
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.is_valid() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[cfg(target_os = "windows")]
struct OwnedSid(PSID);

#[cfg(target_os = "windows")]
impl Drop for OwnedSid {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { FreeSid(self.0) };
        }
    }
}

#[cfg(target_os = "windows")]
struct LocalMemGuard(HLOCAL);

#[cfg(target_os = "windows")]
impl Drop for LocalMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

#[cfg(target_os = "windows")]
struct CoTaskMemGuard(*const core::ffi::c_void);

#[cfg(target_os = "windows")]
impl Drop for CoTaskMemGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(self.0) };
        }
    }
}

#[cfg(target_os = "windows")]
unsafe fn read_wide_cstr(ptr: *const u16) -> String {
    let mut len = 0usize;
    while len < 32_768 && *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}

#[cfg(target_os = "windows")]
struct AttrList {
    buf: Vec<u8>,
    initialized: bool,
}

#[cfg(target_os = "windows")]
impl AttrList {
    fn new(count: u32) -> Result<Self, WorkerError> {
        let mut size: usize = 0;
        unsafe {
            InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut size);
        }
        if size == 0 {
            return Err(WorkerError::Isolation(
                "InitializeProcThreadAttributeList returned size 0".into(),
            ));
        }
        let mut buf = vec![0u8; size];
        let ok = unsafe {
            InitializeProcThreadAttributeList(
                buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST,
                count,
                0,
                &mut size,
            )
        };
        if ok == 0 {
            return Err(WorkerError::Isolation(
                "InitializeProcThreadAttributeList failed".into(),
            ));
        }
        Ok(Self {
            buf,
            initialized: true,
        })
    }

    fn as_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
    }
}

#[cfg(target_os = "windows")]
impl Drop for AttrList {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
        }
    }
}

#[cfg(target_os = "windows")]
fn ensure_app_container_sid() -> Result<OwnedSid, WorkerError> {
    let name = wide_str(APP_CONTAINER_NAME);
    let display = wide_str(APP_CONTAINER_DISPLAY);
    let desc = wide_str(APP_CONTAINER_DESC);
    let mut sid: PSID = ptr::null_mut();
    let hr = unsafe {
        CreateAppContainerProfile(
            name.as_ptr(),
            display.as_ptr(),
            desc.as_ptr(),
            ptr::null(),
            0, // Zero capabilities: kernel denies network, DNS, loopback, and listeners.
            &mut sid,
        )
    };
    if hr == 0 && !sid.is_null() {
        return Ok(OwnedSid(sid));
    }
    if hr == HRESULT_ALREADY_EXISTS {
        let hr2 = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
        if hr2 == 0 && !sid.is_null() {
            return Ok(OwnedSid(sid));
        }
        return Err(WorkerError::Isolation(format!(
            "DeriveAppContainerSidFromAppContainerName failed (HRESULT 0x{hr2:08x})"
        )));
    }
    Err(WorkerError::Isolation(format!(
        "CreateAppContainerProfile failed (HRESULT 0x{hr:08x})"
    )))
}

#[cfg(target_os = "windows")]
fn app_container_folder_path(sid: PSID) -> Result<String, WorkerError> {
    let mut sid_str_ptr: *mut u16 = ptr::null_mut();
    let ok = unsafe { ConvertSidToStringSidW(sid, &mut sid_str_ptr) };
    if ok == 0 || sid_str_ptr.is_null() {
        let code = unsafe { GetLastError() };
        return Err(WorkerError::Isolation(format!(
            "ConvertSidToStringSidW failed (Win32 error {code})"
        )));
    }
    let _sid_guard = LocalMemGuard(sid_str_ptr as HLOCAL);

    let mut folder_ptr: *mut u16 = ptr::null_mut();
    let hr = unsafe { GetAppContainerFolderPath(sid_str_ptr, &mut folder_ptr) };
    if hr != 0 || folder_ptr.is_null() {
        return Err(WorkerError::Isolation(format!(
            "GetAppContainerFolderPath failed (HRESULT 0x{hr:08x})"
        )));
    }
    let _folder_guard = CoTaskMemGuard(folder_ptr as *const core::ffi::c_void);
    let path = unsafe { read_wide_cstr(folder_ptr) };
    if path.trim().is_empty() {
        return Err(WorkerError::Isolation(
            "GetAppContainerFolderPath returned an empty path".into(),
        ));
    }
    Ok(path)
}

#[cfg(target_os = "windows")]
fn is_under_system_root(path: &Path) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let norm_root = root.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    let norm_path = path.to_string_lossy().to_ascii_lowercase();
    norm_path == norm_root
        || norm_path.starts_with(&format!(r"{norm_root}\"))
        || norm_path.starts_with(&format!("{norm_root}/"))
}

#[cfg(target_os = "windows")]
fn grant_sid_access(path: &Path, sid: PSID, execute: bool) -> Result<(), WorkerError> {
    if is_under_system_root(path) {
        // ALL APPLICATION PACKAGES already holds read/execute on %SystemRoot%.
        return Ok(());
    }
    let wide_path = wide_null(path.as_os_str());
    let mut old_dacl: *mut ACL = ptr::null_mut();
    let mut sec_desc: PSECURITY_DESCRIPTOR = ptr::null_mut();
    let err = unsafe {
        GetNamedSecurityInfoW(
            wide_path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut old_dacl,
            ptr::null_mut(),
            &mut sec_desc,
        )
    };
    if err != ERROR_SUCCESS {
        return Err(WorkerError::Isolation(format!(
            "GetNamedSecurityInfoW failed for {} (error {err})",
            path.display()
        )));
    }
    let inheritance = if path.is_dir() {
        SUB_CONTAINERS_AND_OBJECTS_INHERIT
    } else {
        NO_INHERITANCE
    };
    let perms = if execute {
        FILE_GENERIC_READ | FILE_GENERIC_EXECUTE | GENERIC_READ | GENERIC_EXECUTE
    } else {
        FILE_GENERIC_READ | GENERIC_READ
    };
    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: perms,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: inheritance,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid as *mut u16,
        },
    };
    let mut new_dacl: *mut ACL = ptr::null_mut();
    let acl_err = unsafe { SetEntriesInAclW(1, &ea, old_dacl, &mut new_dacl) };
    if acl_err != ERROR_SUCCESS || new_dacl.is_null() {
        if !sec_desc.is_null() {
            unsafe { LocalFree(sec_desc as HLOCAL) };
        }
        return Err(WorkerError::Isolation(format!(
            "SetEntriesInAclW failed for {} (error {acl_err})",
            path.display()
        )));
    }
    let set_err = unsafe {
        SetNamedSecurityInfoW(
            wide_path.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            new_dacl,
            ptr::null(),
        )
    };
    unsafe {
        LocalFree(new_dacl as HLOCAL);
        if !sec_desc.is_null() {
            LocalFree(sec_desc as HLOCAL);
        }
    }
    if set_err != ERROR_SUCCESS {
        return Err(WorkerError::Isolation(format!(
            "SetNamedSecurityInfoW failed for {} (error {set_err})",
            path.display()
        )));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn create_kill_on_close_job() -> Result<OwnedHandle, WorkerError> {
    let job = OwnedHandle(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) });
    if !job.is_valid() {
        return Err(WorkerError::Isolation("CreateJobObjectW failed".into()));
    }
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let ok = unsafe {
        SetInformationJobObject(
            job.raw(),
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if ok == 0 {
        return Err(WorkerError::Isolation(
            "SetInformationJobObject(KILL_ON_JOB_CLOSE) failed".into(),
        ));
    }
    Ok(job)
}

#[cfg(target_os = "windows")]
fn terminate_process_and_wait(process: &OwnedHandle) {
    unsafe {
        TerminateProcess(process.raw(), 1);
        WaitForSingleObject(process.raw(), 2000);
    }
}

#[cfg(target_os = "windows")]
fn make_pipe(parent_writes: bool) -> Result<(OwnedHandle, OwnedHandle), WorkerError> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    let mut read_h: HANDLE = ptr::null_mut();
    let mut write_h: HANDLE = ptr::null_mut();
    let ok = unsafe { CreatePipe(&mut read_h, &mut write_h, &sa, 0) };
    if ok == 0 {
        return Err(WorkerError::Spawn("CreatePipe failed".into()));
    }
    let read_owned = OwnedHandle(read_h);
    let write_owned = OwnedHandle(write_h);
    let parent_end = if parent_writes {
        write_owned.raw()
    } else {
        read_owned.raw()
    };
    let flag_ok = unsafe { SetHandleInformation(parent_end, HANDLE_FLAG_INHERIT, 0) };
    if flag_ok == 0 {
        return Err(WorkerError::Spawn("SetHandleInformation failed".into()));
    }
    if parent_writes {
        Ok((write_owned, read_owned))
    } else {
        Ok((read_owned, write_owned))
    }
}

/// Windows CommandLineToArgvW-compatible argument quoting.
#[cfg(target_os = "windows")]
fn append_quoted_arg(cmd: &mut String, arg: &str) {
    if !arg.is_empty() && !arg.chars().any(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '"')) {
        cmd.push_str(arg);
        return;
    }
    cmd.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..(backslashes * 2 + 1) {
                cmd.push('\\');
            }
            cmd.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                cmd.push('\\');
            }
            backslashes = 0;
            cmd.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        cmd.push('\\');
    }
    cmd.push('"');
}

fn trim_windows_trailing_seps(path: &str) -> &str {
    path.trim().trim_end_matches(['\\', '/'])
}

fn join_windows_path(base: &str, leaf: &str) -> String {
    let base = trim_windows_trailing_seps(base);
    let leaf = leaf.trim_start_matches(['\\', '/']);
    format!(r"{base}\{leaf}")
}

fn resolve_system_drive(system_root: &str, env_system_drive: Option<&str>) -> String {
    let is_drive = |s: &str| {
        let b = s.as_bytes();
        b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
    };
    if let Some(prefix) = system_root.get(0..2) {
        if is_drive(prefix) {
            return prefix.to_ascii_uppercase();
        }
    }
    if let Some(d) = env_system_drive.map(str::trim) {
        if is_drive(d) {
            return d.to_ascii_uppercase();
        }
    }
    "C:".into()
}

/// Builds the strict minimal allowlist of environment entries for sandboxed AppContainer workers.
///
/// Only OS system locations and the AppContainer's own isolated `AC` folder (from
/// `GetAppContainerFolderPath`, never the host user's profile, roaming AppData, temp directory, or
/// arbitrary parent environment variables) are included.
fn minimal_sandbox_env_entries(
    system_root: &str,
    env_system_drive: Option<&str>,
    app_container_dir: &str,
) -> Vec<(String, String)> {
    let root = trim_windows_trailing_seps(system_root);
    let root = if root.is_empty() { r"C:\Windows" } else { root };
    let drive = resolve_system_drive(root, env_system_drive);
    let system32 = join_windows_path(root, "System32");
    let comspec = join_windows_path(&system32, "cmd.exe");
    let path = format!("{system32};{root}");
    let ac_dir = trim_windows_trailing_seps(app_container_dir);

    let mut entries = vec![
        ("ComSpec".to_string(), comspec),
        ("LC_ALL".to_string(), "C".to_string()),
        ("PATH".to_string(), path),
        ("SystemDrive".to_string(), drive),
        ("SystemRoot".to_string(), root.to_string()),
        ("windir".to_string(), root.to_string()),
    ];
    if !ac_dir.is_empty() {
        let temp = join_windows_path(ac_dir, "Temp");
        entries.push(("APPDATA".to_string(), ac_dir.to_string()));
        entries.push(("LOCALAPPDATA".to_string(), ac_dir.to_string()));
        entries.push(("TEMP".to_string(), temp.clone()));
        entries.push(("TMP".to_string(), temp));
        entries.push(("USERPROFILE".to_string(), ac_dir.to_string()));
    }
    entries
}

/// Serializes environment entries into a `CREATE_UNICODE_ENVIRONMENT` block sorted
/// case-insensitively by variable name, deduplicated, and terminated with a double null (`\0\0`).
fn build_env_block(entries: Vec<(String, String)>) -> Vec<u16> {
    let mut map: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (key, value) in entries {
        if key.is_empty() || key.contains('=') || key.contains('\0') || value.contains('\0') {
            continue;
        }
        map.insert(key.to_uppercase(), (key, value));
    }
    let mut block: Vec<u16> = Vec::new();
    for (_sort_key, (key, value)) in map {
        block.extend(key.encode_utf16());
        block.push(b'=' as u16);
        block.extend(value.encode_utf16());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

#[cfg(target_os = "windows")]
fn minimal_env_block(system_root: &str, app_container_dir: &str) -> Vec<u16> {
    let env_drive = std::env::var("SystemDrive").ok();
    let entries = minimal_sandbox_env_entries(system_root, env_drive.as_deref(), app_container_dir);
    build_env_block(entries)
}

#[cfg(target_os = "windows")]
pub struct SandboxedWindowsProcess {
    job: OwnedHandle,
    process: OwnedHandle,
    pub stdin: Option<std::fs::File>,
    pub stdout: Option<std::fs::File>,
    pub stderr: Option<std::fs::File>,
}

#[cfg(target_os = "windows")]
impl SandboxedWindowsProcess {
    pub fn spawn(
        program: &Path,
        args: &[String],
        read_paths: &[&Path],
        pipe_stdin: bool,
    ) -> Result<Self, WorkerError> {
        let sid = ensure_app_container_sid()?;
        let ac_dir = app_container_folder_path(sid.0)?;
        let temp_dir = join_windows_path(&ac_dir, "Temp");
        if let Err(err) = std::fs::create_dir_all(&temp_dir) {
            return Err(WorkerError::Isolation(format!(
                "could not prepare AppContainer temp directory {temp_dir}: {err}"
            )));
        }
        let job = create_kill_on_close_job()?;

        // Grant zero-capability AppContainer SID read/execute on the worker binary and read on
        // explicit model/WAV/prompt inputs (never the whole user profile).
        grant_sid_access(program, sid.0, true)?;
        for path in read_paths {
            if path.exists() {
                grant_sid_access(path, sid.0, false)?;
            }
        }

        let (parent_stdin, child_stdin) = make_pipe(true)?;
        let (parent_stdout, child_stdout) = make_pipe(false)?;
        let (parent_stderr, child_stderr) = make_pipe(false)?;

        let mut handle_list = [child_stdin.raw(), child_stdout.raw(), child_stderr.raw()];
        let mut caps = SECURITY_CAPABILITIES {
            AppContainerSid: sid.0,
            Capabilities: ptr::null_mut(),
            CapabilityCount: 0,
            Reserved: 0,
        };
        let mut attrs = AttrList::new(2)?;
        let ok_caps = unsafe {
            UpdateProcThreadAttribute(
                attrs.as_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                &mut caps as *mut _ as *const core::ffi::c_void,
                std::mem::size_of::<SECURITY_CAPABILITIES>(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if ok_caps == 0 {
            let code = unsafe { GetLastError() };
            return Err(WorkerError::Isolation(format!(
                "UpdateProcThreadAttribute(SECURITY_CAPABILITIES) failed (Win32 error {code})"
            )));
        }
        let ok_handles = unsafe {
            UpdateProcThreadAttribute(
                attrs.as_ptr(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handle_list.as_mut_ptr() as *const core::ffi::c_void,
                std::mem::size_of_val(&handle_list),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if ok_handles == 0 {
            let code = unsafe { GetLastError() };
            return Err(WorkerError::Isolation(format!(
                "UpdateProcThreadAttribute(HANDLE_LIST) failed (Win32 error {code})"
            )));
        }

        let mut si: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = child_stdin.raw();
        si.StartupInfo.hStdOutput = child_stdout.raw();
        si.StartupInfo.hStdError = child_stderr.raw();
        si.lpAttributeList = attrs.as_ptr();

        let mut cmd = String::new();
        append_quoted_arg(&mut cmd, &program.to_string_lossy());
        for arg in args {
            cmd.push(' ');
            append_quoted_arg(&mut cmd, arg);
        }
        let mut cmd_wide = wide_str(&cmd);
        let app_wide = wide_null(program.as_os_str());
        let system_root = std::env::var("SystemRoot")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| r"C:\Windows".into());
        let system32_wide = wide_str(&join_windows_path(&system_root, "System32"));
        let env = minimal_env_block(&system_root, &ac_dir);
        let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

        let flags = EXTENDED_STARTUPINFO_PRESENT
            | CREATE_UNICODE_ENVIRONMENT
            | CREATE_NO_WINDOW
            | CREATE_SUSPENDED;
        let created = unsafe {
            CreateProcessW(
                app_wide.as_ptr(),
                cmd_wide.as_mut_ptr(),
                ptr::null(),
                ptr::null(),
                1,
                flags,
                env.as_ptr() as *const core::ffi::c_void,
                system32_wide.as_ptr(),
                &si.StartupInfo,
                &mut pi,
            )
        };
        if created == 0 {
            let code = unsafe { GetLastError() };
            return Err(WorkerError::Isolation(format!(
                "could not start AppContainer worker {} (Win32 error {code}); refusing to run unsandboxed",
                program.display()
            )));
        }

        let process = OwnedHandle(pi.hProcess);
        let thread = OwnedHandle(pi.hThread);
        drop(child_stdin);
        drop(child_stdout);
        drop(child_stderr);

        let assigned = unsafe { AssignProcessToJobObject(job.raw(), process.raw()) };
        if assigned == 0 {
            let code = unsafe { GetLastError() };
            // The process is NOT in `job`, so TerminateJobObject would be a no-op and leak the
            // suspended child. Terminate the process handle directly and wait for exit.
            terminate_process_and_wait(&process);
            drop(thread);
            return Err(WorkerError::Isolation(format!(
                "AssignProcessToJobObject failed (Win32 error {code}); refusing to run unbounded worker"
            )));
        }

        let resumed = unsafe { ResumeThread(thread.raw()) };
        drop(thread);
        if resumed == u32::MAX {
            let code = unsafe { GetLastError() };
            unsafe {
                TerminateJobObject(job.raw(), 1);
            }
            terminate_process_and_wait(&process);
            return Err(WorkerError::Isolation(format!(
                "ResumeThread failed after Job Object assignment (Win32 error {code})"
            )));
        }

        let stdin = if pipe_stdin {
            Some(unsafe { std::fs::File::from_raw_handle(parent_stdin.into_raw()) })
        } else {
            drop(parent_stdin);
            None
        };
        let stdout = Some(unsafe { std::fs::File::from_raw_handle(parent_stdout.into_raw()) });
        let stderr = Some(unsafe { std::fs::File::from_raw_handle(parent_stderr.into_raw()) });

        Ok(Self {
            job,
            process,
            stdin,
            stdout,
            stderr,
        })
    }

    pub fn try_wait_exit_code(&self) -> Option<u32> {
        let state = unsafe { WaitForSingleObject(self.process.raw(), 0) };
        if state == WAIT_OBJECT_0 {
            let mut code: u32 = 1;
            let ok = unsafe { GetExitCodeProcess(self.process.raw(), &mut code) };
            if ok != 0 {
                Some(code)
            } else {
                Some(1)
            }
        } else if state == WAIT_TIMEOUT {
            None
        } else {
            Some(1)
        }
    }

    pub fn terminate(&self) {
        unsafe {
            TerminateJobObject(self.job.raw(), 1);
            WaitForSingleObject(self.process.raw(), 2000);
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for SandboxedWindowsProcess {
    fn drop(&mut self) {
        // Closing the job handle terminates all processes in the job automatically.
    }
}

#[cfg(target_os = "windows")]
pub fn run_sandboxed(
    program: &Path,
    args: &[String],
    read_paths: &[&Path],
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<ProcessOutput, WorkerError> {
    if cancel.load(Ordering::SeqCst) {
        return Err(WorkerError::Cancelled);
    }
    let started = Instant::now();
    let mut proc = SandboxedWindowsProcess::spawn(program, args, read_paths, false)?;
    let stdout = proc.stdout.take();
    let stderr = proc.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stdout {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut s) = stderr {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = started + timeout;
    let mut killed_reason: Option<WorkerError> = None;
    let exit_code = loop {
        if let Some(code) = proc.try_wait_exit_code() {
            break Some(code);
        }
        if cancel.load(Ordering::SeqCst) {
            killed_reason = Some(WorkerError::Cancelled);
            proc.terminate();
            break None;
        }
        if Instant::now() >= deadline {
            killed_reason = Some(WorkerError::TimedOut);
            proc.terminate();
            break None;
        }
        std::thread::sleep(Duration::from_millis(8));
    };
    let out_bytes = stdout_thread.join().unwrap_or_default();
    let err_bytes = stderr_thread.join().unwrap_or_default();
    let elapsed_ms = started.elapsed().as_millis();
    if let Some(reason) = killed_reason {
        return Err(reason);
    }
    let stdout_text = String::from_utf8_lossy(&out_bytes).to_string();
    let stderr_text = String::from_utf8_lossy(&err_bytes).to_string();
    match exit_code {
        Some(0) => Ok(ProcessOutput {
            stdout: stdout_text,
            stderr: stderr_text,
            elapsed_ms,
        }),
        Some(code) => {
            let detail = if stderr_text.trim().is_empty() {
                stdout_text.trim().chars().take(400).collect()
            } else {
                stderr_text.trim().chars().take(400).collect()
            };
            Err(WorkerError::Failed {
                status: format!("exit code {code}"),
                stderr: detail,
            })
        }
        None => Err(WorkerError::Cancelled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_env_block(block: &[u16]) -> Vec<String> {
        assert!(block.len() >= 2, "environment block must be double-null terminated");
        assert_eq!(&block[block.len() - 2..], &[0, 0]);
        let body = &block[..block.len() - 2];
        if body.is_empty() {
            return Vec::new();
        }
        body.split(|c| *c == 0)
            .map(|entry| String::from_utf16(entry).expect("valid utf-16 env entry"))
            .collect()
    }

    #[test]
    fn minimal_env_block_is_sorted_case_insensitively_and_double_null_terminated() {
        let entries = minimal_sandbox_env_entries(
            r"C:\Windows\",
            Some("d:"),
            r"C:\Users\alice\AppData\Local\Packages\NullKindLabs.Afterquill.Worker\AC\",
        );
        let decoded = decode_env_block(&build_env_block(entries));
        let keys: Vec<String> = decoded
            .iter()
            .map(|e| e.split('=').next().unwrap().to_string())
            .collect();
        let mut sorted = keys.clone();
        sorted.sort_by_key(|k| k.to_uppercase());
        assert_eq!(keys, sorted, "environment block must be sorted case-insensitively");
        assert_eq!(
            keys,
            vec![
                "APPDATA",
                "ComSpec",
                "LC_ALL",
                "LOCALAPPDATA",
                "PATH",
                "SystemDrive",
                "SystemRoot",
                "TEMP",
                "TMP",
                "USERPROFILE",
                "windir",
            ]
        );
        assert!(decoded.contains(&r"SystemDrive=C:".to_string()));
        assert!(decoded.contains(&r"SystemRoot=C:\Windows".to_string()));
        assert!(decoded.contains(&r"windir=C:\Windows".to_string()));
        assert!(decoded.contains(&r"ComSpec=C:\Windows\System32\cmd.exe".to_string()));
        assert!(decoded.contains(&r"PATH=C:\Windows\System32;C:\Windows".to_string()));
        assert!(decoded.contains(&r"LC_ALL=C".to_string()));
        assert!(decoded.contains(
            &r"LOCALAPPDATA=C:\Users\alice\AppData\Local\Packages\NullKindLabs.Afterquill.Worker\AC"
                .to_string()
        ));
        assert!(decoded.contains(
            &r"TEMP=C:\Users\alice\AppData\Local\Packages\NullKindLabs.Afterquill.Worker\AC\Temp"
                .to_string()
        ));
        assert!(decoded.contains(
            &r"TMP=C:\Users\alice\AppData\Local\Packages\NullKindLabs.Afterquill.Worker\AC\Temp"
                .to_string()
        ));
        // Never leak parent secrets or arbitrary host paths.
        assert!(!keys.iter().any(|k| {
            matches!(
                k.to_ascii_uppercase().as_str(),
                "GITHUB_TOKEN" | "GH_TOKEN" | "API_KEY" | "USERNAME" | "USERDOMAIN" | "HOME"
            )
        }));
    }

    #[test]
    fn build_env_block_deduplicates_and_rejects_invalid_entries() {
        let block = build_env_block(vec![
            ("".into(), "ignored".into()),
            ("BAD=KEY".into(), "ignored".into()),
            ("NUL".into(), "a\0b".into()),
            ("SystemRoot".into(), r"C:\Old".into()),
            ("systemroot".into(), r"C:\Windows".into()),
            ("SystemDrive".into(), "C:".into()),
        ]);
        let decoded = decode_env_block(&block);
        assert_eq!(decoded, vec!["SystemDrive=C:", r"systemroot=C:\Windows"]);
        assert_eq!(decode_env_block(&build_env_block(Vec::new())), Vec::<String>::new());
    }

    #[test]
    fn resolve_system_drive_handles_unicode_and_fallback() {
        assert_eq!(resolve_system_drive(r"d:\Windows", None), "D:");
        assert_eq!(resolve_system_drive("é", Some("e:")), "E:");
        assert_eq!(resolve_system_drive("é", Some("invalid")), "C:");
    }
}
