use tokio::sync::mpsc;

pub enum AcquireResult {
    Primary {
        guard: SingleInstanceGuard,
        wakeup_rx: mpsc::Receiver<()>,
    },
    SecondaryNotified,
}

#[cfg(target_os = "windows")]
mod imp {
    use std::{
        ptr::{null, null_mut},
        thread::{self, JoinHandle},
        time::Duration,
    };

    use tokio::sync::mpsc;
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, WPARAM},
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::CreateMutexW,
        },
        UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow,
            DispatchMessageW, FindWindowW, GetMessageW, GetWindowLongPtrW,
            GetWindowThreadProcessId, PostMessageW, PostQuitMessage, RegisterClassW,
            SendMessageTimeoutW, SetWindowLongPtrW, TranslateMessage, GWLP_USERDATA, MSG,
            SMTO_ABORTIFHUNG, WM_CLOSE, WM_DESTROY, WM_USER, WNDCLASSW,
        },
    };

    use super::AcquireResult;

    const MUTEX_NAME: &str = "Local\\YtmLiteSingleInstanceMutex";
    const WINDOW_CLASS: &str = "YtmLiteSingleInstanceClass";
    const WINDOW_NAME: &str = "YtmLiteSingleInstanceWindow";
    const WM_SHOW_INSTANCE: u32 = WM_USER + 1;

    pub struct SingleInstanceGuard {
        mutex: isize,
        hwnd: isize,
        thread: Option<JoinHandle<()>>,
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if self.hwnd != 0 {
                unsafe {
                    PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
                }
            }
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
            if self.mutex != 0 {
                unsafe {
                    CloseHandle(self.mutex as HANDLE);
                }
                self.mutex = 0;
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn acquire() -> AcquireResult {
        acquire_with_names(MUTEX_NAME, WINDOW_CLASS, WINDOW_NAME)
    }

    pub(super) fn acquire_with_names(
        mutex_name: &str,
        class_name: &str,
        window_name: &str,
    ) -> AcquireResult {
        let mutex_w = to_wide(mutex_name);
        let (mutex_handle, already_exists) = unsafe {
            let handle = CreateMutexW(null(), 0, mutex_w.as_ptr());
            let err = GetLastError();
            (handle, err == ERROR_ALREADY_EXISTS)
        };

        if already_exists {
            if !mutex_handle.is_null() {
                unsafe {
                    CloseHandle(mutex_handle);
                }
            }
            notify_existing_instance(class_name, window_name);
            return AcquireResult::SecondaryNotified;
        }

        let (wakeup_tx, wakeup_rx) = mpsc::channel(8);
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Option<isize>>(1);
        let class_owned = class_name.to_owned();
        let window_owned = window_name.to_owned();

        let thread = thread::spawn(move || unsafe {
            run_listener_loop(&class_owned, &window_owned, wakeup_tx, ready_tx);
        });

        let hwnd = match ready_rx.recv() {
            Ok(Some(hwnd)) => hwnd,
            _ => 0,
        };

        AcquireResult::Primary {
            guard: SingleInstanceGuard {
                mutex: mutex_handle as isize,
                hwnd,
                thread: Some(thread),
            },
            wakeup_rx,
        }
    }

    fn notify_existing_instance(class_name: &str, window_name: &str) -> bool {
        let class_w = to_wide(class_name);
        let window_w = to_wide(window_name);

        for attempt in 0..30 {
            let hwnd = unsafe { FindWindowW(class_w.as_ptr(), window_w.as_ptr()) };
            if !hwnd.is_null() {
                unsafe {
                    let mut pid: u32 = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    if pid != 0 {
                        let _ = AllowSetForegroundWindow(pid);
                    }
                    let mut result: usize = 0;
                    let _ = SendMessageTimeoutW(
                        hwnd,
                        WM_SHOW_INSTANCE,
                        0,
                        0,
                        SMTO_ABORTIFHUNG,
                        1500,
                        &mut result,
                    );
                }
                return true;
            }
            if attempt + 1 < 30 {
                thread::sleep(Duration::from_millis(50));
            }
        }
        false
    }

    unsafe fn run_listener_loop(
        class_name: &str,
        window_name: &str,
        wakeup_tx: mpsc::Sender<()>,
        ready_tx: std::sync::mpsc::SyncSender<Option<isize>>,
    ) {
        let hinstance = GetModuleHandleW(null());
        let class_w = to_wide(class_name);
        let window_w = to_wide(window_name);

        let wc = WNDCLASSW {
            lpfnWndProc: Some(single_instance_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_w.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_w.as_ptr(),
            window_w.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinstance,
            null(),
        );
        if hwnd.is_null() {
            let _ = ready_tx.send(None);
            return;
        }

        let tx_ptr = Box::into_raw(Box::new(wakeup_tx));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, tx_ptr as isize);

        let _ = ready_tx.send(Some(hwnd as isize));

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe extern "system" fn single_instance_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let tx_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut mpsc::Sender<()>;

        match msg {
            WM_SHOW_INSTANCE => {
                if let Some(tx) = tx_ptr.as_ref() {
                    let _ = tx.try_send(());
                }
                1
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                if !tx_ptr.is_null() {
                    drop(Box::from_raw(tx_ptr));
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    #[cfg(test)]
    pub(super) fn test_acquire(
        mutex_name: &str,
        class_name: &str,
        window_name: &str,
    ) -> AcquireResult {
        acquire_with_names(mutex_name, class_name, window_name)
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use tokio::sync::mpsc;

    use super::AcquireResult;

    pub struct SingleInstanceGuard;

    pub fn acquire() -> AcquireResult {
        let (_tx, rx) = mpsc::channel(1);
        AcquireResult::Primary {
            guard: SingleInstanceGuard,
            wakeup_rx: rx,
        }
    }
}

pub use imp::{acquire, SingleInstanceGuard};

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn secondary_instance_notifies_primary_and_releases_on_drop() {
        let suffix = format!(
            "{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        );
        let mutex = format!("Local\\YtmLiteTestMutex_{suffix}");
        let class = format!("YtmLiteTestClass_{suffix}");
        let window = format!("YtmLiteTestWindow_{suffix}");

        let (guard, mut wakeup_rx) = match imp::test_acquire(&mutex, &class, &window) {
            AcquireResult::Primary { guard, wakeup_rx } => (guard, wakeup_rx),
            AcquireResult::SecondaryNotified => panic!("first acquisition must be primary"),
        };

        assert!(
            wakeup_rx.try_recv().is_err(),
            "no wakeup should be queued before second launch"
        );

        assert!(matches!(
            imp::test_acquire(&mutex, &class, &window),
            AcquireResult::SecondaryNotified
        ));

        assert!(
            wakeup_rx.try_recv().is_ok(),
            "primary instance should receive wakeup signal from secondary launch"
        );

        drop(guard);

        let third = imp::test_acquire(&mutex, &class, &window);
        assert!(
            matches!(third, AcquireResult::Primary { .. }),
            "after primary guard is dropped, a new primary acquisition should succeed"
        );
    }
}
