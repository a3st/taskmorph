//! Application commands for running windows and idle shortcuts.
use super::*;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, Interface, PCSTR};

// Explorer extensions can populate submenus lazily or draw owner-drawn entries.
thread_local! {
    static ACTIVE: RefCell<Option<(HWND, IContextMenu)>> = const { RefCell::new(None) };
}

pub fn forward(panel: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let (owner, context) = ACTIVE.with_borrow(Clone::clone)?;
    if owner != panel {
        return None;
    }
    unsafe {
        if let Ok(handler) = context.cast::<IContextMenu3>() {
            let mut result = LRESULT(0);
            handler
                .HandleMenuMsg2(msg, wp, lp, Some(&mut result))
                .ok()?;
            return Some(result);
        }
        let handler = context.cast::<IContextMenu2>().ok()?;
        handler.HandleMenuMsg(msg, wp, lp).ok()?;
        Some(LRESULT(0))
    }
}

pub(super) const TASK: u32 = 3;
pub(super) const OPEN: u32 = 1;
pub(super) const LOCAL_PIN: u32 = 2;
pub(super) const RECENT: u32 = 20;
pub(super) const SHELL_FIRST: u32 = 100;
const SHELL_LAST: u32 = 0x6fff;

fn append(menu: HMENU, id: u32, text: &str) {
    unsafe {
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            id as usize,
            &HSTRING::from(text.replace('&', "&&")),
        );
    }
}

fn explicit_id(window: HWND, path: &Path) -> Option<String> {
    use windows::Win32::System::Com::StructuredStorage::*;
    use windows::Win32::UI::Shell::PropertiesSystem::*;
    unsafe {
        if !window.is_invalid()
            && let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(window)
            && let Ok(mut value) = store.GetValue(&pins::APP_ID)
        {
            let text = PropVariantToStringAlloc(&value);
            let _ = PropVariantClear(&mut value);
            if let Ok(text) = text {
                let name = text.to_string();
                CoTaskMemFree(Some(text.0.cast()));
                if let Ok(id) = name
                    && !id.is_empty()
                {
                    return Some(id);
                }
            }
        }
        let item: IShellItem2 =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let text = item.GetString(&pins::APP_ID).ok()?;
        let name = text.to_string();
        CoTaskMemFree(Some(text.0.cast()));
        name.ok().filter(|id| !id.is_empty())
    }
}

fn recent(id: &str) -> Vec<(String, IShellItem)> {
    unsafe {
        let Ok(lists) = CoCreateInstance::<_, IApplicationDocumentLists>(
            &ApplicationDocumentLists,
            None,
            CLSCTX_ALL,
        ) else {
            return vec![];
        };
        let Ok(items) = lists
            .SetAppID(&HSTRING::from(id))
            .and_then(|_| lists.GetList::<Common::IObjectArray>(ADLT_RECENT, 10))
        else {
            return vec![];
        };
        (0..items.GetCount().unwrap_or(0).min(10))
            .filter_map(|i| {
                let item: IShellItem = items.GetAt(i).ok()?;
                let label = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
                let name = label.to_string();
                CoTaskMemFree(Some(label.0.cast()));
                Some((name.ok()?, item))
            })
            .collect()
    }
}

fn open_item(panel: HWND, item: &IShellItem) {
    unsafe {
        if let Ok(id) = SHGetIDListFromObject(item) {
            let mut info = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                hwnd: panel,
                fMask: SEE_MASK_IDLIST,
                lpIDList: id.cast(),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            let _ = ShellExecuteExW(&mut info);
            CoTaskMemFree(Some(id.cast()));
        }
    }
}

fn shell_menu(path: &Path) -> Option<(HMENU, IContextMenu)> {
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let context: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject).ok()?;
        let sub = CreatePopupMenu().ok()?;
        if context
            .QueryContextMenu(
                sub,
                0,
                SHELL_FIRST,
                SHELL_LAST,
                CMF_NORMAL | CMF_EXTENDEDVERBS,
            )
            .is_err()
            || GetMenuItemCount(Some(sub)) <= 0
        {
            let _ = DestroyMenu(sub);
            return None;
        }
        Some((sub, context))
    }
}

