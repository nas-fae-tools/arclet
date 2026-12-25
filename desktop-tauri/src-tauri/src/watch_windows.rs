use std::{
    fs,
    io::Read,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{IO::*, Threading::*},
};

// 只探测短期可读性，不持有整个分析期。禁止共享写，能识别下载器仍打开的写句柄。
pub(crate) fn readable(path: &Path) -> bool {
    let Ok(mut file) = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
    else {
        return false;
    };
    file.read(&mut [0]).is_ok()
}

#[derive(Default)]
struct HandleState {
    handle: usize,
    closing: bool,
}

// 每根一个原生句柄和等待线程。句柄的取消/释放在同一锁下，避免取消已复用的句柄；
// OVERLAPPED 和 64 KiB 缓冲始终只归读取线程所有，退出先完成取消，再 join 和释放。
pub(crate) struct Listener {
    state: Arc<Mutex<HandleState>>,
    thread: Option<JoinHandle<()>>,
}
// 仅传入专用的只读线程，绝不取消共享线程池中其他任务的写入。
pub(crate) fn cancel_read<T>(thread: &JoinHandle<T>) {
    unsafe {
        CancelSynchronousIo(thread.as_raw_handle());
    }
}
impl Listener {
    pub(crate) fn start(
        path: &Path,
        stopping: &AtomicBool,
        notice: impl Fn(PathBuf, u32) + Send + 'static,
        overflow: impl Fn() + Send + 'static,
        failure: impl Fn(String) + Send + 'static,
    ) -> Result<Self, String> {
        let root = path.to_path_buf();
        let state = Arc::new(Mutex::new(HandleState::default()));
        let owner = state.clone();
        let (ready, initialized) = mpsc::sync_channel(1);
        let thread = thread::spawn(move || unsafe {
            if let Err(error) = crate::paths::without_links(&root) {
                let _ = ready.send(Err(error));
                return;
            }
            if !root.is_dir() || owner.lock().unwrap().closing {
                let _ = ready.send(Err("请选择实际监控文件夹。".into()));
                return;
            }
            let name: Vec<u16> = root.as_os_str().encode_wide().chain(Some(0)).collect();
            let handle = CreateFileW(
                name.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                let _ = ready.send(Err(std::io::Error::last_os_error().to_string()));
                return;
            }
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if event.is_null() {
                let error = std::io::Error::last_os_error().to_string();
                CloseHandle(handle);
                let _ = ready.send(Err(error));
                return;
            }
            owner.lock().unwrap().handle = handle as usize;
            let mut overlapped: OVERLAPPED = std::mem::zeroed();
            overlapped.hEvent = event;
            // u32 对齐满足 FILE_NOTIFY_INFORMATION；内核挂起写入时不访问该缓冲。
            let mut buffer = vec![0u32; 16 * 1024];
            let issue = |overlapped: &mut OVERLAPPED, buffer: &mut [u32]| -> Result<(), String> {
                let state = owner.lock().unwrap();
                if state.closing {
                    return Err("监听已停止".into());
                }
                ResetEvent(event);
                let ok = ReadDirectoryChangesW(
                    handle,
                    buffer.as_mut_ptr().cast(),
                    (buffer.len() * 4) as u32,
                    1,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_SIZE
                        | FILE_NOTIFY_CHANGE_LAST_WRITE,
                    std::ptr::null_mut(),
                    overlapped,
                    None,
                );
                if ok == 0 && GetLastError() != ERROR_IO_PENDING {
                    return Err(std::io::Error::last_os_error().to_string());
                }
                Ok(())
            };
            // 首次读取已提交才返回给控制线程，然后才能开始登记启动清单。
            let initial = issue(&mut overlapped, &mut buffer);
            let can_read = initial.is_ok();
            let _ = ready.send(initial);
            if can_read {
                loop {
                    let mut length = 0;
                    let ok = GetOverlappedResult(handle, &overlapped, &mut length, 1);
                    if owner.lock().unwrap().closing {
                        break;
                    }
                    let error = if ok == 0 { GetLastError() } else { 0 };
                    if error != 0 && error != ERROR_NOTIFY_ENUM_DIR {
                        failure(std::io::Error::from_raw_os_error(error as i32).to_string());
                        break;
                    }
                    if error == ERROR_NOTIFY_ENUM_DIR || length == 0 {
                        overflow();
                    } else {
                        let bytes =
                            std::slice::from_raw_parts(buffer.as_ptr().cast(), length as usize);
                        if !decode(bytes, &root, &notice) {
                            overflow();
                        }
                    }
                    if let Err(error) = issue(&mut overlapped, &mut buffer) {
                        if !owner.lock().unwrap().closing {
                            failure(error);
                        }
                        break;
                    }
                }
            }
            let mut state = owner.lock().unwrap();
            state.closing = true;
            state.handle = 0;
            CloseHandle(event);
            CloseHandle(handle);
        });
        let listener = Self {
            state,
            thread: Some(thread),
        };
        loop {
            match initialized.recv_timeout(Duration::from_millis(100)) {
                Ok(result) => return result.map(|()| listener),
                Err(mpsc::RecvTimeoutError::Timeout) if !stopping.load(Ordering::Acquire) => {
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err("正在退出，已取消目录监听。".into());
                }
                Err(_) => return Err("原生监控线程未能启动".into()),
            }
        }
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(thread) = &self.thread {
            cancel_read(thread);
        }
        {
            let mut state = self.state.lock().unwrap();
            state.closing = true;
            if state.handle != 0 {
                unsafe {
                    CancelIoEx(state.handle as HANDLE, std::ptr::null());
                }
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn decode(mut buffer: &[u8], root: &Path, notice: &impl Fn(PathBuf, u32)) -> bool {
    while buffer.len() >= 12 {
        let next = u32::from_le_bytes(buffer[..4].try_into().unwrap()) as usize;
        let action = u32::from_le_bytes(buffer[4..8].try_into().unwrap());
        let length = u32::from_le_bytes(buffer[8..12].try_into().unwrap()) as usize;
        if !length.is_multiple_of(2) || length > buffer.len() - 12 {
            return false;
        }
        let units: Vec<_> = buffer[12..12 + length]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|u| u16::from_le_bytes([u[0], u[1]]))
            .collect();
        let Ok(name) = String::from_utf16(&units) else {
            return false;
        };
        let relative = Path::new(&name);
        if name.is_empty()
            || relative
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return false;
        }
        // Windows 的递归通知没有深度参数，在进入合并队列前丢弃越界事件。
        if relative.components().count() <= crate::watch::MAX_DEPTH + 1 {
            notice(root.join(relative), action);
        }
        if next == 0 {
            return true;
        }
        if next < 12 + length || next > buffer.len() - 12 {
            return false;
        }
        buffer = &buffer[next..];
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_names_use_utf16_bytes_and_reject_bad_offsets() {
        let name: Vec<u16> = "子目录\\diag_中文.tgz".encode_utf16().collect();
        let mut bytes = Vec::from(0u32.to_le_bytes());
        bytes.extend(1u32.to_le_bytes());
        bytes.extend(((name.len() * 2) as u32).to_le_bytes());
        for unit in name {
            bytes.extend(unit.to_le_bytes());
        }
        let found = Mutex::new(Vec::new());
        assert!(decode(&bytes, Path::new("C:/test"), &|p, a| found
            .lock()
            .unwrap()
            .push((p, a))));
        assert_eq!(
            found.lock().unwrap()[0].0,
            Path::new("C:/test/子目录/diag_中文.tgz")
        );
        bytes[8] = 255;
        assert!(!decode(&bytes, Path::new("C:/test"), &|_, _| {}));
    }
}
