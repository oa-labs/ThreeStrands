//! Windows single-instance guard using a named mutex + hidden message window
//! with `WM_COPYDATA`. Window/mutex names and payload formats match
//! `tauri-plugin-single-instance` 2.5 (MIT/Apache-2.0) so a second launch
//! forwards to a running copy of an older build (and vice versa).

use std::{
    ffi::c_void,
    os::windows::ffi::OsStrExt,
    sync::atomic::{AtomicIsize, Ordering},
    time::{Duration, Instant},
};

use tauri::{AppHandle, Manager, RunEvent, Runtime};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{
            CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HINSTANCE, HWND, LPARAM,
            LRESULT, WPARAM,
        },
        System::{
            DataExchange::COPYDATASTRUCT,
            LibraryLoader::GetModuleHandleW,
            Threading::{CreateMutexW, ReleaseMutex},
        },
        UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW,
            GetWindowLongPtrW, GetWindowThreadProcessId, RegisterClassExW, SendMessageTimeoutW,
            SetWindowLongPtrW, CREATESTRUCTW, GWLP_USERDATA, SMTO_NORMAL, WM_COPYDATA, WM_CREATE,
            WM_NCDESTROY, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            WS_EX_TRANSPARENT, WS_OVERLAPPED,
        },
    },
};

// Upstream wire constants: 1542 is legacy `|` joined, 1543 is NUL separated.
const WMCOPYDATA_SINGLE_INSTANCE_DATA: usize = 1542;
const WMCOPYDATA_SINGLE_INSTANCE_DATA_NUL: usize = 1543;
const FORWARD_TIMEOUT_MS: u32 = 10_000;
const MAX_COPYDATA_BYTES: usize = 1024 * 1024;

struct WindowsHandles {
    mutex: AtomicIsize,
    window: AtomicIsize,
}

impl WindowsHandles {
    fn destroy(&self) {
        let hwnd = self.window.swap(0, Ordering::SeqCst);
        if hwnd != 0 {
            // Runs on the event-loop thread during RunEvent::Exit, so DestroyWindow
            // synchronously delivers WM_NCDESTROY and frees UserData exactly once.
            unsafe {
                let _ = DestroyWindow(HWND(hwnd as *mut c_void));
            }
        }
        let mutex = self.mutex.swap(0, Ordering::SeqCst);
        if mutex != 0 {
            let handle = HANDLE(mutex as *mut c_void);
            unsafe {
                let _ = ReleaseMutex(handle);
                let _ = CloseHandle(handle);
            }
        }
    }
}

struct UserData<R: Runtime> {
    app: AppHandle<R>,
    callback: Box<dyn Fn(&AppHandle<R>, Vec<String>, String) + Send + Sync>,
}

