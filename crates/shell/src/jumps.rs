//! Windows custom destination lists contain groups of serialized Shell links.
use super::*;
use std::io::Read;
use std::path::Path;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{
    IShellLinkW, PropertiesSystem::IPropertyStore, SHCreateMemStream, ShellLink,
};
use windows::core::{GUID, Interface};

pub struct Task {
    pub group: Option<String>,
    pub title: String,
    pub args: String,
    pub packaged: bool,
}

fn filename(id: &str) -> String {
    let mut hash = u64::MAX;
    for unit in id.to_uppercase().encode_utf16() {
        hash ^= u64::from(unit);
        for _ in 0..16 {
            let bit = hash & 1;
            hash >>= 1;
            if bit != 0 {
                hash ^= 0x92c64265d32139a4;
            }
        }
    }
    format!("{hash:x}.customDestinations-ms")
}

pub fn tasks(id: &str, exe: Option<&Path>) -> Vec<Task> {
    let Some(base) = std::env::var_os("APPDATA") else {
        return vec![];
    };
    let path = Path::new(&base)
        .join(r"Microsoft\Windows\Recent\CustomDestinations")
        .join(filename(id));
    let Ok(file) = std::fs::File::open(path) else {
        return vec![];
    };
    let mut bytes = vec![];
    if file.take(4_194_305).read_to_end(&mut bytes).is_err() || bytes.len() > 4_194_304 {
        return vec![];
    }
    parse(&bytes, id, exe).unwrap_or_default()
}

fn read<const N: usize>(stream: &IStream) -> Option<[u8; N]> {
    let mut bytes = [0u8; N];
    let mut count = 0;
    unsafe {
        stream
            .Read(bytes.as_mut_ptr().cast(), N as u32, Some(&mut count))
            .ok()
            .ok()?;
    }
    (count == N as u32).then_some(bytes)
}

fn word(stream: &IStream) -> Option<u32> {
    Some(u32::from_le_bytes(read(stream)?))
}

fn decode(buf: &[u16]) -> Option<String> {
    let end = buf.iter().position(|v| *v == 0)?;
    String::from_utf16(&buf[..end]).ok()
}

// AppsFolder links may carry a namespace prefix before the application ID.
// Use the identity of the selected application for activation, never the link path.
fn packaged_target(id: &str, path: &str, declared: &str) -> bool {
    id.contains('!')
        && declared.eq_ignore_ascii_case(id)
        && path
            .rsplit(['\\', '/'])
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case(id))
}

fn task(link: &IShellLinkW, id: &str, exe: Option<&Path>, category: Option<&str>) -> Option<Task> {
    const TITLE: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
        pid: 2,
    };
    unsafe {
        const ARGUMENTS: PROPERTYKEY = PROPERTYKEY {
            fmtid: GUID::from_u128(0x436f2667_14e2_4feb_b30a_146c53b5b674),
            pid: 100,
        };
        let store: IPropertyStore = link.cast().ok()?;
        let mut path = [0; 32768];
        link.GetPath(&mut path, std::ptr::null_mut(), 0).ok()?;
        let target = decode(&path)?;
        let packaged = id.contains('!')
            && packaged_target(
                id,
                &target,
                &store.GetValue(&pins::APP_ID).ok()?.to_string(),
            );
        if !packaged && !target.eq_ignore_ascii_case(exe?.to_str()?) {
            return None;
        }
        let args = if packaged {
            // Packaged links can expose arguments solely via System.Link.Arguments.
            store.GetValue(&ARGUMENTS).ok()?.to_string()
        } else {
            let mut args = [0; 4096];
            link.GetArguments(&mut args).ok()?;
            decode(&args)?
        };
        let title = store.GetValue(&TITLE).ok()?.to_string();
        if title.trim().is_empty() || title.chars().any(char::is_control) {
            return None;
        }
        Some(Task {
            group: category.map(str::to_owned),
            title,
            packaged,
            args,
        })
    }
}