// Use only verbs actually advertised by the Shell for this item.
fn pin_command(context: &IContextMenu, sub: HMENU, pinned: bool) -> Option<u32> {
    let expected = if pinned { "taskbarunpin" } else { "taskbarpin" };
    unsafe {
        (0..GetMenuItemCount(Some(sub))).find_map(|pos| {
            let id = GetMenuItemID(sub, pos);
            if !(SHELL_FIRST..=SHELL_LAST).contains(&id)
                || GetMenuState(sub, id, MF_BYCOMMAND) & (MF_DISABLED | MF_GRAYED).0 != 0
            {
                return None;
            }
            let mut verb = [0u16; 128];
            if context
                .GetCommandString(
                    (id - SHELL_FIRST) as usize,
                    GCS_VERBW,
                    None,
                    windows::core::PSTR(verb.as_mut_ptr().cast()),
                    verb.len() as u32,
                )
                .is_ok()
            {
                let len = verb.iter().position(|&c| c == 0)?;
                if String::from_utf16_lossy(&verb[..len]).eq_ignore_ascii_case(expected) {
                    return Some(id);
                }
            }
            // Some Explorer extensions only publish the localized menu label.
            let mut buf = [0u16; 128];
            let n = GetMenuStringW(sub, id, Some(&mut buf), MF_BYCOMMAND).max(0);
            let name = String::from_utf16_lossy(&buf[..n as usize])
                .replace('&', "")
                .to_lowercase();
            let matches = i18n::is_pin_label(&name, pinned);
            matches.then_some(id)
        })
    }
}

fn app_name(path: &Path) -> Option<String> {
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let label = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let value = label.to_string();
        CoTaskMemFree(Some(label.0.cast()));
        let mut title = value.ok()?;
        if let Some((stem, ext)) = title.rsplit_once('.')
            && (ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("lnk"))
        {
            title.truncate(stem.len());
        }
        let mut chars = title.chars();
        let first = chars.next()?;
        if title.chars().all(|c| c.is_ascii_lowercase()) {
            return Some(format!("{}{}", first.to_ascii_uppercase(), chars.as_str()));
        }
        Some(title)
    }
}

fn activate(id: &str, args: &str) -> Result<()> {
    unsafe {
        let manager: IApplicationActivationManager =
            CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
        manager.ActivateApplication(&HSTRING::from(id), &HSTRING::from(args), AO_NONE)?;
        Ok(())
    }
}

