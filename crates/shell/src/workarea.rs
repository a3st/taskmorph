//! Reserve only the painted taskbar area for maximized windows.
use super::*;
use windows::Win32::UI::Shell::*;

#[derive(Clone, Copy)]
struct Reservation {
    proxy: HWND,
    monitor: RECT,
    bottom: i32,
}
thread_local! {
    static STRIPS: RefCell<Vec<(HWND,Reservation)>>=const{RefCell::new(Vec::new())};
}

fn send(message: u32, window: HWND, bounds: RECT) -> (usize, RECT) {
    let mut data = APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: window,
        uEdge: ABE_BOTTOM,
        uCallbackMessage: WM_APP + 47,
        rc: bounds,
        ..Default::default()
    };
    let answer = unsafe { SHAppBarMessage(message, &mut data) };
    (answer, data.rc)
}

pub fn release(panel: HWND) {
    let reservation = STRIPS.with_borrow_mut(|v| {
        v.iter()
            .position(|p| p.0 == panel)
            .map(|i| v.swap_remove(i).1)
    });
    if let Some(reservation) = reservation {
        send(ABM_REMOVE, reservation.proxy, RECT::default());
        let _ = unsafe { DestroyWindow(reservation.proxy) };
    }
}

fn additional(bottom: i32, top: i32) -> i32 {
    (bottom - top).max(0)
}

pub fn reserve(panel: HWND) {
    unsafe {
        let monitor = MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut bar = RECT::default();
        if GetWindowRect(panel, &mut bar).is_err() || !GetMonitorInfoW(monitor, &mut info).as_bool()
        {
            return;
        }
        let height = bar.bottom - bar.top;
        // Leave the transparent margin above the islands in the work area.
        let look = panel_look(panel);
        let y_scale = height as f32 / 72.;
        let wanted = bar.top + height / 6 + (look.trim * y_scale).round() as i32
            - (look.margin_top * y_scale).round() as i32;
        let old = STRIPS.with_borrow(|v| v.iter().find(|p| p.0 == panel).map(|p| p.1));
        if let Some(previous) = old {
            if previous.monitor == info.rcMonitor && previous.bottom == info.rcWork.bottom {
                return;
            }
            release(panel);
            if !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return;
            }
        }
        if additional(info.rcWork.bottom, wanted) == 0 {
            return;
        }
        let Ok(proxy) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("STATIC"),
            None,
            WS_POPUP,
            bar.left,
            wanted,
            bar.right - bar.left,
            height,
            Some(panel),
            None,
            Some(GetModuleHandleW(None).unwrap_or_default().into()),
            None,
        ) else {
            return;
        };
        if send(ABM_NEW, proxy, RECT::default()).0 == 0 {
            let _ = DestroyWindow(proxy);
            return;
        }
        let (_, mut rc) = send(ABM_QUERYPOS, proxy, info.rcMonitor);
        let extra = additional(rc.bottom, wanted);
        if extra == 0 || extra > height {
            send(ABM_REMOVE, proxy, RECT::default());
            let _ = DestroyWindow(proxy);
            return;
        }
        rc.top = rc.bottom - extra;
        let (_, actual) = send(ABM_SETPOS, proxy, rc);
        let _ = SetWindowPos(
            proxy,
            None,
            actual.left,
            actual.top,
            actual.right - actual.left,
            actual.bottom - actual.top,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
        STRIPS.with_borrow_mut(|v| {
            v.push((
                panel,
                Reservation {
                    proxy,
                    monitor: info.rcMonitor,
                    bottom: actual.top,
                },
            ))
        });
    }
}