fn group_name(stream: &IStream) -> Option<String> {
    let count = u16::from_le_bytes(read(stream)?);
    if count > 1024 {
        return None;
    }
    let units: Vec<u16> = (0..count)
        .map(|_| read(stream).map(u16::from_le_bytes))
        .collect::<Option<_>>()?;
    let name = String::from_utf16(&units).ok()?;
    Some(name.trim_end_matches(char::from(0)).trim().to_owned())
}

// Reserve room for commands even when a large custom category comes first.
fn visible(entries: Vec<Task>) -> Vec<Task> {
    let (mut custom, mut commands): (Vec<_>, Vec<_>) =
        entries.into_iter().partition(|t| t.group.is_some());
    commands.truncate(6);
    custom.truncate(8.min(10 - commands.len()));
    custom.extend(commands);
    custom
}

fn parse(data: &[u8], id: &str, exe: Option<&Path>) -> Option<Vec<Task>> {
    let stream = unsafe { SHCreateMemStream(Some(data)) }?;
    if word(&stream)? != 2 {
        return None;
    }
    let groups = word(&stream)?;
    word(&stream)?;
    if groups > 64 {
        return None;
    }
    let mut result = Vec::new();
    let mut budget = 256;
    for _ in 0..groups {
        let kind = word(&stream)?;
        let category = match kind {
            0 => Some(group_name(&stream)?),
            1 | 2 => None,
            _ => return None,
        };
        let count = word(&stream)?;
        if kind != 1 {
            if count > budget {
                return None;
            }
            budget -= count;
            for _ in 0..count {
                // CLSID_ShellLink, in COM stream byte order.
                for expected in [0x21401, 0, 0xc0, 0x46000000] {
                    if word(&stream)? != expected {
                        return None;
                    }
                }
                unsafe {
                    let shortcut: IShellLinkW =
                        CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                    shortcut.cast::<IPersistStream>().ok()?.Load(&stream).ok()?;
                    if let Some(entry) = task(&shortcut, id, exe, category.as_deref()) {
                        result.push(entry);
                    }
                }
            }
        }
        if word(&stream)? != 0xbabffbab {
            return None;
        }
    }
    Some(visible(result))
}

#[test]
fn rejects_incomplete_headers_and_group_end_markers() {
    assert!(parse(&[2, 0, 0, 0, 1, 0, 0, 0], "test", None).is_none());
    let bytes: Vec<u8> = [2u32, 1, 0, 2, 0, 0xbabffbab]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let exe = Path::new("x.exe");
    assert!(parse(&bytes, "test", Some(exe)).unwrap().is_empty());
    assert!(parse(&bytes[..bytes.len() - 1], "test", Some(exe)).is_none());
}

#[test]
fn custom_categories_leave_room_for_later_tasks() {
    let mut list: Vec<_> = (0..15)
        .map(|i| Task {
            packaged: false,
            group: Some("Проекты".into()),
            title: i.to_string(),
            args: String::new(),
        })
        .collect();
    list.push(Task {
        packaged: false,
        group: None,
        title: "Test".into(),
        args: "--test".into(),
    });
    let rows = visible(list);
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[8].args, "--test");
    assert_eq!(rows[7].title, "7");
}

#[test]
fn group_names_use_utf16_code_units() {
    let text: Vec<_> = "Файлы 📁".encode_utf16().collect();
    let buf: Vec<_> = std::iter::once(text.len() as u16)
        .chain(text)
        .flat_map(u16::to_le_bytes)
        .collect();
    let stream = unsafe { SHCreateMemStream(Some(&buf)) }.unwrap();
    assert_eq!(group_name(&stream).as_deref(), Some("Файлы 📁"));
}

#[test]
fn packaged_links_must_belong_to_the_selected_app() {
    let id = "Example.Package_123!App";
    assert!(packaged_target(
        id,
        r"shell:AppsFolder\Example.Package_123!App",
        id
    ));
    assert!(packaged_target(id, id, id));
    assert!(!packaged_target(id, r"shell:AppsFolder\Other_123!App", id));
    assert!(!packaged_target(id, id, "Other_123!App"));
    assert!(!packaged_target(id, "", id));
}
