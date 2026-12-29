//! Live notification-area registrations and their application callbacks.
//! Wire layout reference: https://github.com/fursonek/smooth/blob/HEAD/crates/platform/src/tray.rs
use super::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Shell::{SHAllocShared, SHFreeShared, SHLockShared, SHUnlockShared};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Key {
    owner: isize,
    id: u32,
    guid: u128,
}

impl Key {
    fn matches(self, other: Key) -> bool {
        if other.guid != 0 {
            self.guid == other.guid
        } else {
            self.owner == other.owner && self.id == other.id
        }
    }
}

#[derive(Clone, Copy, Default)]
pub struct Callback {
    key: Key,
    message: u32,
    version: u32,
    pid: u32,
}

impl Callback {
    pub fn owns(self, window: HWND) -> bool {
        self.pid != 0 && pid(window) == self.pid
    }
}

pub struct Icon {
    pub name: String,
    pub handle: HICON,
    pub callback: Callback,
    hidden: bool,
}

impl Drop for Icon {
    fn drop(&mut self) {
        if !self.handle.is_invalid() {
            let _ = unsafe { DestroyIcon(self.handle) };
        }
    }
}

thread_local! {
    static ICONS: RefCell<Vec<Icon>> = const { RefCell::new(Vec::new()) };
    static TILES: RefCell<Vec<(Key, RECT)>> = const { RefCell::new(Vec::new()) };
    static PENDING: RefCell<Option<(Callback, bool, HWND, POINT)>> = const { RefCell::new(None) };
    static LAST: RefCell<Option<(Key, RECT)>> = const { RefCell::new(None) };
}

fn pid(hwnd: HWND) -> u32 {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut id)) };
    id
}

fn alive(cb: Callback) -> bool {
    cb.pid != 0 && pid(HWND(cb.key.owner as _)) == cb.pid
}

fn microphone(name: &str) -> bool {
    let tip = name.to_lowercase();
    tip == "microphone" || tip == "микрофон"
        || tip.contains("using your microphone")
        || tip.contains("использует микрофон")
        || tip.contains("используют микрофон")
}

pub fn eject(name: &str) -> bool {
    let tip = name.to_lowercase();
    tip.contains("безопасное извлечение") || tip.contains("safely remove hardware")
}

pub fn snapshot() -> Vec<Icon> {
    ICONS.with_borrow_mut(|list| {
        list.retain(|icon| alive(icon.callback));
        list.iter()
            // The shell also publishes status-only artwork (no click callback).
            .filter(|i| !i.hidden && i.callback.message >= WM_USER && !microphone(&i.name))
            .filter_map(|i| {
                let handle = unsafe { CopyIcon(i.handle) }.ok()?;
                Some(Icon {
                    name: i.name.clone(),
                    handle,
                    callback: i.callback,
                    hidden: false,
                })
            })
            .collect()
    })
}

struct Packet<'a>(&'a [u8]);

