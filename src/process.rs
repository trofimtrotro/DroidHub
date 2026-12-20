use crate::log_line;
use std::collections::BTreeMap;
use std::ffi::{c_void, OsStr, OsString};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::mpsc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, DuplicateHandle, GetLastError, SetHandleInformation, DUPLICATE_SAME_ACCESS,
    ERROR_BROKEN_PIPE, GENERIC_READ, GENERIC_WRITE, HANDLE, HANDLE_FLAG_INHERIT,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_ALWAYS,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JobObjectExtendedLimitInformation,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOEXW,
};

pub struct OwnedHandle(HANDLE);

unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    fn new(raw: HANDLE) -> Result<Self, String> {
        if raw.is_null() || raw == INVALID_HANDLE_VALUE {
            Err(last_error("CreateHandle"))
        } else {
            Ok(Self(raw))
        }
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

pub struct Job {
    handle: OwnedHandle,
}

impl Job {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let raw = CreateJobObjectW(null(), null());
            let handle = OwnedHandle::new(raw).map_err(|e| format!("CreateJobObjectW: {e}"))?;
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                handle.raw(),
                JobObjectExtendedLimitInformation,
                &limits as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) == 0
            {
                return Err(format!("SetInformationJobObject: {}", last_error("job limits")));
            }
            Ok(Self { handle })
        }
    }

    pub fn terminate(&self) -> Result<(), String> {
        unsafe {
            if TerminateJobObject(self.handle.raw(), 1) == 0 {
                Err(last_error("TerminateJobObject"))
            } else {
                Ok(())
            }
        }
    }
}

pub struct Process {
    handle: OwnedHandle,
    pub pid: u32,
}

impl Process {
    pub fn try_clone(&self) -> Result<Self, String> {
        unsafe {
            let mut raw = null_mut();
            if DuplicateHandle(
                GetCurrentProcess(),
                self.handle.raw(),
                GetCurrentProcess(),
                &mut raw,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) == 0
            {
                return Err(last_error("DuplicateHandle"));
            }
            Ok(Self {
                handle: OwnedHandle::new(raw)?,
                pid: self.pid,
            })
        }
    }

    pub fn is_finished(&self) -> Result<bool, String> {
        unsafe {
            match WaitForSingleObject(self.handle.raw(), 0) {
                WAIT_OBJECT_0 => Ok(true),
                WAIT_TIMEOUT => Ok(false),
                _ => Err(last_error("WaitForSingleObject")),
            }
        }
    }

    pub fn wait(&self, timeout: Duration) -> Result<bool, String> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.is_finished()? {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn wait_forever(&self) -> Result<(), String> {
        unsafe {
            if WaitForSingleObject(self.handle.raw(), INFINITE) == WAIT_OBJECT_0 {
                Ok(())
            } else {
                Err(last_error("WaitForSingleObject(INFINITE)"))
            }
        }
    }

    pub fn terminate(&self) {
        unsafe {
            TerminateProcess(self.handle.raw(), 1);
        }
    }

    pub fn exit_code(&self) -> Result<u32, String> {
        unsafe {
            let mut code = 0;
            if GetExitCodeProcess(self.handle.raw(), &mut code) == 0 {
                Err(last_error("GetExitCodeProcess"))
            } else {
                Ok(code)
            }
        }
    }
}

pub enum StdioMode {
    Capture,
    Files { stdout: PathBuf, stderr: PathBuf },
}

pub struct Spawned {
    pub process: Process,
    pub stdout: Option<OwnedHandle>,
    pub stderr: Option<OwnedHandle>,
}

pub struct Output {
    pub code: u32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
    pub cancelled: bool,
}

impl Output {
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim().to_string()
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).trim().to_string()
    }
}

struct ChildStdio {
    input: OwnedHandle,
    output: OwnedHandle,
    error: OwnedHandle,
    parent_output: Option<OwnedHandle>,
    parent_error: Option<OwnedHandle>,
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

fn last_error(operation: &str) -> String {
    unsafe { format!("{operation}: ошибка Windows {}", GetLastError()) }
}

fn security_attributes() -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    }
}

