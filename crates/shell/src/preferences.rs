use super::*;
use windows::Win32::System::Registry::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Search {
    Hidden,
    #[default]
    Icon,
    Box,
    Label,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Items {
    pub search: Search,
    pub tasks: bool,
    pub widgets: bool,
    pub microphone: bool,
}

pub(super) fn number(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(value)
}

impl Default for Items {
    fn default() -> Self {
        Self {
            search: Search::Icon,
            tasks: true,
            widgets: true,
            microphone: false,
        }
    }
}

pub fn read() -> Items {
    let advanced = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
    let search = number(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Search"),
        w!("SearchboxTaskbarMode"),
    );
    Items {
        search: match search {
            Some(0) => Search::Hidden,
            Some(2) => Search::Box,
            Some(3) => Search::Label,
            _ => Search::Icon,
        },
        tasks: number(advanced, w!("ShowTaskViewButton")) != Some(0),
        microphone: microphone_active(),
        widgets: number(advanced, w!("TaskbarDa")) != Some(0),
    }
}

fn microphone_active() -> bool {
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

    // Shell initializes COM before reading preferences. Only query session state.
    unsafe {
        let Ok(audio) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else {
            return false;
        };
        let Ok(devices) = audio.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else {
            return false;
        };
        (0..devices.GetCount().unwrap_or_default()).any(|index| {
            let Ok(sessions) = devices.Item(index)
                .and_then(|device| device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None))
                .and_then(|manager| manager.GetSessionEnumerator())
            else {
                return false;
            };
            (0..sessions.GetCount().unwrap_or_default()).any(|id| {
                sessions.GetSession(id)
                    .and_then(|session| session.GetState())
                    .is_ok_and(|state| state == AudioSessionStateActive)
            })
        })
    }
}