pub(super) fn init_windows<R, F>(callback: F) -> tauri::plugin::TauriPlugin<R>
where
    R: Runtime,
    F: Fn(&AppHandle<R>, Vec<String>, String) + Send + Sync + 'static,
{
    tauri::plugin::Builder::new("single-instance")
        .setup(move |app, _api| {
            let id = app.config().identifier.clone();
            let class_name = wide(&format!("{id}-sic"));
            let window_name = wide(&format!("{id}-siw"));
            let mutex_name = wide(&format!("{id}-sim"));

            let hmutex = match unsafe { CreateMutexW(None, true, PCWSTR(mutex_name.as_ptr())) } {
                Ok(hmutex) => hmutex,
                Err(error) => {
                    log::warn!("single-instance: could not create mutex ({error}), launching normally");
                    return Ok(());
                }
            };
            let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;

            if already_exists {
                let mut target = None;
                // A rapid double-launch can see the mutex before the first
                // instance has created its window; give it a brief moment.
                let deadline = Instant::now() + Duration::from_secs(2);
                loop {
                    if let Ok(hwnd) =
                        unsafe { FindWindowW(PCWSTR(class_name.as_ptr()), PCWSTR(window_name.as_ptr())) }
                    {
                        target = Some(hwnd);
                        break;
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                if let Some(hwnd) = target {
                    let mut pid = 0u32;
                    unsafe {
                        GetWindowThreadProcessId(hwnd, Some(&mut pid));
                    }
                    // Windows lets the second process bring the first copy's
                    // window to the front, but not the first copy itself.
                    if pid != 0 {
                        let _ = unsafe { AllowSetForegroundWindow(pid) };
                    }
                    let cwd = std::env::current_dir()
                        .map(|path| path.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let mut fields = vec![cwd];
                    fields.extend(
                        std::env::args_os().map(|arg| arg.to_string_lossy().into_owned()),
                    );
                    let data = fields.join("\0").into_bytes();
                    if !data.is_empty() && data.len() <= MAX_COPYDATA_BYTES {
                        let cds = COPYDATASTRUCT {
                            dwData: WMCOPYDATA_SINGLE_INSTANCE_DATA_NUL,
                            cbData: data.len() as u32,
                            lpData: data.as_ptr() as *mut c_void,
                        };
                        let sent = unsafe {
                            SendMessageTimeoutW(
                                hwnd,
                                WM_COPYDATA,
                                WPARAM(0),
                                LPARAM(&cds as *const COPYDATASTRUCT as isize),
                                SMTO_NORMAL,
                                FORWARD_TIMEOUT_MS,
                                None,
                            )
                        };
                        if sent.0 == 0 {
                            log::warn!(
                                "single-instance: could not forward arguments to the running instance within {FORWARD_TIMEOUT_MS}ms"
                            );
                        }
                    }
                    app.cleanup_before_exit();
                    std::process::exit(0);
                }
                // Mutex holder never created its window: do not hang forever.
                log::warn!("single-instance: mutex holder has no window, launching normally");
                unsafe {
                    let _ = CloseHandle(hmutex);
                }
                return Ok(());
            }

            let userdata = Box::into_raw(Box::new(UserData {
                app: app.clone(),
                callback: Box::new(callback),
            }));
            let hwnd = match unsafe {
                create_event_target_window::<R>(&class_name, &window_name, userdata as *mut c_void)
            } {
                Ok(hwnd) => hwnd,
                Err(error) => {
                    log::warn!("single-instance: could not create listener window ({error}), launching normally");
                    unsafe {
                        let _ = CloseHandle(hmutex);
                    }
                    return Ok(());
                }
            };
            app.manage(WindowsHandles {
                mutex: AtomicIsize::new(hmutex.0 as isize),
                window: AtomicIsize::new(hwnd.0 as isize),
            });
            Ok(())
        })
        .on_event(|app, event| {
            if let RunEvent::Exit = event {
                if let Some(handles) = app.try_state::<WindowsHandles>() {
                    handles.destroy();
                }
            }
        })
        .build()
}

unsafe fn create_event_target_window<R: Runtime>(
    class_name: &[u16],
    window_name: &[u16],
    userdata: *mut c_void,
) -> windows::core::Result<HWND> {
    let hinstance = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map(|module| HINSTANCE(module.0))
        .unwrap_or_default();
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(single_instance_window_proc::<R>),
        hInstance: hinstance,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe {
        RegisterClassExW(&class);
    }
    // Hidden window: receives WM_COPYDATA via the app's message loop, never
    // appears on screen or in the taskbar.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(window_name.as_ptr()),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance),
            Some(userdata as *const c_void),
        )
    };
    hwnd
}

unsafe extern "system" fn single_instance_window_proc<R: Runtime>(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            if lparam.0 != 0 {
                let create_struct = unsafe { &*(lparam.0 as *const CREATESTRUCTW) };
                if !create_struct.lpCreateParams.is_null() {
                    unsafe {
                        SetWindowLongPtrW(
                            hwnd,
                            GWLP_USERDATA,
                            create_struct.lpCreateParams as *mut c_void as isize,
                        );
                    }
                }
            }
            LRESULT(0)
        }
        WM_COPYDATA => {
            if lparam.0 == 0 {
                return LRESULT(0);
            }
            let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
            let size = cds.cbData as usize;
            if size > MAX_COPYDATA_BYTES || (size > 0 && cds.lpData.is_null()) {
                return LRESULT(1);
            }
            let bytes: &[u8] = if size == 0 {
                &[]
            } else {
                unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, size) }
            };
            let Some((cwd, args)) = decode_copydata(bytes, cds.dwData) else {
                return LRESULT(1);
            };

            let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            if raw == 0 {
                return LRESULT(1);
            }
            let userdata = unsafe { &*(raw as *const UserData<R>) };
            (userdata.callback)(&userdata.app, args, cwd);
            LRESULT(1)
        }
        WM_NCDESTROY => {
            let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
            if raw != 0 {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(raw as *mut UserData<R>));
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Decodes `WM_COPYDATA` payloads in the `tauri-plugin-single-instance` 2.5
/// wire formats (NUL-separated `1543` or legacy `|` separated `1542`).
/// Returns `None` for unknown message identifiers or oversized input.
fn decode_copydata(bytes: &[u8], dw_data: usize) -> Option<(String, Vec<String>)> {
    if bytes.len() > MAX_COPYDATA_BYTES {
        return None;
    }
    let (separator, strip_at_nul) = if dw_data == WMCOPYDATA_SINGLE_INSTANCE_DATA_NUL {
        ('\0', false)
    } else if dw_data == WMCOPYDATA_SINGLE_INSTANCE_DATA {
        ('|', true)
    } else {
        return None;
    };
    let bytes = if strip_at_nul {
        bytes.split(|b| *b == 0).next().unwrap_or_default()
    } else {
        bytes
    };
    let data = String::from_utf8_lossy(bytes);
    let mut parts = data.split(separator);
    let cwd = parts.next().unwrap_or_default().to_string();
    let args: Vec<String> = parts.map(str::to_owned).collect();
    Some((cwd, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_nul_separated_payload_without_dropping_trailing_empty_arg() {
        let (cwd, args) = decode_copydata(b"C:\\work\0threestrands\0invite.ics\0", 1543).unwrap();
        assert_eq!(cwd, "C:\\work");
        assert_eq!(args, vec!["threestrands", "invite.ics", ""]);
    }

    #[test]
    fn decodes_legacy_pipe_payload_and_stops_at_nul_terminator() {
        let (cwd, args) =
            decode_copydata(b"/home/u|threestrands|a|b\0ignored".as_slice(), 1542).unwrap();
        assert_eq!(cwd, "/home/u");
        assert_eq!(args, vec!["threestrands", "a", "b"]);
        assert_eq!(
            decode_copydata(b"/home/u|a|b", 1542).unwrap().1,
            vec!["a", "b"]
        );
    }

    #[test]
    fn refuses_unknown_dw_data_and_oversized_payloads() {
        assert!(decode_copydata(b"cwd\0arg", 9999).is_none());
        assert!(decode_copydata(&vec![0u8; MAX_COPYDATA_BYTES + 1], 1543).is_none());
        // Invalid UTF-8 is replaced lossily rather than panicking.
        assert!(decode_copydata(b"/c\0\xff", 1543).is_some());
    }
}