fn open_file(path: &Path, access: u32, inherit: bool) -> Result<OwnedHandle, String> {
    let path_wide = wide(path.as_os_str());
    let mut sa = security_attributes();
    let handle = unsafe {
        CreateFileW(
            path_wide.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            if inherit { &mut sa } else { null() },
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    OwnedHandle::new(handle).map_err(|_| last_error(&format!("CreateFileW {}", path.display())))
}

fn create_log(path: &Path) -> Result<OwnedHandle, String> {
    let path_wide = wide(path.as_os_str());
    let mut sa = security_attributes();
    let handle = unsafe {
        CreateFileW(
            path_wide.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            &mut sa,
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    OwnedHandle::new(handle).map_err(|_| last_error(&format!("CreateFileW {}", path.display())))
}

fn create_capture_pipe() -> Result<(OwnedHandle, OwnedHandle), String> {
    unsafe {
        let mut read = null_mut();
        let mut write = null_mut();
        let mut sa = security_attributes();
        if CreatePipe(&mut read, &mut write, &mut sa, 0) == 0 {
            return Err(last_error("CreatePipe"));
        }
        let read = OwnedHandle::new(read)?;
        let write = OwnedHandle::new(write)?;
        if SetHandleInformation(read.raw(), HANDLE_FLAG_INHERIT, 0) == 0 {
            return Err(last_error("SetHandleInformation"));
        }
        Ok((read, write))
    }
}

fn prepare_stdio(mode: &StdioMode) -> Result<ChildStdio, String> {
    match mode {
        StdioMode::Capture => {
            let (out_read, out_write) = create_capture_pipe()?;
            let (err_read, err_write) = create_capture_pipe()?;
            Ok(ChildStdio {
                input: open_file(Path::new("NUL"), GENERIC_READ, true)?,
                output: out_write,
                error: err_write,
                parent_output: Some(out_read),
                parent_error: Some(err_read),
            })
        }
        StdioMode::Files { stdout, stderr } => Ok(ChildStdio {
            input: open_file(Path::new("NUL"), GENERIC_READ, true)?,
            output: create_log(stdout)?,
            error: create_log(stderr)?,
            parent_output: None,
            parent_error: None,
        }),
    }
}

fn environment_block(overrides: &[(OsString, OsString)]) -> Vec<u16> {
    let mut values: BTreeMap<String, (OsString, OsString)> = BTreeMap::new();
    for (key, value) in std::env::vars_os() {
        values.insert(key.to_string_lossy().to_uppercase(), (key, value));
    }
    for (key, value) in overrides {
        values.insert(key.to_string_lossy().to_uppercase(), (key.clone(), value.clone()));
    }
    let mut result = Vec::new();
    for (_, (key, value)) in values {
        result.extend(key.encode_wide());
        result.push('=' as u16);
        result.extend(value.encode_wide());
        result.push(0);
    }
    result.push(0);
    result
}

fn quote_argument(value: &OsStr) -> OsString {
    let units: Vec<u16> = value.encode_wide().collect();
    if !units.is_empty()
        && !units
            .iter()
            .any(|c| *c == ' ' as u16 || *c == '\t' as u16 || *c == '"' as u16)
    {
        return value.to_os_string();
    }
    let mut result = vec!['"' as u16];
    let mut backslashes = 0usize;
    for unit in units {
        if unit == '\\' as u16 {
            backslashes += 1;
        } else if unit == '"' as u16 {
            result.extend(std::iter::repeat_n('\\' as u16, backslashes * 2 + 1));
            result.push(unit);
            backslashes = 0;
        } else {
            result.extend(std::iter::repeat_n('\\' as u16, backslashes));
            backslashes = 0;
            result.push(unit);
        }
    }
    result.extend(std::iter::repeat_n('\\' as u16, backslashes * 2));
    result.push('"' as u16);
    use std::os::windows::ffi::OsStringExt;
    OsString::from_wide(&result)
}

fn command_line(program: &Path, args: &[OsString]) -> Vec<u16> {
    let mut line = quote_argument(program.as_os_str());
    for arg in args {
        line.push(" ");
        line.push(quote_argument(arg));
    }
    wide(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_arguments_are_quoted() {
        assert_eq!(quote_argument(OsStr::new("plain")), OsString::from("plain"));
        assert_eq!(quote_argument(OsStr::new("two words")), OsString::from("\"two words\""));
        assert_eq!(quote_argument(OsStr::new("")), OsString::from("\"\""));
        assert_eq!(quote_argument(OsStr::new("a\"b")), OsString::from("\"a\\\"b\""));
    }
}

pub fn spawn(
    job: &Job,
    program: &Path,
    args: &[OsString],
    current_dir: &Path,
    environment: &[(OsString, OsString)],
    stdio: StdioMode,
) -> Result<Spawned, String> {
    spawn_extended(
        job,
        program,
        args,
        current_dir,
        environment,
        stdio,
        &[],
    )
}

struct AttributeList {
    _buffer: Vec<u8>,
    pointer: LPPROC_THREAD_ATTRIBUTE_LIST,
}

impl AttributeList {
    fn new(handles: &[HANDLE]) -> Result<Self, String> {
        unsafe {
            let mut size = 0usize;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            if size == 0 {
                return Err(last_error("InitializeProcThreadAttributeList(size)"));
            }
            let mut buffer = vec![0u8; size];
            let pointer = buffer.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            if InitializeProcThreadAttributeList(pointer, 1, 0, &mut size) == 0 {
                return Err(last_error("InitializeProcThreadAttributeList"));
            }
            if UpdateProcThreadAttribute(
                pointer,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr() as *const c_void,
                size_of::<HANDLE>() * handles.len(),
                null_mut(),
                null(),
            ) == 0
            {
                DeleteProcThreadAttributeList(pointer);
                return Err(last_error("UpdateProcThreadAttribute(HANDLE_LIST)"));
            }
            Ok(Self {
                _buffer: buffer,
                pointer,
            })
        }
    }
}

impl Drop for AttributeList {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.pointer);
        }
    }
}

pub fn spawn_extended(
    job: &Job,
    program: &Path,
    args: &[OsString],
    current_dir: &Path,
    environment: &[(OsString, OsString)],
    stdio: StdioMode,
    extra_inheritable: &[HANDLE],
) -> Result<Spawned, String> {
    let application = wide(program.as_os_str());
    let directory = wide(current_dir.as_os_str());
    let mut command = command_line(program, args);
    let environment = environment_block(environment);
    let child_stdio = prepare_stdio(&stdio)?;
    let mut inherited = vec![
        child_stdio.input.raw(),
        child_stdio.output.raw(),
        child_stdio.error.raw(),
    ];
    inherited.extend_from_slice(extra_inheritable);
    let attributes = AttributeList::new(&inherited)?;
    unsafe {
        let mut si: STARTUPINFOEXW = zeroed();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdInput = child_stdio.input.raw();
        si.StartupInfo.hStdOutput = child_stdio.output.raw();
        si.StartupInfo.hStdError = child_stdio.error.raw();
        si.lpAttributeList = attributes.pointer;
        let mut pi: PROCESS_INFORMATION = zeroed();
        let created = CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            CREATE_SUSPENDED
                | CREATE_NO_WINDOW
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_ptr() as *const c_void,
            directory.as_ptr(),
            &si.StartupInfo,
            &mut pi,
        );
        if created == 0 {
            return Err(last_error(&format!("CreateProcessW {}", program.display())));
        }
        drop(child_stdio.input);
        drop(child_stdio.output);
        drop(child_stdio.error);
        let process_handle = OwnedHandle::new(pi.hProcess)?;
        let thread_handle = OwnedHandle::new(pi.hThread)?;
        if AssignProcessToJobObject(job.handle.raw(), process_handle.raw()) == 0 {
            TerminateProcess(process_handle.raw(), 1);
            return Err(last_error("AssignProcessToJobObject"));
        }
        if ResumeThread(thread_handle.raw()) == u32::MAX {
            TerminateProcess(process_handle.raw(), 1);
            return Err(last_error("ResumeThread"));
        }
        Ok(Spawned {
            process: Process {
                handle: process_handle,
                pid: pi.dwProcessId,
            },
            stdout: child_stdio.parent_output,
            stderr: child_stdio.parent_error,
        })
    }
}

pub fn spawn_adb_server(
    job: &Job,
    program: &Path,
    port: u16,
    current_dir: &Path,
    environment: &[(OsString, OsString)],
    logs: &Path,
) -> Result<Process, String> {
    let (ack_read, ack_write) = create_capture_pipe()?;
    let reply_fd = (ack_write.raw() as usize).to_string();
    let args = strings(&[
        "-L",
        &format!("tcp:{port}"),
        "fork-server",
        "server",
        "--reply-fd",
        &reply_fd,
    ]);
    let spawned = spawn_extended(
        job,
        program,
        &args,
        current_dir,
        environment,
        StdioMode::Files {
            stdout: logs.join("adb-server.stdout.log"),
            stderr: logs.join("adb-server.stderr.log"),
        },
        &[ack_write.raw()],
    )?;
    drop(ack_write);
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let _ = sender.send(read_pipe(ack_read));
    });
    match receiver.recv_timeout(Duration::from_secs(10)) {
        Ok(bytes) if String::from_utf8_lossy(&bytes).trim() == "OK" => Ok(spawned.process),
        Ok(bytes) => {
            spawned.process.terminate();
            Err(format!(
                "adb fork-server вернул неверный ответ: {:?}. Проверьте {}",
                String::from_utf8_lossy(&bytes),
                logs.join("adb-server.stderr.log").display()
            ))
        }
        Err(error) => {
            spawned.process.terminate();
            Err(format!("adb fork-server не сообщил готовность за 10 с: {error}"))
        }
    }
}

