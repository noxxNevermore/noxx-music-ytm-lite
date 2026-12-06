#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Restore,
    TogglePause,
    NextTrack,
    Exit,
}

#[cfg(target_os = "windows")]
mod imp {
    use std::{
        ffi::c_void,
        ptr::{null, null_mut},
        sync::{Arc, Mutex},
        thread::{self, JoinHandle},
    };

    use image::imageops::FilterType;
    use tokio::sync::mpsc;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos,
                GetMessageW, GetWindowLongPtrW, PostMessageW, PostQuitMessage, RegisterClassW,
                SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenu, TranslateMessage,
                GWLP_USERDATA, HICON, MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN,
                TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_CLOSE, WM_DESTROY,
                WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_USER, WNDCLASSW,
            },
        },
    };

    use super::TrayEvent;

    const WM_TRAYICON: u32 = WM_USER + 1;
    const WM_UPDATE_TIP: u32 = WM_USER + 2;
    const TRAY_ICON_ID: u32 = 1;

    const CMD_RESTORE: u32 = 1001;
    const CMD_TOGGLE_PAUSE: u32 = 1002;
    const CMD_NEXT: u32 = 1003;
    const CMD_EXIT: u32 = 1004;

    const TRAY_ICON_PNG: &[u8] = include_bytes!("../No Internet Connectionmin.png");

    struct TrayWindowState {
        tx: mpsc::Sender<TrayEvent>,
        hicon: HICON,
        tooltip: Arc<Mutex<String>>,
    }

    pub struct SystemTray {
        hwnd: isize,
        tooltip: Arc<Mutex<String>>,
        thread: Option<JoinHandle<()>>,
    }

    impl SystemTray {
        pub fn new(event_tx: mpsc::Sender<TrayEvent>) -> Option<Self> {
            let tooltip = Arc::new(Mutex::new(String::from("noxx music")));
            let tooltip_thread = Arc::clone(&tooltip);
            let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Option<isize>>(1);

            let thread = thread::spawn(move || unsafe {
                run_tray_loop(event_tx, tooltip_thread, ready_tx);
            });

            match ready_rx.recv() {
                Ok(Some(hwnd)) => Some(Self {
                    hwnd,
                    tooltip,
                    thread: Some(thread),
                }),
                _ => {
                    let _ = thread.join();
                    None
                }
            }
        }

        pub fn set_tooltip(&self, text: &str) {
            if let Ok(mut guard) = self.tooltip.lock() {
                *guard = text.to_owned();
            }
            if self.hwnd != 0 {
                unsafe {
                    PostMessageW(self.hwnd as HWND, WM_UPDATE_TIP, 0, 0);
                }
            }
        }
    }

    impl Drop for SystemTray {
        fn drop(&mut self) {
            if self.hwnd != 0 {
                unsafe {
                    PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
                }
            }
            if let Some(handle) = self.thread.take() {
                let _ = handle.join();
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_tip(dst: &mut [u16; 128], text: &str) {
        dst.fill(0);
        for (slot, ch) in dst.iter_mut().take(127).zip(text.encode_utf16()) {
            *slot = ch;
        }
    }

    unsafe fn create_tray_icon(hinstance: *mut c_void) -> HICON {
        const SIZE: u32 = 32;
        if let Ok(img) = image::load_from_memory(TRAY_ICON_PNG) {
            let mut bgra = img
                .resize_exact(SIZE, SIZE, FilterType::Triangle)
                .to_rgba8()
                .into_raw();
            for px in bgra.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            let and_mask = vec![0u8; ((SIZE * SIZE) / 8) as usize];
            let icon = CreateIcon(
                hinstance,
                SIZE as i32,
                SIZE as i32,
                1,
                32,
                and_mask.as_ptr(),
                bgra.as_ptr(),
            );
            if !icon.is_null() {
                return icon;
            }
        }

        let size_i = SIZE as i32;
        let mut xor_bgra = vec![0u8; (SIZE * SIZE * 4) as usize];
        let and_mask = vec![0u8; ((SIZE * SIZE) / 8) as usize];

        let cx = 15.5_f32;
        let cy = 15.5_f32;
        let r_outer = 14.5_f32;

        for y in 0..size_i {
            for x in 0..size_i {
                let fx = x as f32;
                let fy = y as f32;
                let dist = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                let idx = ((y * size_i + x) * 4) as usize;

                if dist <= r_outer {
                    let in_play = (11.5..=22.5).contains(&fx)
                        && (fy - cy).abs() <= ((22.5 - fx) * 0.62);

                    let alpha = ((r_outer - dist).clamp(0.0, 1.0) * 255.0) as u8;
                    if in_play {
                        xor_bgra[idx] = 255;
                        xor_bgra[idx + 1] = 255;
                        xor_bgra[idx + 2] = 255;
                        xor_bgra[idx + 3] = alpha;
                    } else {
                        xor_bgra[idx] = 28;
                        xor_bgra[idx + 1] = 24;
                        xor_bgra[idx + 2] = 225;
                        xor_bgra[idx + 3] = alpha;
                    }
                }
            }
        }

        CreateIcon(
            hinstance,
            size_i,
            size_i,
            1,
            32,
            and_mask.as_ptr(),
            xor_bgra.as_ptr(),
        )
    }

    unsafe fn run_tray_loop(
        tx: mpsc::Sender<TrayEvent>,
        tooltip: Arc<Mutex<String>>,
        ready_tx: std::sync::mpsc::SyncSender<Option<isize>>,
    ) {
        let hinstance = GetModuleHandleW(null());
        let class_name = to_wide("YtmLiteTrayWindowClass");
        let window_name = to_wide("YtmLiteTray");

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance,
            lpszClassName: class_name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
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

        let hicon = create_tray_icon(hinstance);
        let state = Box::new(TrayWindowState {
            tx,
            hicon,
            tooltip,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);

        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ICON_ID;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = hicon;
        write_tip(&mut nid.szTip, "noxx music");

        if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
            DestroyWindow(hwnd);
            let _ = ready_tx.send(None);
            return;
        }

        let _ = ready_tx.send(Some(hwnd as isize));

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayWindowState;

        match msg {
            WM_TRAYICON => {
                if let Some(state) = state_ptr.as_ref() {
                    let event_code = (lparam as u32) & 0xFFFF;
                    match event_code {
                        WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                            let _ = state.tx.try_send(TrayEvent::Restore);
                        }
                        WM_RBUTTONUP => {
                            show_context_menu(hwnd, &state.tx);
                        }
                        _ => {}
                    }
                }
                0
            }
            WM_UPDATE_TIP => {
                if let Some(state) = state_ptr.as_ref() {
                    let tip = state
                        .tooltip
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_else(|_| String::from("noxx music"));
                    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                    nid.hWnd = hwnd;
                    nid.uID = TRAY_ICON_ID;
                    nid.uFlags = NIF_TIP;
                    write_tip(&mut nid.szTip, &tip);
                    Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
                nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hwnd;
                nid.uID = TRAY_ICON_ID;
                Shell_NotifyIconW(NIM_DELETE, &nid);

                if !state_ptr.is_null() {
                    let state = Box::from_raw(state_ptr);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    if !state.hicon.is_null() {
                        DestroyIcon(state.hicon);
                    }
                }
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    unsafe fn show_context_menu(hwnd: HWND, tx: &mpsc::Sender<TrayEvent>) {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }

        let open_lbl = to_wide("Открыть noxx music");
        let pause_lbl = to_wide("Пауза / Продолжить");
        let next_lbl = to_wide("Следующий трек");
        let exit_lbl = to_wide("Выход");

        AppendMenuW(menu, MF_STRING, CMD_RESTORE as usize, open_lbl.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_TOGGLE_PAUSE as usize, pause_lbl.as_ptr());
        AppendMenuW(menu, MF_STRING, CMD_NEXT as usize, next_lbl.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
        AppendMenuW(menu, MF_STRING, CMD_EXIT as usize, exit_lbl.as_ptr());

        let mut pt: POINT = std::mem::zeroed();
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);

        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            0,
            hwnd,
            null(),
        ) as u32;

        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);

        match cmd {
            CMD_RESTORE => {
                let _ = tx.try_send(TrayEvent::Restore);
            }
            CMD_TOGGLE_PAUSE => {
                let _ = tx.try_send(TrayEvent::TogglePause);
            }
            CMD_NEXT => {
                let _ = tx.try_send(TrayEvent::NextTrack);
            }
            CMD_EXIT => {
                let _ = tx.try_send(TrayEvent::Exit);
            }
            _ => {}
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    use super::TrayEvent;
    use image::imageops::FilterType;
    use tokio::sync::mpsc;

    pub struct SystemTray;

    impl SystemTray {
        pub fn new(_event_tx: mpsc::Sender<TrayEvent>) -> Option<Self> {
            None
        }

        pub fn set_tooltip(&self, _text: &str) {}
    }
}

pub use imp::SystemTray;
