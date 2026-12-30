//! Combine Explorer pins with the user’s TaskMorph shortcuts. Never edit Explorer files.
use super::*;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::*;
use windows::core::{Interface, PWSTR};

pub struct Pin {
    pub(super) shortcut: PathBuf,
    target: String,
    identity: Option<String>,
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

pub const APP_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

fn shortcut_id(path: PCWSTR) -> Option<String> {
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(path, None).ok()?;
        let value = item.GetString(&APP_ID).ok()?;
        let id = value.to_string();
        CoTaskMemFree(Some(value.0.cast()));
        id.ok().filter(|s| !s.is_empty())
    }
}

pub(super) fn target(path: PCWSTR) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(path, STGM_READ).ok()?;
        let mut buf = vec![0u16; 32768];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let len = buf.iter().position(|&x| x == 0)?;
        Some(String::from_utf16_lossy(&buf[..len]).to_lowercase())
    }
}

fn shortcuts(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
        })
        .collect();
    paths.sort();
    Ok(paths)
}

struct Folders {
    windows: PathBuf,
    local: PathBuf,
    hidden: PathBuf,
}

impl Folders {
    fn user() -> std::io::Result<Self> {
        let roaming = std::env::var_os("APPDATA").ok_or(std::io::ErrorKind::NotFound)?;
        let local =
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(std::io::ErrorKind::NotFound)?)
                .join("TaskMorph")
                .join("TaskBar");
        Ok(Self {
            windows: PathBuf::from(roaming)
                .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
            hidden: local.join("Hidden"),
            local,
        })
    }

    fn list(&self) -> std::io::Result<Vec<PathBuf>> {
        let read = |dir: &Path| match shortcuts(dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            other => other,
        };
        let mut paths = read(&self.windows)?;
        let hidden = read(&self.hidden)?;
        paths.retain(|p| !hidden.iter().any(|h| h.file_name() == p.file_name()));
        paths.extend(read(&self.local)?);
        Ok(paths)
    }

    fn hidden_link(&self, exe: &Path, identity: Option<&str>) -> Option<PathBuf> {
        let target_path = exe.to_string_lossy();
        shortcuts(&self.hidden).ok()?.into_iter().find(|p| {
            let buf = wide(p);
            let name = PCWSTR(buf.as_ptr());
            (!target_path.is_empty()
                && target(name).is_some_and(|s| s.eq_ignore_ascii_case(&target_path)))
                || identity.is_some_and(|id| {
                    shortcut_id(name).is_some_and(|saved| saved.eq_ignore_ascii_case(id))
                })
        })
    }

    fn toggle(
        &self,
        path: &Path,
        pinned: bool,
        identity: Option<&str>,
        title: &str,
    ) -> std::io::Result<()> {
        use std::fs;
        if pinned {
            if path.parent() == Some(&self.local) {
                return fs::remove_file(path);
            }
            if path.parent() != Some(&self.windows) {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            // If Explorer offers no unpin verb, hide its shortcut only in TaskMorph.
            fs::create_dir_all(&self.hidden)?;
            let marker = self
                .hidden
                .join(path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?);
            fs::copy(path, marker)?;
            return Ok(());
        }
        let hidden = self.hidden_link(path, identity);
        if let Some(marker) = &hidden
            && let Some(name) = marker.file_name()
            && self.windows.join(name).is_file()
        {
            return fs::remove_file(marker);
        }
        self.create_shortcut(path, identity, title)?;
        if let Some(marker) = hidden {
            let _ = fs::remove_file(marker);
        }
        Ok(())
    }

    fn create_shortcut(
        &self,
        path: &Path,
        identity: Option<&str>,
        title: &str,
    ) -> std::io::Result<()> {
        use std::fs;
        fs::create_dir_all(&self.local)?;
        let label: String = title
            .chars()
            .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
            .take(80)
            .collect();
        let label = label.trim_matches([' ', '.']);
        let label = if label.is_empty() {
            "Application"
        } else {
            label
        };
        let destination = (1..=999)
            .map(|i| {
                if i == 1 {
                    self.local.join(format!("{label}.lnk"))
                } else {
                    self.local.join(format!("{label} ({i}).lnk"))
                }
            })
            .find(|file| !file.exists())
            .ok_or(std::io::ErrorKind::AlreadyExists)?;
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            if let Some(id) = identity.filter(|id| id.contains('!')) {
                let item: IShellItem = SHCreateItemFromParsingName(
                    &windows::core::HSTRING::from(format!(r"shell:AppsFolder\{id}")),
                    None,
                )?;
                let pidl = SHGetIDListFromObject(&item)?;
                let result = link.SetIDList(pidl);
                CoTaskMemFree(Some(pidl.cast()));
                result?;
                let props: IPropertyStore = link.cast()?;
                let mut value = PROPVARIANT::from(id);
                let result = props.SetValue(&APP_ID, &value);
                let _ = PropVariantClear(&mut value);
                result?;
                props.Commit()?;
            } else {
                if !path.is_absolute() || !path.is_file() {
                    return Err(std::io::ErrorKind::NotFound.into());
                }
                link.SetPath(PCWSTR(wide(path).as_ptr()))?;
                if let Some(parent) = path.parent() {
                    link.SetWorkingDirectory(PCWSTR(wide(parent).as_ptr()))?;
                }
            }
            let file: IPersistFile = link.cast()?;
            let tmp = destination.with_extension(format!("lnk.{}.tmp", std::process::id()));
            if let Err(error) = file.Save(PCWSTR(wide(&tmp).as_ptr()), true) {
                let _ = fs::remove_file(tmp);
                return Err(error.into());
            }
            drop(file);
            drop(link);
            if let Err(e) = fs::rename(&tmp, &destination) {
                let _ = fs::remove_file(tmp);
                return Err(e);
            }
        }
        Ok(())
    }
}

