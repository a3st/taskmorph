//! Read Explorer shortcuts without modifying Windows' pinned list.
use super::*;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::core::{Interface, PWSTR};

pub struct Pin {
    shortcut: PathBuf,
    target: String,
    pub icon: HICON,
    explorer: bool,
}

impl Drop for Pin {
    fn drop(&mut self) {
        if !self.icon.is_invalid() {
            let _ = unsafe { DestroyIcon(self.icon) };
        }
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn is_explorer_link(path: PCWSTR) -> bool {
    // The pinned File Explorer shortcut is a shell item, often without an exe path.
    const APP_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };
    unsafe {
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem2>(path, None) else {
            return false;
        };
        let Ok(value) = item.GetString(&APP_ID) else {
            return false;
        };
        let explorer = value
            .to_string()
            .is_ok_and(|s| s.eq_ignore_ascii_case("Microsoft.Windows.Explorer"));
        CoTaskMemFree(Some(value.0.cast()));
        explorer
    }
}

fn target(path: PCWSTR) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(path, STGM_READ).ok()?;
        let mut buf = [0; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let len = buf.iter().position(|&x| x == 0)?;
        Some(String::from_utf16_lossy(&buf[..len]).to_lowercase())
    }
}

pub fn load() -> Vec<Pin> {
    let Some(base) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let dir =
        PathBuf::from(base).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
        })
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|shortcut| {
            let name = wide(&shortcut);
            let path = PCWSTR(name.as_ptr());
            let destination = target(path).unwrap_or_default();
            let source = wide(Path::new(&destination));
            let mut file = SHFILEINFOW::default();
            let indexed = unsafe {
                SHGetFileInfoW(
                    if destination.is_empty() {
                        path
                    } else {
                        PCWSTR(source.as_ptr())
                    },
                    Default::default(),
                    Some(&mut file),
                    size_of::<SHFILEINFOW>() as u32,
                    SHGFI_SYSICONINDEX,
                )
            };
            unsafe {
                use windows::Win32::UI::Controls::{IImageList, ILD_TRANSPARENT};
                if indexed != 0
                    && let Ok(images) = SHGetImageList::<IImageList>(SHIL_EXTRALARGE as i32)
                {
                    file.hIcon = images
                        .GetIcon(file.iIcon, ILD_TRANSPARENT.0)
                        .unwrap_or_default();
                }
                if file.hIcon.is_invalid() {
                    SHGetFileInfoW(
                        if destination.is_empty() || indexed == 0 {
                            path
                        } else {
                            PCWSTR(source.as_ptr())
                        },
                        Default::default(),
                        Some(&mut file),
                        size_of::<SHFILEINFOW>() as u32,
                        SHGFI_ICON | SHGFI_LARGEICON,
                    );
                }
            }
            Pin {
                shortcut,
                explorer: is_explorer_link(path) || destination.ends_with(r"\explorer.exe"),
                target: destination,
                icon: file.hIcon,
            }
        })
        .collect()
}

pub fn launch(index: usize) {
    let path = STATE.with_borrow(|s| s.pins.get(index).map(|p| wide(&p.shortcut)));
    if let Some(path) = path {
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(path.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
    }
}

fn executable(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
    }
}

pub fn folder(hwnd: HWND) -> bool {
    let mut name = [0; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut name) };
    matches!(
        String::from_utf16_lossy(&name[..len as usize]).as_str(),
        "CabinetWClass" | "ExploreWClass"
    )
}

fn place_folder(slots: &mut Vec<Action>, slot: &mut Option<usize>, hwnd: HWND, front: HWND) {
    // All folder windows share the Explorer shortcut. Ignore the shell desktop.
    let index = *slot.get_or_insert_with(|| {
        slots.push(Action::Window(hwnd));
        slots.len() - 1
    });
    if matches!(slots[index], Action::Pin(_)) || hwnd == front {
        slots[index] = Action::Window(hwnd);
    }
}

pub fn actions(pins: &[Pin], apps: &[HWND]) -> Vec<Action> {
    let mut slots: Vec<_> = (0..pins.len()).map(Action::Pin).collect();
    let front = unsafe { GetForegroundWindow() };
    let mut grouped = pins.iter().position(|p| p.explorer);
    for &hwnd in apps {
        if folder(hwnd) {
            place_folder(&mut slots, &mut grouped, hwnd, front);
            continue;
        }
        let index = executable(hwnd).and_then(|path| {
            pins.iter().enumerate().position(|(i, pin)| {
                slots[i] == Action::Pin(i)
                    && !pin.explorer
                    && !pin.target.is_empty()
                    && pin.target == path
            })
        });
        if let Some(i) = index {
            slots[i] = Action::Window(hwnd);
        } else {
            slots.push(Action::Window(hwnd));
        }
    }
    slots
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_share_one_slot_and_use_the_foreground_window() {
        let a = HWND(1 as _);
        let b = HWND(2 as _);
        for pinned in [false, true] {
            let mut list = if pinned {
                vec![Action::Pin(0)]
            } else {
                Vec::new()
            };
            let mut slot = pinned.then_some(0);
            for w in [a, b, a] {
                place_folder(&mut list, &mut slot, w, b);
            }
            assert_eq!(list, [Action::Window(b)]);
        }
    }
}
