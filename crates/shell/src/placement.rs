//! Observe focus and menus without changing the position of Windows shell windows.
use super::*;
use windows::Win32::UI::Accessibility::*;

pub struct Hooks(Vec<HWINEVENTHOOK>);

impl Drop for Hooks {
    fn drop(&mut self) {
        for hook in self.0.drain(..) {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
    }
}

pub fn watch() -> Hooks {
    let mut hooks = Vec::new();
    for event in [
        EVENT_SYSTEM_FOREGROUND,
        EVENT_OBJECT_SHOW,
        EVENT_OBJECT_LOCATIONCHANGE,
    ] {
        let handle = unsafe {
            SetWinEventHook(
                event,
                event,
                None,
                Some(event_callback),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if !handle.is_invalid() {
            hooks.push(handle)
        }
    }
    Hooks(hooks)
}

unsafe extern "system" fn event_callback(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        for panel in panels() {
            let _ = unsafe { InvalidateRect(Some(panel), None, false) };
        }
        flyouts::foreground(window);
        flyouts::close_custom(window);
    }
    if window.is_invalid() || object != OBJID_WINDOW.0 || child != 0 {
        return;
    }
    unsafe {
        // Quick Settings and the calendar may be shown without activation.
        if matches!(
            event,
            EVENT_OBJECT_SHOW | EVENT_SYSTEM_FOREGROUND | EVENT_OBJECT_LOCATIONCHANGE
        ) && GetAncestor(window, GA_ROOT) == window
            && IsWindowVisible(window).as_bool()
        {
            if event == EVENT_OBJECT_SHOW
                && !GetPropW(window, crate::recovery::HIDDEN).0.is_null()
                && let Some(primary_only) = STATE.with(|state| {
                    let s = state.try_borrow().ok()?;
                    s.config.enabled.then_some(s.config.primary_only)
                })
            {
                explorer::hide(primary_only);
            }
            tray::menu_shown(window);
            if event == EVENT_OBJECT_SHOW {
                flyouts::close_custom(window);
            }
        }
    }
}

// These bounds are used only by TaskMorph's own language and overflow panels.
pub fn flyout_edges(bar: RECT) -> (i32, i32) {
    let pad = (bar.bottom - bar.top) / 6;
    let reveal = bar.top + pad / 2;
    (reveal, reveal - pad)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flyout_edges_follow_monitor_scale() {
        for (bottom, height) in [(1080, 72), (0, 144), (-140, 108)] {
            let bar = RECT {
                top: bottom - height,
                bottom,
                ..Default::default()
            };
            let (reveal, rest) = flyout_edges(bar);
            let island = bar.top + height / 6;
            assert_eq!(island - reveal, height / 12);
            assert_eq!(island - rest, height / 4);
        }
    }
}
