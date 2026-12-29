//! Observe only progress controls. All cross-process calls stay off the paint thread.
use super::*;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, mpsc};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoUninitialize,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::core::Interface;

type Values = HashMap<usize, f64>;
static VALUES: Mutex<Option<Values>> = Mutex::new(None);
static QUEUE: OnceLock<mpsc::SyncSender<Vec<usize>>> = OnceLock::new();

pub fn refresh(apps: &[HWND]) {
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<Vec<usize>>(1);
        let _ = std::thread::Builder::new()
            .name("TaskMorph progress".into())
            .spawn(move || unsafe {
                if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
                    return;
                }
                if let Ok(api) = CoCreateInstance::<_, IUIAutomation>(
                    &CUIAutomation8,
                    None,
                    CLSCTX_INPROC_SERVER,
                ) {
                    if let Ok(client) = api.cast::<IUIAutomation2>() {
                        let _ = client.SetConnectionTimeout(450);
                        let _ = client.SetTransactionTimeout(450);
                    }
                    if let Ok(condition) = api.CreatePropertyCondition(
                        UIA_ControlTypePropertyId,
                        &VARIANT::from(UIA_ProgressBarControlTypeId.0),
                    ) {
                        while let Ok(mut list) = rx.recv() {
                            if let Ok(latest) = rx.try_recv() {
                                list = latest
                            }
                            let mut values = Values::new();
                            from_taskbar(&api, &condition, &list, &mut values);
                            for id in list {
                                let hwnd = HWND(id as _);
                                if !values.contains_key(&id)
                                    && IsWindow(Some(hwnd)).as_bool()
                                    && let Some(v) = window_progress(&api, &condition, hwnd)
                                {
                                    values.insert(id, v);
                                }
                            }
                            if let Ok(mut cache) = VALUES.lock() {
                                *cache = Some(values)
                            }
                            std::thread::sleep(Duration::from_millis(650));
                        }
                    }
                }
                CoUninitialize();
            });
        tx
    });
    let _ = queue.try_send(apps.iter().map(|w| w.0 as usize).collect());
}

pub fn get(window: HWND) -> Option<f64> {
    VALUES
        .lock()
        .ok()?
        .as_ref()?
        .get(&(window.0 as usize))
        .copied()
}

fn fraction(value: f64, min: f64, max: f64) -> Option<f64> {
    if !value.is_finite()
        || !min.is_finite()
        || !max.is_finite()
        || max <= min
        || value < min
        || value > max
    {
        return None;
    }
    Some((value - min) / (max - min))
}

fn read(control: &IUIAutomationElement) -> Option<f64> {
    unsafe {
        let range = control
            .GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
            .ok()?;
        fraction(
            range.CurrentValue().ok()?,
            range.CurrentMinimum().ok()?,
            range.CurrentMaximum().ok()?,
        )
    }
}

fn window_progress(
    api: &IUIAutomation,
    condition: &IUIAutomationCondition,
    hwnd: HWND,
) -> Option<f64> {
    unsafe {
        // Native controls retain their range while the owner is minimized.
        let mut child = None;
        while let Ok(bar) = FindWindowExW(Some(hwnd), child, w!("msctls_progress32"), None) {
            child = Some(bar);
            if GetWindowLongW(bar, GWL_STYLE) as u32 & WS_VISIBLE.0 == 0 {
                continue;
            }
            let query = |msg, arg| {
                let mut value = 0;
                let status = SendMessageTimeoutW(
                    bar,
                    msg,
                    WPARAM(arg),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    40,
                    Some(&mut value),
                );
                (status.0 != 0).then_some(value as i32 as f64)
            };
            // PBM_GETPOS and PBM_GETRANGE (low, high).
            if let (Some(pos), Some(low), Some(high)) = (
                query(WM_USER + 8, 0),
                query(WM_USER + 7, 1),
                query(WM_USER + 7, 0),
            ) && let Some(v) = fraction(pos, low, high)
            {
                return Some(v);
            }
        }
        let mut title = [0; 512];
        let n = GetWindowTextW(hwnd, &mut title);
        let caption = String::from_utf16_lossy(&title[..n as usize]);
        if let Some((prefix, _)) = caption.split_once('%')
            && let Some(number) = prefix
                .trim_end()
                .rsplit(|c: char| !c.is_ascii_digit() && c != '.' && c != ',')
                .next()
            && let Ok(percent) = number.replace(',', ".").parse::<f64>()
            && let Some(v) = fraction(percent, 0., 100.)
        {
            return Some(v);
        }
        from_window(api, condition, hwnd)
    }
}

fn from_window(api: &IUIAutomation, condition: &IUIAutomationCondition, hwnd: HWND) -> Option<f64> {
    unsafe {
        let root = api.ElementFromHandle(hwnd).ok()?;
        let controls = root.FindAll(TreeScope_Descendants, condition).ok()?;
        // Never guess which of multiple unrelated bars represents the whole window.
        let mut result = None;
        for i in 0..controls.Length().ok()? {
            let item = controls.GetElement(i).ok()?;
            if let Some(value) = read(&item) {
                if result.is_some() {
                    return None;
                }
                result = Some(value);
            }
        }
        result
    }
}

// Use the taskbar button when Explorer exposes its progress to accessibility.
// Match a unique title only. Buttons for grouped apps can share a caption.
fn from_taskbar(
    api: &IUIAutomation,
    condition: &IUIAutomationCondition,
    apps: &[usize],
    out: &mut Values,
) {
    unsafe {
        let Some(bar) = explorer::primary() else {
            return;
        };
        let Ok(root) = api.ElementFromHandle(bar) else {
            return;
        };
        let Ok(list) = root.FindAll(TreeScope_Descendants, condition) else {
            return;
        };
        let Ok(walker) = api.RawViewWalker() else {
            return;
        };
        for i in 0..list.Length().unwrap_or(0) {
            let Ok(mut item) = list.GetElement(i) else {
                continue;
            };
            let Some(progress) = read(&item) else {
                continue;
            };
            for _ in 0..6 {
                let Ok(parent) = walker.GetParentElement(&item) else {
                    break;
                };
                item = parent;
                if item.CurrentControlType().ok() != Some(UIA_ButtonControlTypeId) {
                    continue;
                }
                let Ok(name) = item.CurrentName() else { break };
                let caption = String::from_utf16_lossy(&name);
                let mut candidates = apps.iter().filter(|&&id| {
                    let mut buf = [0; 512];
                    let n = GetWindowTextW(HWND(id as _), &mut buf);
                    n > 0
                        && caption
                            .lines()
                            .any(|line| line.trim() == String::from_utf16_lossy(&buf[..n as usize]))
                });
                if let Some(&id) = candidates.next()
                    && candidates.next().is_none()
                {
                    out.insert(id, progress);
                }
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn honors_nonzero_minimum_and_rejects_unknown_ranges() {
        assert_eq!(fraction(40., 20., 100.), Some(0.25));
        assert_eq!(fraction(0., 0., 100.), Some(0.));
        assert_eq!(fraction(100., 0., 100.), Some(1.));
        assert_eq!(fraction(f64::NAN, 0., 100.), None);
        assert_eq!(fraction(10., 0., 0.), None);
    }
}