pub fn show(panel: HWND, action: Action, point: POINT) {
    let (window, pinned, path) = match action {
        Action::Window(window) => {
            let exe = pins::executable(window).unwrap_or_default();
            let shortcut = STATE.with_borrow(|s| {
                pins::index(&s.pins, window, &exe).map(|i| s.pins[i].shortcut.clone())
            });
            (
                window,
                shortcut.is_some(),
                shortcut.unwrap_or_else(|| PathBuf::from(exe)),
            )
        }
        Action::Pin(i) => {
            let Some(path) = STATE.with_borrow(|s| s.pins.get(i).map(|p| p.shortcut.clone()))
            else {
                return;
            };
            (HWND::default(), true, path)
        }
        _ => return,
    };
    unsafe {
        let mut identities = Vec::new();
        let packaged = (!window.is_invalid())
            .then(|| pins::app_id(window))
            .flatten();
        if path.ends_with("explorer.exe") || (!window.is_invalid() && pins::folder(window)) {
            identities.push("Microsoft.Windows.Explorer".to_owned());
        } else {
            identities.extend(explicit_id(window, &path));
            if let Some(process_id) = packaged.clone()
                && !identities
                    .iter()
                    .any(|id| id.eq_ignore_ascii_case(&process_id))
            {
                identities.push(process_id);
            }
        }
        let exe = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            pins::target(PCWSTR(HSTRING::from(path.as_os_str()).as_ptr())).map(PathBuf::from)
        } else {
            Some(path.clone())
        };
        let exe = exe
            .filter(|file| {
                file.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
            })
            .or_else(|| {
                (!window.is_invalid())
                    .then(|| pins::executable(window))
                    .flatten()
                    .map(PathBuf::from)
            });
        let mut tasks = Vec::new();
        let mut id = identities.first();
        for identity in &identities {
            let entries = jumps::tasks(identity, exe.as_deref());
            if !entries.is_empty() {
                tasks = entries;
                id = Some(identity);
                break;
            }
        }
        let id = id.map(String::as_str);
        let extended = GetKeyState(VK_SHIFT.0 as i32) < 0;
        let docs = if tasks.iter().any(|task| task.group.is_some()) {
            Vec::new()
        } else {
            id.map_or_else(Vec::new, recent)
        };
        let Ok(menu) = CreatePopupMenu() else { return };
        if !docs.is_empty() {
            menu_style::heading(menu, tr(k::RECENT));
            for (i, (name, _)) in docs.iter().take(8.min(10 - tasks.len())).enumerate() {
                append(menu, RECENT + i as u32, name);
            }
        }
        let mut previous_group = None;
        for (i, task) in tasks.iter().enumerate() {
            let group = task
                .group
                .as_deref()
                .filter(|name| !name.is_empty())
                .unwrap_or(tr(k::TASKS));
            if previous_group != Some(group) {
                menu_style::heading(menu, group);
                previous_group = Some(group);
            }
            append(menu, TASK + i as u32, &task.title);
        }
        if !docs.is_empty() || !tasks.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let display = app_name(&path);
        let title =
            if path.ends_with("explorer.exe") || (!window.is_invalid() && pins::folder(window)) {
                tr(k::FILE_EXPLORER)
            } else {
                display
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&name)
            };
        if !path.as_os_str().is_empty() || id.is_some_and(|id| id.contains('!')) {
            append(
                menu,
                OPEN,
                if title.is_empty() {
                    tr(k::PROGRAM)
                } else {
                    title
                },
            );
        }
        // Keep extensions in the Shift menu. Local shortcuts always belong to TaskMorph.
        let local = pins::is_local(&path);
        let mut native_pin = None;
        let mut detached = None;
        let context = (!path.as_os_str().is_empty())
            .then(|| shell_menu(&path))
            .flatten()
            .and_then(|(sub, context)| {
                let title = i18n::wide(k::WINDOWS_MENU);
                if !local {
                    native_pin = pin_command(&context, sub, pinned);
                }
                if !extended {
                    detached = Some(sub);
                    return Some(context);
                }
                if AppendMenuW(menu, MF_POPUP, sub.0 as usize, title).is_err() {
                    let _ = DestroyMenu(sub);
                    return None;
                }
                Some(context)
            });
        let pin_label = tr(if pinned { k::UNPIN } else { k::PIN });
        append(menu, native_pin.unwrap_or(LOCAL_PIN), pin_label);
        let previous = ACTIVE.replace(context.clone().filter(|_| extended).map(|ctx| (panel, ctx)));
        // A pinned shortcut may define a profile or package icon distinct
        // from the generic host window. Keep a private copy during tracking.
        let icon = STATE
            .with_borrow(|s| {
                s.pins
                    .iter()
                    .find(|p| p.shortcut == path)
                    .and_then(|pin| CopyIcon(pin.icon).ok())
            })
            .or_else(|| {
                (!window.is_invalid())
                    .then(|| CopyIcon(explorer::icon(window)).ok())
                    .flatten()
            });
        let cmd = explorer::window_menu(panel, window, point, menu, icon, extended, pinned);
        if let Some(icon) = icon {
            let _ = DestroyIcon(icon);
        }
        ACTIVE.set(previous);
        if (SHELL_FIRST..=SHELL_LAST).contains(&cmd)
            && let Some(context) = context
        {
            let info = CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd: panel,
                lpVerb: PCSTR((cmd - SHELL_FIRST) as usize as _),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            let invoked = context.InvokeCommand(&info);
            if let Err(error) = invoked {
                MessageBoxW(
                    Some(panel),
                    &HSTRING::from(error.to_string()),
                    w!("TaskMorph"),
                    MB_ICONERROR,
                );
            }
        }
        if let Some(sub) = detached {
            let _ = DestroyMenu(sub);
        }
        let _ = DestroyMenu(menu);
        let app_identity = id;
        match cmd {
            LOCAL_PIN => {
                if let Err(err) =
                    pins::toggle(&path, pinned, packaged.as_deref().or(app_identity), title)
                {
                    MessageBoxW(
                        Some(panel),
                        &HSTRING::from(err.to_string()),
                        w!("TaskMorph"),
                        MB_ICONERROR,
                    );
                }
            }
            OPEN => {
                ShellExecuteW(
                    Some(panel),
                    None,
                    &HSTRING::from(path.as_os_str()),
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
            }
            id if (TASK..RECENT).contains(&id) => {
                if let Some(task) = tasks.get((id - TASK) as usize) {
                    let launched = if task.packaged {
                        app_identity.is_some_and(|id| activate(id, &task.args).is_ok())
                    } else if let Some(file) = exe {
                        let result = ShellExecuteW(
                            Some(panel),
                            None,
                            &HSTRING::from(file.as_os_str()),
                            &HSTRING::from(&task.args),
                            None,
                            SW_SHOWNORMAL,
                        );
                        result.0 as usize > 32
                    } else {
                        false
                    };
                    if !launched {
                        MessageBoxW(
                            Some(panel),
                            &HSTRING::from(&task.title),
                            w!("TaskMorph"),
                            MB_ICONERROR,
                        );
                    }
                }
            }
            id if (RECENT..SHELL_FIRST).contains(&id) => {
                if let Some((_, item)) = docs.get((id - RECENT) as usize) {
                    open_item(panel, item);
                }
            }
            _ => {}
        }
    }
}
