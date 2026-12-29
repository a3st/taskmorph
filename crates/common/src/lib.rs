pub mod config;
pub mod i18n;
pub mod dwm;
use windows_core::{PCWSTR, w};
pub const HOST_CLASS: PCWSTR = w!("Windows.UI.Composition.DesktopWindowContentBridge");

pub const SHELL_CLASS: PCWSTR = w!("TaskMorph.Shell");
pub const APPLY: u32 = 0x8000 + 0x334;

pub fn shell_path() -> std::path::PathBuf {
    config::app_dir().join("taskmorph-shell.exe")
}

pub fn settings_path() -> std::path::PathBuf {
    config::app_dir().join("taskmorph-config.exe")
}
