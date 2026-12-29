use common::config::*;
use std::path::Path;
fn default_text() -> String {
    DEFAULT_TEXT.replace("\r\n", "\n").replace('\n', "\r\n")
}

/// Creates the documented default file if there is none. Never overwrites.
pub fn ensure_exists(path: &Path) -> std::io::Result<bool> {
    use std::io::Write;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut f) => f.write_all(default_text().as_bytes()).map(|()| true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Replaces the file in one step, so that nobody ever reads half of it.
fn replace(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| {
        crate::i18n::tr(crate::i18n::keys::WRITE_ERROR).replace("{error}", &e.to_string())
    })?;
    let mut result = std::fs::rename(&tmp, path);
    for delay in [5, 10, 20, 40, 80] {
        if result.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(delay));
        result = std::fs::rename(&tmp, path);
    }
    // A reader may share writes but forbid replacing the directory entry.
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        if !matches!(e.raw_os_error(), Some(32 | 5)) {
            return Err(e.to_string());
        }
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Puts the default file back. The old one is kept as `config.old.json`.
pub fn restore_defaults(path: &Path, text: &str) -> Result<Config, String> {
    let checked = parse(text)?;
    if path.exists() {
        std::fs::copy(path, path.with_extension("old.json")).map_err(|e| e.to_string())?;
    }
    replace(path, text)?;
    Ok(checked)
}

/// One changed setting: where it is, and its new value as JSON text.
pub type Edit = (Vec<&'static str>, Input);

/// Changes single values in the file on disk and keeps the rest of it.
pub fn save(path: &Path, edits: &[Edit]) -> Result<Config, String> {
    let old = read(path)?;
    let new = edits
        .iter()
        .try_fold(old.clone(), |text, (at, value)| set(&text, at, value))?;
    let config = parse(&new)?;
    if new != old {
        replace(path, &new)?;
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saving_edits_the_file_in_place() {
        let dir = std::env::temp_dir().join(format!("taskmorph-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE_NAME);
        assert!(ensure_exists(&path).unwrap());
        let edits = [
            (vec!["margins", "bottom"], Input::Number("20".into())),
            (
                vec!["border", "color"],
                Input::String("#112233".into()),
            ),
            (vec!["run_admin"], Input::Bool(true)),
        ];
        let c = save(&path, &edits).unwrap();
        assert_eq!(c, load(&path).unwrap());
        assert!(c.run_admin);
        assert_eq!(
            (c.primary.margin_edge, c.primary.border_color),
            (20.0, Color::Rgba(0x112233ff))
        );
        let text = read(&path).unwrap();
        assert!(
            text.contains("// Ask Windows") && !text.replace("\r\n", "").contains('\n'),
            "{text}"
        );
        // Nothing is written that could not be read again.
        assert!(
            save(
                &path,
                &[(vec!["corner_radius"], Input::Number("-1".into()))]
            )
            .is_err()
        );
        assert_eq!(read(&path).unwrap(), text);

        // Someone reads the file with a lock that forbids replacing it.
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ_WRITE: u32 = 3;
        let open = || {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(SHARE_READ_WRITE)
                .open(&path)
                .unwrap()
        };
        let lock = open();
        assert!(
            save(
                &path,
                &[(vec!["corner_radius"], Input::Number("3".into()))]
            )
            .is_ok()
        );
        drop(lock);
        assert_eq!(load(&path).unwrap().primary.radius, 3.0);
        assert!(!path.with_extension("json.tmp").exists());
        restore_defaults(&path, &default_text()).unwrap();
        assert_eq!(load(&path).unwrap(), Config::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