fn strings(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

fn read_pipe(handle: OwnedHandle) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        unsafe {
            let mut read = 0u32;
            let ok = ReadFile(
                handle.raw(),
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut read,
                null_mut(),
            );
            if ok == 0 {
                if GetLastError() != ERROR_BROKEN_PIPE {
                    log_line!("ReadFile: ошибка Windows {}", GetLastError());
                }
                break;
            }
            if read == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..read as usize]);
        }
    }
    bytes
}

pub fn run_capture_cancellable(
    job: &Job,
    program: &Path,
    args: &[OsString],
    current_dir: &Path,
    environment: &[(OsString, OsString)],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<Output, String> {
    let spawned = spawn(
        job,
        program,
        args,
        current_dir,
        environment,
        StdioMode::Capture,
    )?;
    let stdout_thread = spawned.stdout.map(|handle| thread::spawn(move || read_pipe(handle)));
    let stderr_thread = spawned.stderr.map(|handle| thread::spawn(move || read_pipe(handle)));
    let deadline = Instant::now() + timeout;
    let mut finished = false;
    let mut cancelled = false;
    loop {
        if spawned.process.is_finished()? {
            finished = true;
            break;
        }
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            cancelled = true;
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let timed_out = !finished && !cancelled;
    if timed_out || cancelled {
        spawned.process.terminate();
        spawned.process.wait(Duration::from_secs(2))?;
    }
    let code = spawned.process.exit_code()?;
    let stdout = stdout_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    let stderr = stderr_thread
        .and_then(|thread| thread.join().ok())
        .unwrap_or_default();
    Ok(Output {
        code,
        stdout,
        stderr,
        timed_out,
        cancelled,
    })
}