impl Packet<'_> {
    fn word(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.0.get(at..at + 4)?.try_into().ok()?))
    }

    fn key(&self, at: usize, guid: usize) -> Option<Key> {
        Some(Key {
            owner: self.word(at)? as i32 as isize,
            id: self.word(at + 4)?,
            guid: self
                .0
                .get(guid..guid + 16)
                .and_then(|b| b.try_into().ok())
                .map(u128::from_le_bytes)
                .unwrap_or_default(),
        })
    }

    fn update(&self) -> Option<()> {
        let op = self.word(4)?;
        let flags = self.word(20)?;
        let mut key = self.key(12, 944)?;
        if flags & 32 != 0 && self.0.len() < 960 {
            return None;
        }
        if flags & 32 == 0 {
            key.guid = 0;
        }
        let owner = HWND(key.owner as _);
        let process = pid(owner);
        if process == 0 || (!cfg!(test) && process == std::process::id()) {
            return None;
        }
        ICONS.with_borrow_mut(|icons| {
            let index = icons.iter().position(|i| i.callback.key.matches(key));
            let slot = match op {
                2 => {
                    icons.remove(index?);
                    return Some(());
                }
                4 => {
                    icons.get_mut(index?)?.callback.version = self.word(808)?;
                    return Some(());
                }
                0 | 1 => {
                    if let Some(i) = index {
                        icons.get_mut(i)?
                    } else {
                        icons.push(Icon {
                            name: String::new(),
                            handle: HICON::default(),
                            hidden: false,
                            callback: Callback {
                                key,
                                pid: process,
                                ..Default::default()
                            },
                        });
                        icons.last_mut()?
                    }
                }
                _ => return None,
            };
            if slot.callback.pid != process || slot.callback.key.owner != key.owner {
                slot.callback = Callback {
                    key,
                    pid: process,
                    ..Default::default()
                };
                slot.hidden = false;
            }
            if flags & 1 != 0 {
                slot.callback.message = self.word(24)?;
            }
            if flags & 2 != 0 {
                let raw = self.word(28)? as i32 as isize;
                if let Ok(copy) = unsafe { CopyIcon(HICON(raw as _)) } {
                    let old = std::mem::replace(&mut slot.handle, copy);
                    if !old.is_invalid() {
                        let _ = unsafe { DestroyIcon(old) };
                    }
                }
            }
            if flags & 4 != 0 {
                let tip = self.0.get(32..self.0.len().min(288))?;
                slot.name = char::decode_utf16(
                    tip.chunks_exact(2)
                        .map(|p| u16::from_le_bytes([p[0], p[1]]))
                        .take_while(|&v| v != 0),
                )
                .map(|v| v.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect();
            }
            if flags & 8 != 0 && self.word(292)? & 1 != 0 {
                slot.hidden = self.word(288)? & 1 != 0;
            }
            Some(())
        })
    }

    fn position(&self) -> Option<LRESULT> {
        let key = self.key(16, 24)?;
        let r = TILES
            .with_borrow(|tiles| tiles.iter().find(|(k, _)| k.matches(key)).map(|(_, r)| *r))
            .or_else(|| {
                LAST.with_borrow(|last| last.filter(|(k, _)| k.matches(key)).map(|(_, r)| r))
            })?;
        let (x, y) = match self.word(4)? {
            1 => (r.left, r.top),
            2 => (r.right - r.left, r.bottom - r.top),
            _ => return None,
        };
        Some(LRESULT(pack(x, y) as i32 as isize))
    }
}

fn pack(x: i32, y: i32) -> u32 {
    x as u16 as u32 | ((y as u32) << 16)
}

pub fn positions(items: impl Iterator<Item = (Callback, RECT)>) {
    let entries = items.map(|(cb, bounds)| (cb.key, bounds)).collect();
    TILES.with_borrow_mut(|tiles| *tiles = entries);
}

fn post(cb: Callback, event: u32, at: POINT) {
    // A legacy ID of zero carries no identity in wParam. Some clients decode
    // the context-menu notification as a screen point even without SETVERSION.
    let (w, l) = if cb.version >= 4 || (event == WM_CONTEXTMENU && cb.key.id == 0) {
        (pack(at.x, at.y), (cb.key.id << 16) | event)
    } else {
        (cb.key.id, event)
    };
    unsafe {
        // Queue the message so GetMessagePos sees the pointer position for
        // legacy clients that receive just the icon ID in wParam.
        let _ = PostMessageW(
            Some(HWND(cb.key.owner as _)),
            cb.message,
            WPARAM(w as usize),
            LPARAM(l as isize),
        );
    }
}

const RETRY: usize = 6;

// Icons without an explicit protocol version may only implement the default
// double-click action or WM_CONTEXTMENU. Do not retry over an open menu.
fn legacy_default(host: HWND) {
    unsafe {
        let _ = KillTimer(Some(host), RETRY);
        let Some((cb, right, before, at)) = PENDING.with_borrow_mut(Option::take) else {
            return;
        };
        if !alive(cb)
            || GetForegroundWindow() != before
            || !ICONS.with_borrow(|v| v.iter().any(|i| i.callback.key == cb.key && !i.hidden))
        {
            return;
        }
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        for thread in [0, GetWindowThreadProcessId(HWND(cb.key.owner as _), None)] {
            if GetGUIThreadInfo(thread, &mut info).is_ok()
                && info.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0) != 0
            {
                return;
            }
        }
        let _ = AllowSetForegroundWindow(cb.pid);
        if right {
            post(cb, WM_CONTEXTMENU, at);
        } else {
            post(cb, WM_LBUTTONDBLCLK, at);
        }
    }
}

