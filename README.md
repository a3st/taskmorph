<p align="center"><img src="public/mark.svg" alt="TaskMorph" width="72"></p>

<h1 align="center">TaskMorph</h1>

<p align="center">
  A customizable taskbar for Windows 11<br>
  <strong>0.9.0 · Windows 11 x64 · Rust</strong>
</p>

<p align="center">
  <strong>English</strong> · <a href="README.ru-RU.md">Русский</a>
</p>

TaskMorph hides the Explorer taskbar while it runs. The bar includes Start, pinned and running apps, the system tray, the input language switcher and the clock.

## Layouts

| Mode | Arrangement |
| --- | --- |
| Compact | The widget, apps and tray share one centered island. |
| Split | The widget, apps and tray occupy separate islands. |
| Full width | The bar spans the screen between the side margins. |

## Quick start

Place all three files from the same build in a writable folder.

- **taskmorph-shell.exe** starts the taskbar.
- **taskmorph-guard.exe** starts automatically with Shell and restores the Windows taskbar when Shell exits.
- **taskmorph-config.exe** opens appearance and startup settings.

Open PowerShell in that folder and run each command separately.

```powershell
# Start the taskbar
.\taskmorph-shell.exe

# Open settings
.\taskmorph-shell.exe --settings

# Exit Shell and restore the Windows taskbar
.\taskmorph-shell.exe --exit
```

## Settings

Click **Apply** to save `config.json` next to the executables and refresh the panels on all monitors. If Shell is closed, it loads the settings at next launch. Closing the editor discards unsaved edits.

For a single island, set `mode` to `content_fit` and `content_fit.layout` to `compact`. The [default file](crates/common/src/default_config.json) documents size ranges, colors, opacity and border settings. Comments and trailing commas are supported.

After manual edits, reload the file in the editor and click **Apply**. Applying a reset backs up the previous file as `config.old.json`.

## Build from source

Install Git, stable Rust for MSVC x64, Visual Studio Build Tools with C++ and the Windows SDK. Run these commands from the repository root.

```powershell
cargo test --workspace --locked
cargo build --workspace --release --locked
.\target\release\taskmorph-shell.exe
```

All three executables are built in `target/release/`.

[Shell + Guard](crates/shell/) · [Settings](crates/config/) · [Shared types and configuration](crates/common/) · [GitLab Pages](public/index.html)
