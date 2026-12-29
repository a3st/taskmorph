#![windows_subsystem = "windows"]
mod recovery;
use recovery::{READY, restore};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn main() {
    if let Some(pid) = std::env::args().nth(1).and_then(|arg| arg.parse().ok()) {
        guard(pid);
    }
}

pub fn guard(pid: u32) {
    unsafe {
        let Ok(parent) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return;
        };
        if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, READY) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
        if WaitForSingleObject(parent, INFINITE) == WAIT_OBJECT_0 {
            restore();
            // The receiver is gone even if the panel crashed. Re-register with Explorer.
            let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
            if msg != 0 {
                let _ = SendNotifyMessageW(HWND_BROADCAST, msg, WPARAM(0), LPARAM(0));
            }
        }
        let _ = CloseHandle(parent);
    }
}

