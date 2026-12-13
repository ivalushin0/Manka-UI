//! Wake the background supervisor when Windows reports a network change.
//!
//! One 60-second poll is not enough after a Wi-Fi switch or a laptop resume:
//! the network profile and the Meta PAC can stay stale for a minute. The
//! `NotifyAddrChange` API returns immediately when an address changes, so this
//! thread only wakes on a real event and posts into `CoreState::network_changed`.

#[cfg(windows)]
pub(crate) fn spawn(app: tauri::AppHandle) {
    use tauri::Manager;
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::NetworkManagement::IpHelper::NotifyAddrChange;
    use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
    use windows_sys::Win32::System::IO::OVERLAPPED;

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