pub fn is_local(path: &Path) -> bool {
    Folders::user().is_ok_and(|f| path.parent() == Some(f.local.as_path()))
}

pub fn toggle(
    path: &Path,
    pinned: bool,
    identity: Option<&str>,
    title: &str,
) -> std::io::Result<()> {
    Folders::user()?.toggle(path, pinned, identity, title)?;
    refresh();
    refresh_slots();
    for hwnd in panels() {
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
    Ok(())
}

pub fn refresh() {
    let Ok(paths) = Folders::user().and_then(|f| f.list()) else {
        return;
    };
    if STATE.with_borrow(|s| s.pins.iter().map(|p| &p.shortcut).eq(paths.iter())) {
        return;
    }
    let pins = load(paths);
    STATE.with_borrow_mut(|s| {
        s.order.clear();
        s.pins = pins;
        s.page = 0;
    });
    for panel in panels() {
        paint::forget(panel);
    }
}

fn load(paths: Vec<PathBuf>) -> Vec<Pin> {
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
            let identity = shortcut_id(path);
            Pin {
                shortcut,
                explorer: identity
                    .as_deref()
                    .is_some_and(|id| id.eq_ignore_ascii_case("Microsoft.Windows.Explorer"))
                    || destination.ends_with(r"\explorer.exe"),
                identity,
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

pub fn app_id(window: HWND) -> Option<String> {
    use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
    use windows::Win32::System::Threading::*;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let result = GetApplicationUserModelId(process, &mut len, Some(PWSTR(buf.as_mut_ptr())));
        let _ = CloseHandle(process);
        result.ok().ok()?;
        Some(String::from_utf16_lossy(
            &buf[..len.checked_sub(1)? as usize],
        ))
    }
}

pub fn executable(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let query = |buf: &mut [u16]| {
            let mut len = buf.len() as u32;
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )?;
            Ok(String::from_utf16_lossy(&buf[..len as usize]).to_lowercase())
        };
        let result: Result<String> = query(&mut buffer).or_else(|e: windows::core::Error| {
            if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() {
                query(&mut vec![0u16; 32768])
            } else {
                Err(e)
            }
        });
        let _ = CloseHandle(process);
        result.ok()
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

pub fn index(pins: &[Pin], hwnd: HWND, path: &str) -> Option<usize> {
    if folder(hwnd) {
        return pins.iter().position(|pin| pin.explorer);
    }
    if let Some(i) = pins.iter().position(|pin| {
        !pin.explorer && !pin.target.is_empty() && pin.target.eq_ignore_ascii_case(path)
    }) {
        return Some(i);
    }
    if !pins
        .iter()
        .any(|pin| !pin.explorer && pin.identity.as_deref().is_some_and(|id| id.contains('!')))
    {
        return None;
    }
    let id = app_id(hwnd)?;
    pins.iter().position(|pin| {
        pin.identity
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case(&id))
    })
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
        let exe = executable(hwnd).unwrap_or_default();
        let index = index(pins, hwnd, &exe).filter(|&i| slots[i] == Action::Pin(i));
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
    fn local_shortcuts_round_trip_without_changing_explorer() {
        let root = std::env::temp_dir().join(format!(
            "taskmorph-shortcuts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dirs = Folders {
            windows: root.join("Windows"),
            local: root.join("Local"),
            hidden: root.join("Local/Hidden"),
        };
        let exe = std::env::current_exe().unwrap();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        }
        std::fs::create_dir_all(&dirs.windows).unwrap();
        let other = dirs.windows.join("desktop.ini");
        std::fs::write(&other, []).unwrap();
        assert!(dirs.list().unwrap().is_empty());
        dirs.toggle(&exe, false, None, "Тест: / Test").unwrap();
        let paths = dirs.list().unwrap();
        assert_eq!(paths.len(), 1);
        assert!(paths[0].starts_with(&dirs.local));
        let target_path = target(PCWSTR(wide(&paths[0]).as_ptr())).unwrap();
        assert!(target_path.eq_ignore_ascii_case(&exe.to_string_lossy()));
        dirs.toggle(&paths[0], true, None, "").unwrap();
        assert!(dirs.list().unwrap().is_empty());

        // Simulate an Explorer pin without touching the actual Windows taskbar.
        dirs.toggle(&exe, false, None, "System").unwrap();
        let original = dirs.windows.join("System.LNK");
        std::fs::rename(dirs.list().unwrap().remove(0), &original).unwrap();
        let before = std::fs::read(&original).unwrap();
        dirs.toggle(&original, true, None, "").unwrap();
        assert!(dirs.list().unwrap().is_empty());
        assert_eq!(std::fs::read(&original).unwrap(), before);
        dirs.toggle(&exe, false, None, "System").unwrap();
        assert_eq!(dirs.list().unwrap(), [original]);
        unsafe {
            CoUninitialize();
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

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
