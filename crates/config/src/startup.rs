//! "Start with Windows": the per-user Run key.

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, w};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Where Task Manager and Windows Settings note that an entry is switched off.
const APPROVED: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("TaskMorph");

fn command() -> String {
    let exe = common::shell_path();
    format!("\"{}\"", exe.display())
}

/// Whether this very file starts with Windows.
pub fn is_on() -> bool {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let len = (size as usize / 2).saturating_sub(1).min(text.len());
    read == ERROR_SUCCESS
        && String::from_utf16_lossy(&text[..len]).eq_ignore_ascii_case(&command())
        && !switched_off()
}

fn switched_off() -> bool {
    let mut state = [0u8; 12];
    let mut size = state.len() as u32;
    let out = Some(state.as_mut_ptr().cast());
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            APPROVED,
            NAME,
            RRF_RT_REG_BINARY,
            None,
            out,
            Some(&mut size),
        )
    };
    read == ERROR_SUCCESS && state[0] & 1 == 1
}

pub fn set(on: bool) -> Result<(), String> {
    let done = |e: WIN32_ERROR| match e {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(crate::i18n::tr(crate::i18n::keys::START_ERROR)
            .replace("{error}", &e.to_hresult().message().to_string())),
    };
    unsafe {
        // The switch in Task Manager would otherwise win.
        done(RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, NAME))?;
        if !on {
            return done(RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME));
        }
        let text = HSTRING::from(command());
        let bytes = (text.len() as u32 + 1) * 2;
        done(RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            REG_SZ.0,
            Some(text.as_ptr().cast()),
            bytes,
        ))
    }
}
