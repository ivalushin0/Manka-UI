//! Wake the background supervisor when Windows reports a network change.
//!
//! One 60-second poll is not enough after a Wi-Fi switch or a laptop resume:
//! the network profile and the Meta PAC can stay stale for a minute. The
//! `NotifyAddrChange` API returns immediately when an address changes, so this
//! thread only wakes on a real event and posts into `CoreState::network_changed`.

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Keep the power-broadcast class name and procedure in one place; a hidden
/// top-level window is required because message-only windows do not receive
/// `WM_POWERBROADCAST` broadcasts from the system.
#[cfg(windows)]
unsafe extern "system" fn power_wndproc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows_sys::Win32::Foundation::WPARAM,
    lparam: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
    use tauri::Manager;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, GetWindowLongPtrW, GWLP_USERDATA, PBT_APMRESUMEAUTOMATIC,
        PBT_APMRESUMESUSPEND, WM_POWERBROADCAST,
    };
    if msg == WM_POWERBROADCAST {
        if wparam == PBT_APMRESUMEAUTOMATIC as usize || wparam == PBT_APMRESUMESUSPEND as usize {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const tauri::AppHandle;
            if !ptr.is_null() {
                let app = &*ptr;
                let state = app.state::<crate::state::CoreState>();
                state.network_changed.notify_waiters();
            }
        }
        return 1;
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(windows)]
pub(crate) fn spawn(app: tauri::AppHandle) {
    use tauri::Manager;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::NetworkManagement::IpHelper::NotifyAddrChange;
    use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
    use windows_sys::Win32::System::IO::OVERLAPPED;

    // Sleep/resume: WM_POWERBROADCAST on a hidden top-level window wakes the
    // same notification. The 90 s sleep-gap detector stays as a fallback for
    // systems where the broadcast is missed.
    let power_app = app.clone();
    std::thread::spawn(move || unsafe {
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DispatchMessageW, GetMessageW, RegisterClassExW, SetWindowLongPtrW,
            TranslateMessage, GWLP_USERDATA, MSG, WNDCLASSEXW,
        };
        let app_ptr = Box::into_raw(Box::new(power_app));
        let class_name = wide("MankaPowerWatch");
        let title = wide("MankaPowerWatch");
        let hinstance = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(power_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: std::ptr::null_mut(),
        };
        RegisterClassExW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinstance,
            std::ptr::null_mut(),
        );
        if hwnd.is_null() {
            let _ = Box::from_raw(app_ptr);
            return;
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app_ptr as isize);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = Box::from_raw(app_ptr);
    });

    std::thread::spawn(move || unsafe {
        // Manual-reset event: NotifyAddrChange signals it once per address
        // change, the loop resets it before arming the next request.
        let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if event.is_null() {
            return;
        }
        let state = app.state::<crate::state::CoreState>();
        loop {
            let mut overlapped: OVERLAPPED = std::mem::zeroed();
            overlapped.hEvent = event;
            let rc = NotifyAddrChange(std::ptr::null_mut(), &overlapped);
            if rc == 0 {
                // The change happened before the call armed the notification.
                state.network_changed.notify_waiters();
                continue;
            }
            // ERROR_IO_PENDING = 997; anything else is terminal.
            if rc != 997 {
                break;
            }
            let wait = WaitForSingleObject(event, 0xFFFF_FFFF);
            if wait != WAIT_OBJECT_0 {
                break;
            }
            ResetEvent(event);
            state.network_changed.notify_waiters();
        }
        CloseHandle(event);
    });
}

#[cfg(not(windows))]
pub(crate) fn spawn(_app: tauri::AppHandle) {}
