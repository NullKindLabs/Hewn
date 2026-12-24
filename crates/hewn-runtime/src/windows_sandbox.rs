//! Windows OS-enforced network isolation for local inference workers.
//!
//! Spawns worker binaries inside a zero-capability **AppContainer** (kernel-enforced denial of
//! outbound network, listening sockets, DNS, and loopback access) attached to a **Job Object**
//! with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`. Only the explicit worker binary and caller-specified
//! model/input paths receive read (and execute for the binary) ACL grants; the environment is
//! cleared to minimal system entries and only anonymous stdin/stdout/stderr pipes are inherited.
//!
//! Fails closed with `WorkerError::Isolation` whenever AppContainer or Job Object setup fails.

#![cfg(target_os = "windows")]

use std::ffi::OsStr;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, SetHandleInformation, ERROR_ALREADY_EXISTS, ERROR_SUCCESS,
    GENERIC_EXECUTE, GENERIC_READ, HANDLE, HANDLE_FLAG_INHERIT, HLOCAL, INVALID_HANDLE_VALUE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W,
    GRANT_ACCESS, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN,
    TRUSTEE_W,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{
    FreeSid, ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
    STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

use crate::workers::{ProcessOutput, WorkerError};

const APP_CONTAINER_NAME: &str = "NullKindLabs.Afterquill.Worker";
const APP_CONTAINER_DISPLAY: &str = "Afterquill Local Worker Sandbox";
const APP_CONTAINER_DESC: &str = "Zero-capability network-denied sandbox for local inference workers";

const HRESULT_ALREADY_EXISTS: i32 = (0x8007_0000u32 | ERROR_ALREADY_EXISTS) as i32;

fn wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct OwnedHandle(HANDLE);

unsafe impl Send for OwnedHandle {}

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

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.is_valid() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

struct OwnedSid(PSID);

impl Drop for OwnedSid {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { FreeSid(self.0) };
        }
    }
}

struct AttrList {
    buf: Vec<u8>,
    initialized: bool,
}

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

impl Drop for AttrList {
    fn drop(&mut self) {
        if self.initialized {
            unsafe { DeleteProcThreadAttributeList(self.as_ptr()) };
        }
    }
}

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

fn is_under_system_root(path: &Path) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let norm_root = root.trim_end_matches(['\\', '/']).to_ascii_lowercase();
    let norm_path = path.to_string_lossy().to_ascii_lowercase();
    norm_path == norm_root
        || norm_path.starts_with(&format!(r"{norm_root}\"))
        || norm_path.starts_with(&format!("{norm_root}/"))
}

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

fn minimal_env_block() -> Vec<u16> {
    let mut entries: Vec<String> = vec!["LC_ALL=C".into()];
    if let Ok(root) = std::env::var("SystemRoot") {
        entries.push(format!("SystemRoot={root}"));
        if let Some(drive) = root.get(0..2) {
            entries.push(format!("SystemDrive={drive}"));
        }
    } else {
        entries.push("SystemRoot=C:\\Windows".into());
        entries.push("SystemDrive=C:".into());
    }
    let mut block: Vec<u16> = Vec::new();
    for entry in entries {
        block.extend(entry.encode_utf16());
        block.push(0);
    }
    block.push(0);
    block
}

pub struct SandboxedWindowsProcess {
    job: OwnedHandle,
    process: OwnedHandle,
    pub stdin: Option<std::fs::File>,
    pub stdout: Option<std::fs::File>,
    pub stderr: Option<std::fs::File>,
}

impl SandboxedWindowsProcess {
    pub fn spawn(
        program: &Path,
        args: &[String],
        read_paths: &[&Path],
        pipe_stdin: bool,
    ) -> Result<Self, WorkerError> {
        let sid = ensure_app_container_sid()?;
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
            return Err(WorkerError::Isolation(
                "UpdateProcThreadAttribute(SECURITY_CAPABILITIES) failed".into(),
            ));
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
            return Err(WorkerError::Isolation(
                "UpdateProcThreadAttribute(HANDLE_LIST) failed".into(),
            ));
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
        let env = minimal_env_block();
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
                ptr::null(),
                &si.StartupInfo,
                &mut pi,
            )
        };
        if created == 0 {
            let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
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
            unsafe { TerminateJobObject(job.raw(), 1) };
            return Err(WorkerError::Isolation(
                "AssignProcessToJobObject failed; refusing to run unbounded worker".into(),
            ));
        }

        let resumed = unsafe { ResumeThread(thread.raw()) };
        drop(thread);
        if resumed == u32::MAX {
            unsafe { TerminateJobObject(job.raw(), 1) };
            return Err(WorkerError::Isolation(
                "ResumeThread failed after Job Object assignment".into(),
            ));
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

impl Drop for SandboxedWindowsProcess {
    fn drop(&mut self) {
        // Closing the job handle terminates all processes in the job automatically.
    }
}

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
