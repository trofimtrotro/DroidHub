use crate::core::{self, UiEvent};
use crate::log_line;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_PIPE_CONNECTED, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING,
    PIPE_ACCESS_INBOUND,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

const MUTEX_NAME: &str = "Local\\DroidLite.SingleInstance";
const PIPE_NAME: &str = "\\\\.\\pipe\\DroidLite.Apk";
const MAX_MESSAGE: usize = 64 * 1024;

pub enum Message {
    Apk(PathBuf),
    Launch(String),
    ShowHub,
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

pub struct SingleInstance {
    _handle: Handle,
}

pub enum Acquisition {
    Primary(SingleInstance),
    Secondary,
}

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain(Some(0)).collect()
}

fn last_error(operation: &str) -> String {
    unsafe { format!("{operation}: ошибка Windows {}", GetLastError()) }
}

pub fn acquire() -> Result<Acquisition, String> {
    unsafe {
        let name = wide(MUTEX_NAME);
        let handle = CreateMutexW(null(), 0, name.as_ptr());
        if handle.is_null() {
            return Err(last_error("CreateMutexW"));
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(handle);
            Ok(Acquisition::Secondary)
        } else {
            Ok(Acquisition::Primary(SingleInstance {
                _handle: Handle(handle),
            }))
        }
    }
}

pub fn spawn_server() {
    thread::spawn(|| loop {
        if let Err(error) = serve_one() {
            log_line!("Named pipe server: {error}");
            thread::sleep(Duration::from_millis(300));
        }
    });
}

fn serve_one() -> Result<(), String> {
    unsafe {
        let name = wide(PIPE_NAME);
        let pipe = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            1,
            4096,
            4096,
            0,
            null(),
        );
        if pipe == INVALID_HANDLE_VALUE {
            return Err(last_error("CreateNamedPipeW"));
        }
        let pipe = Handle(pipe);
        let connected = ConnectNamedPipe(pipe.0, null_mut());
        if connected == 0 && GetLastError() != ERROR_PIPE_CONNECTED {
            return Err(last_error("ConnectNamedPipe"));
        }
        if let Some(message) = read_message(pipe.0)? {
            match message {
                Message::Apk(path) => core::global().notify(UiEvent::ApkPath(path)),
                Message::Launch(package) => core::global().notify(UiEvent::LaunchPackage(package)),
                Message::ShowHub => core::global().notify(UiEvent::ShowHub),
            }
        }
        DisconnectNamedPipe(pipe.0);
        Ok(())
    }
}

fn read_exact(handle: HANDLE, buffer: &mut [u8]) -> Result<bool, String> {
    let mut offset = 0usize;
    while offset < buffer.len() {
        unsafe {
            let mut read = 0u32;
            let ok = ReadFile(
                handle,
                buffer[offset..].as_mut_ptr(),
                (buffer.len() - offset) as u32,
                &mut read,
                null_mut(),
            );
            if ok == 0 || read == 0 {
                return Ok(false);
            }
            offset += read as usize;
        }
    }
    Ok(true)
}

fn read_message(handle: HANDLE) -> Result<Option<Message>, String> {
    let mut length = [0u8; 4];
    if !read_exact(handle, &mut length)? {
        return Ok(None);
    }
    let length = u32::from_le_bytes(length) as usize;
    if length < 1 || length > MAX_MESSAGE {
        return Err("Некорректная длина сообщения DroidLite".into());
    }
    let mut bytes = vec![0u8; length];
    if !read_exact(handle, &mut bytes)? {
        return Ok(None);
    }
    let kind = bytes[0];
    let payload = &bytes[1..];
    if !payload.len().is_multiple_of(2) {
        return Err("Некорректная длина сообщения DroidLite".into());
    }
    let units: Vec<u16> = payload
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    match kind {
        1 => Ok(Some(Message::Apk(PathBuf::from(OsString::from_wide(&units))))),
        2 => Ok(Some(Message::Launch(String::from_utf16_lossy(&units)))),
        3 => Ok(Some(Message::ShowHub)),
        _ => Err(format!("Неизвестный тип сообщения DroidLite: {kind}")),
    }
}

fn write_all(handle: HANDLE, mut bytes: &[u8]) -> Result<(), String> {
    while !bytes.is_empty() {
        unsafe {
            let mut written = 0u32;
            if WriteFile(
                handle,
                bytes.as_ptr(),
                bytes.len() as u32,
                &mut written,
                null_mut(),
            ) == 0
            {
                return Err(last_error("WriteFile(pipe)"));
            }
            bytes = &bytes[written as usize..];
        }
    }
    Ok(())
}

pub fn send_to_primary(message: Message) -> Result<(), String> {
    let (kind, units) = match message {
        Message::Apk(path) => (1u8, path.as_os_str().encode_wide().collect::<Vec<u16>>()),
        Message::Launch(package) => (2u8, OsStr::new(&package).encode_wide().collect::<Vec<u16>>()),
        Message::ShowHub => (3u8, Vec::new()),
    };
    let length = units
        .len()
        .checked_mul(2)
        .and_then(|value| value.checked_add(1))
        .ok_or("Слишком длинное сообщение DroidLite")?;
    if length > MAX_MESSAGE {
        return Err("Путь APK слишком длинный".into());
    }
    let name = wide(PIPE_NAME);
    let deadline = Instant::now() + Duration::from_secs(5);
    let handle = loop {
        unsafe {
            let handle = CreateFileW(
                name.as_ptr(),
                GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            );
            if handle != INVALID_HANDLE_VALUE {
                break Handle(handle);
            }
        }
        if Instant::now() >= deadline {
            return Err(last_error("Подключение к первому экземпляру DroidLite"));
        }
        unsafe {
            WaitNamedPipeW(name.as_ptr(), 250);
        }
        thread::sleep(Duration::from_millis(50));
    };
    write_all(handle.0, &(length as u32).to_le_bytes())?;
    write_all(handle.0, &[kind])?;
    if !units.is_empty() {
        let bytes = unsafe {
            std::slice::from_raw_parts(units.as_ptr() as *const u8, units.len() * 2)
        };
        write_all(handle.0, bytes)?;
    }
    unsafe {
        FlushFileBuffers(handle.0);
    }
    Ok(())
}