pub fn activate(cb: Callback, right: bool, at: POINT, bounds: RECT) {
    if !alive(cb)
        || cb.message < WM_USER
        || !ICONS.with_borrow(|icons| {
            icons
                .iter()
                .any(|i| i.callback.key == cb.key && i.callback.pid == cb.pid)
        })
    {
        return;
    }
    LAST.with_borrow_mut(|p| *p = Some((cb.key, bounds)));
    unsafe {
        let _ = AllowSetForegroundWindow(cb.pid);
        let before = GetForegroundWindow();
        let notify = |msg| post(cb, msg, at);
        PENDING.with_borrow_mut(|p| *p = None);
        notify(WM_MOUSEMOVE);
        if right {
            notify(WM_RBUTTONDOWN);
            notify(WM_RBUTTONUP);
        } else {
            notify(WM_LBUTTONDOWN);
            notify(WM_LBUTTONUP);
        }
        if cb.version >= 3 {
            notify(if right { WM_CONTEXTMENU } else { WM_USER });
        } else if let Ok(host) = FindWindowW(CLASS, None)
            && pid(host) == std::process::id()
            && SetTimer(Some(host), RETRY, 240, None) != 0
        {
            PENDING.with_borrow_mut(|p| *p = Some((cb, right, before, at)));
        }
    }
}

fn relay(dest: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let mut result = 0;
    unsafe {
        let _ = SendMessageTimeoutW(dest, msg, wp, lp, SMTO_ABORTIFHUNG, 1500, Some(&mut result));
    }
    LRESULT(result as isize)
}

// SHAppBarMessage allocates its reply buffer for the process owning
// Shell_TrayWnd. Explorer needs its own mapping to return the work area.
fn appbar(dest: HWND, wp: WPARAM, packet: &COPYDATASTRUCT, bytes: &[u8]) -> Option<LRESULT> {
    let data = Packet(bytes);
    if bytes.len() != 64 || data.word(0)? != 40 || data.word(56)? == 0 {
        return None;
    }
    // SHAllocShared may return a pointer for an in-process request.
    // Keep the entire 64-bit value unlike the 32-bit icon handles.
    let raw = u64::from_le_bytes(bytes[48..56].try_into().ok()?);
    let handle = HANDLE(usize::try_from(raw).ok()? as _);
    if raw > 0xffff && data.word(56)? == std::process::id() && unsafe { InSendMessageEx(None) } != 0
    {
        return Some(LRESULT(0));
    }
    let explorer = pid(dest);
    if handle.is_invalid() || explorer == 0 {
        return None;
    }
    unsafe {
        let original = SHLockShared(handle, data.word(56)?);
        if original.is_null() {
            return None;
        }
        let shared = SHAllocShared(Some(original), 40, explorer);
        if shared.is_invalid() {
            let _ = SHUnlockShared(original);
            return None;
        }
        let mut copy = [0u8; 64];
        copy.copy_from_slice(bytes);
        copy[48..56].copy_from_slice(&(shared.0 as i64).to_le_bytes());
        let request = COPYDATASTRUCT {
            lpData: copy.as_mut_ptr().cast(),
            ..*packet
        };
        let result = relay(dest, WM_COPYDATA, wp, LPARAM((&raw const request) as isize));
        let reply = SHLockShared(shared, explorer);
        if !reply.is_null() {
            std::ptr::copy_nonoverlapping(reply.cast::<u8>(), original.cast::<u8>(), 40);
            let _ = SHUnlockShared(reply);
        }
        let _ = SHFreeShared(shared, explorer);
        let _ = SHUnlockShared(original);
        Some(result)
    }
}

fn copy_data(wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(c) = (unsafe { (lp.0 as *const COPYDATASTRUCT).as_ref() }) else {
        return LRESULT(0);
    };
    let bar = explorer::primary();
    if !c.lpData.is_null() && (8..=4096).contains(&c.cbData) {
        let bytes = unsafe { std::slice::from_raw_parts(c.lpData.cast::<u8>(), c.cbData as usize) };
        let data = Packet(bytes);
        match c.dwData {
            0 => {
                if let Some(result) = bar.and_then(|h| appbar(h, wp, c, bytes)) {
                    return result;
                }
            }
            1 | 3 if data.word(0) == Some(0x34753423) => {
                if c.dwData == 3 {
                    if let Some(pos) = data.position() {
                        return pos;
                    }
                } else if bytes.len() >= 32 {
                    let _ = data.update();
                }
            }
            _ => {}
        }
    }
    bar.map_or(LRESULT(0), |h| relay(h, WM_COPYDATA, wp, lp))
}

const CLASS: PCWSTR = w!("Shell_TrayWnd");
const BAND: PCWSTR = w!("TaskbandHWND");

pub fn announce() {
    unsafe {
        let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        if msg != 0 {
            let _ = SendNotifyMessageW(HWND_BROADCAST, msg, WPARAM(0), LPARAM(0));
        }
    }
}

fn maintain(hwnd: HWND) {
    unsafe {
        let Some(bar) = explorer::primary() else {
            return;
        };
        let band = GetPropW(bar, BAND);
        if GetPropW(hwnd, BAND) != band {
            if band.is_invalid() {
                let _ = RemovePropW(hwnd, BAND);
            } else {
                let _ = SetPropW(hwnd, BAND, Some(band));
            }
        }
        if FindWindowW(CLASS, None).ok() != Some(hwnd) {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }
}

unsafe extern "system" fn receive(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COPYDATA => copy_data(wp, lp),
            WM_TIMER if wp.0 == RETRY => {
                legacy_default(hwnd);
                LRESULT(0)
            }
            WM_TIMER => {
                maintain(hwnd);
                LRESULT(0)
            }
            0x574 => {
                if let Some(bar) = explorer::primary() {
                    let _ = PostMessageW(Some(bar), msg, wp, lp);
                }
                LRESULT(0)
            }
            WM_CLOSE => LRESULT(0),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

pub struct Host(HWND);

impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            let _ = RemovePropW(self.0, BAND);
            let _ = DestroyWindow(self.0);
            ICONS.with_borrow_mut(Vec::clear);
        }
    }
}

pub fn start() -> Result<Host> {
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW {
            lpszClassName: CLASS,
            lpfnWndProc: Some(receive),
            hInstance: instance,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(windows::core::Error::from_thread());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            CLASS,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;
        let host = Host(hwnd);
        // Only this hidden receiver needs ordinary applications' tray packets
        // when the panel is running at a higher integrity level.
        if windows::Win32::UI::Shell::IsUserAnAdmin().as_bool() {
            ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, None)?;
        }
        maintain(hwnd);
        if SetTimer(Some(hwnd), 1, 2000, None) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        if !cfg!(test) {
            announce();
        }
        Ok(host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const CALLBACK: u32 = WM_APP + 17;
    thread_local! {
        static EVENTS: RefCell<Vec<(usize, isize)>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "system" fn owner(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == CALLBACK {
            EVENTS.with_borrow_mut(|v| v.push((wp.0, lp.0)));
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(h, msg, wp, lp) }
    }

    #[test]
    fn explorer_can_return_appbar_bounds_through_host() -> Result<()> {
        use windows::Win32::UI::Shell::*;
        let _host = start()?;
        let mut data = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        let ok = unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) };
        let area = data.rc;
        assert_ne!(ok, 0);
        assert!(area.right > area.left && area.bottom > area.top);
        Ok(())
    }

    // Exercise the real callback window without replacing Explorer during tests.
    #[test]
    fn registration_context_menu_and_removal() -> Result<()> {
        unsafe {
            let class = w!("TaskMorph.Test.NotificationOwner");
            let instance = GetModuleHandleW(None)?.into();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(owner),
                lpszClassName: class,
                hInstance: instance,
                ..Default::default()
            };
            assert_ne!(RegisterClassW(&wc), 0);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                None,
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )?;
            let mut wire = [0u8; 976];
            for (at, value) in [
                (0, 0x34753423u32),
                (8, 968),
                (12, hwnd.0 as u32),
                (16, 7),
                (20, 3),
                (24, CALLBACK),
                (28, LoadIconW(None, IDI_APPLICATION)?.0 as u32),
                (808, 4),
            ] {
                wire[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            Packet(&wire).update().unwrap();
            wire[4] = 4;
            Packet(&wire).update().unwrap();
            let entries = snapshot();
            assert_eq!(entries.len(), 1);
            let cb = entries[0].callback;
            activate(
                cb,
                true,
                POINT { x: -12, y: 800 },
                RECT {
                    left: -20,
                    top: 780,
                    right: 0,
                    bottom: 820,
                },
            );
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(hwnd), CALLBACK, CALLBACK, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            let events = EVENTS.with_borrow_mut(std::mem::take);
            assert_eq!(
                events.last(),
                Some(&(
                    pack(-12, 800) as usize,
                    ((7 << 16) | WM_CONTEXTMENU) as isize
                ))
            );
            activate(cb, false, POINT::default(), RECT::default());
            while PeekMessageW(&mut msg, Some(hwnd), CALLBACK, CALLBACK, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            let left = EVENTS.with_borrow_mut(std::mem::take);
            let clicks: Vec<_> = left.iter().map(|(_, lp)| *lp as u32 & 0xffff).collect();
            assert_eq!(
                clicks,
                [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_USER]
            );
            wire[4] = 2;
            Packet(&wire).update().unwrap();
            assert!(snapshot().is_empty());
            activate(cb, true, POINT::default(), RECT::default());
            assert!(EVENTS.with_borrow(Vec::is_empty));
            DestroyWindow(hwnd)?;
            Ok(())
        }
    }
}
