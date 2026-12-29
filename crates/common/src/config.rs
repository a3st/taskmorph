//! `config.json`: typed settings, validation, and creation of the documented default file.

pub use jsonc_parser::cst::CstInputValue as Input;
use jsonc_parser::{ParseOptions, cst::CstRootNode, parse_to_ast};
use jsonc_parser::ast::{Object, Value};
use std::path::{Path, PathBuf};

const JSONC: ParseOptions = ParseOptions {
    allow_comments: true,
    allow_trailing_commas: true,
    allow_loose_object_property_names: false,
    allow_missing_commas: false,
    allow_single_quoted_strings: false,
    allow_hexadecimal_numbers: false,
    allow_unary_plus_numbers: false,
    allow_bare_decimal_point_numbers: false,
    allow_non_finite_numbers: false,
    allow_extended_string_escapes: false,
};

fn parse_jsonc(text: &str) -> Result<Value<'_>, String> {
    let source = text.trim_start_matches('\u{feff}');
    let parsed = parse_to_ast(source, &Default::default(), &JSONC).map_err(|e| {
        format!(
            "line {}, column {}: {}",
            e.line_display(),
            e.column_display(),
            e.kind()
        )
    })?;
    let value = parsed.value.ok_or("empty configuration")?;
    // Reject ambiguous keys before reading or editing a setting.
    let mut pending = vec![&value];
    while let Some(node) = pending.pop() {
        match node {
            Value::Object(object) => {
                let mut keys = std::collections::HashSet::new();
                for prop in &object.properties {
                    if !keys.insert(prop.name.as_str()) {
                        return Err(format!("duplicate key: {}", prop.name.as_str()));
                    }
                    pending.push(&prop.value);
                }
            }
            Value::Array(array) => pending.extend(&array.elements),
            _ => {}
        }
    }
    Ok(value)
}

/// Edit the concrete syntax tree so unchanged comments and whitespace survive.
pub fn set(text: &str, path: &[&str], value: &Input) -> Result<String, String> {
    let (key, parents) = path.split_last().ok_or("empty setting path")?;
    let source = text.trim_start_matches('\u{feff}');
    let bom = &text[..text.len() - source.len()];
    let doc = CstRootNode::parse(source, &JSONC).map_err(|e| e.to_string())?;
    let mut object = doc.object_value().ok_or("expected an object")?;
    for name in parents {
        object = object
            .object_value_or_create(name)
            .ok_or_else(|| format!("{name} must be an object"))?;
    }
    if let Some(prop) = object.get(key) {
        prop.set_value(value.clone());
    } else {
        object.append(key, value.clone());
    }
    Ok(format!("{bom}{doc}"))
}

pub const FILE_NAME: &str = "config.json";
pub const DEFAULT_TEXT: &str = include_str!("default_config.json");

pub const MAX_PADDING: f32 = 64.0;
pub const MAX_GAP: f32 = 200.0;
/// Above and below the bar.
pub const MAX_MARGIN: f32 = 200.0;
/// Left and right of it.
pub const MAX_SIDE: f32 = 1000.0;
pub const MAX_RADIUS: f32 = 64.0;
pub const MAX_TRIM: f32 = 8.0;
pub const MAX_BORDER: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Compact,
    Split,
    FullWidth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Auto,
    Acrylic,
    Solid,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Auto,
    Accent,
    /// 0xRRGGBBAA
    Rgba(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Off,
    Info,
    Debug,
}

/// How one taskbar looks. All sizes are in device-independent pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub mode: Mode,
    pub padding: f32,
    pub gap: f32,
    pub margin_edge: f32,
    pub margin_left: f32,
    pub margin_right: f32,
    pub margin_top: f32,
    pub radius: f32,
    pub trim: f32,
    pub reserve_work_area: bool,
    pub style: Style,
    pub color: Color,
    /// `None` = automatic.
    pub opacity: Option<f32>,
    pub border_width: f32,
    pub border_color: Color,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            mode: Mode::Split,
            padding: 8.0,
            gap: 12.0,
            margin_edge: 8.0,
            margin_left: 12.0,
            margin_right: 12.0,
            margin_top: 6.0,
            radius: 14.0,
            trim: 2.0,
            reserve_work_area: true,
            style: Style::Auto,
            color: Color::Auto,
            opacity: None,
            border_width: 1.0,
            border_color: Color::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub enabled: bool,
    pub run_admin: bool,
    pub language: &'static str,
    pub primary: Look,
    /// Equal to `primary` unless `override_secondary`.
    pub secondary: Look,
    pub override_secondary: bool,
    pub primary_only: bool,
    /// Hide explorer's own background, which takes a DLL inside explorer.
    pub deep_transparency: bool,
    pub hide_tray_icon: bool,
    pub log: LogLevel,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            run_admin: false,
            language: "system",
            primary: Look::default(),
            secondary: Look::default(),
            override_secondary: false,
            primary_only: false,
            deep_transparency: false,
            hide_tray_icon: false,
            log: LogLevel::Info,
        }
    }
}

impl Config {
    pub fn look(&self, primary: bool) -> &Look {
        if primary {
            &self.primary
        } else {
            &self.secondary
        }
    }
}

/// Reads known keys out of one object. Leftovers are typos and get reported.
struct Section<'a> {
    path: String,
    fields: Object<'a>,
}

impl<'a> Section<'a> {
    fn new(path: String, value: Value<'a>) -> Result<Self, String> {
        match value {
            Value::Object(fields) => Ok(Self { path, fields }),
            _ => Err(format!(
                "{} must be an object {{ ... }}",
                if path.is_empty() { "the file" } else { &path }
            )),
        }
    }

    fn name(&self, key: &str) -> String {
        if self.path.is_empty() {
            format!("\"{key}\"")
        } else {
            format!("\"{}.{key}\"", self.path)
        }
    }

    fn take(&mut self, key: &str) -> Option<Value<'a>> {
        self.fields.take(key).map(|property| property.value)
    }

    fn child(&mut self, key: &str) -> Result<Option<Section<'a>>, String> {
        let path = if self.path.is_empty() {
            key.into()
        } else {
            format!("{}.{key}", self.path)
        };
        self.take(key).map(|v| Section::new(path, v)).transpose()
    }

    fn boolean(&mut self, key: &str, out: &mut bool) -> Result<(), String> {
        match self.take(key) {
            None => Ok(()),
            Some(Value::BooleanLit(b)) => {
                *out = b.value;
                Ok(())
            }
            Some(_) => Err(format!("{} must be true or false", self.name(key))),
        }
    }

    fn number(&mut self, key: &str, max: f32, out: &mut f32) -> Result<(), String> {
        match self.take(key) {
            None => Ok(()),
            Some(Value::NumberLit(lit))
                if let Ok(n) = lit.value.parse::<f64>()
                    && (0.0..=f64::from(max)).contains(&n) =>
            {
                *out = n as f32;
                Ok(())
            }
            Some(_) => Err(format!(
                "{} must be a number from 0 to {max}",
                self.name(key)
            )),
        }
    }

    fn choice<T: Copy>(
        &mut self,
        key: &str,
        options: &[(&str, T)],
        out: &mut T,
    ) -> Result<(), String> {
        let Some(value) = self.take(key) else {
            return Ok(());
        };
        if let Some(s) = value.as_string_lit()
            && let Some((_, v)) = options
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&s.value))
        {
            *out = *v;
            return Ok(());
        }
        let names: Vec<_> = options.iter().map(|(n, _)| format!("\"{n}\"")).collect();
        Err(format!(
            "{} must be one of {}",
            self.name(key),
            names.join(", ")
        ))
    }

    fn color(&mut self, key: &str, out: &mut Color) -> Result<(), String> {
        let Some(value) = self.take(key) else {
            return Ok(());
        };
        let parsed = match value.as_string_lit().map(|lit| lit.value.as_ref()) {
            Some(s) if s.eq_ignore_ascii_case("auto") => Some(Color::Auto),
            Some(s) if s.eq_ignore_ascii_case("accent") => Some(Color::Accent),
            Some(s) => parse_hex(s).map(Color::Rgba),
            _ => None,
        };
        *out = parsed.ok_or_else(|| {
            format!(
                "{} must be \"auto\", \"accent\", \"#RRGGBB\" or \"#RRGGBBAA\"",
                self.name(key)
            )
        })?;
        Ok(())
    }

    fn finish(self) -> Result<(), String> {
        match self.fields.properties.first() {
            None => Ok(()),
            Some(prop) => Err(format!("unknown setting {}", self.name(prop.name.as_str()))),
        }
    }
}

pub fn parse_hex(s: &str) -> Option<u32> {
    let hex = s.strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(n << 8 | 0xff),
        8 => Some(n),
        _ => None,
    }
}

/// Reads the settings that can differ per monitor. `split` is the layout to use once the mode is
/// "content_fit", which matters when only one of the two is overridden.
fn read_look(root: &mut Section, look: &mut Look, split: &mut bool) -> Result<(), String> {
    let mut full_width = look.mode == Mode::FullWidth;
    root.choice(
        "mode",
        &[("content_fit", false), ("full_width", true)],
        &mut full_width,
    )?;
    if let Some(mut s) = root.child("content_fit")? {
        s.choice("layout", &[("compact", false), ("split", true)], split)?;
        s.number("padding", MAX_PADDING, &mut look.padding)?;
        s.number("gap", MAX_GAP, &mut look.gap)?;
        s.finish()?;
    }
    look.mode = match (full_width, *split) {
        (true, _) => Mode::FullWidth,
        (_, true) => Mode::Split,
        _ => Mode::Compact,
    };
    if let Some(mut s) = root.child("margins")? {
        s.number("bottom", MAX_MARGIN, &mut look.margin_edge)?;
        let mut sides = f32::NAN;
        s.number("sides", MAX_SIDE, &mut sides)?;
        if !sides.is_nan() {
            (look.margin_left, look.margin_right) = (sides, sides);
        }
        s.number("left", MAX_SIDE, &mut look.margin_left)?;
        s.number("right", MAX_SIDE, &mut look.margin_right)?;
        s.number("top", MAX_MARGIN, &mut look.margin_top)?;
        s.finish()?;
    }
    root.number("corner_radius", MAX_RADIUS, &mut look.radius)?;
    root.number("vertical_trim", MAX_TRIM, &mut look.trim)?;
    root.boolean("reserve_work_area", &mut look.reserve_work_area)?;
    if let Some(mut s) = root.child("background")? {
        let styles = [
            ("auto", Style::Auto),
            ("acrylic", Style::Acrylic),
            ("solid", Style::Solid),
            ("none", Style::None),
        ];
        s.choice("style", &styles, &mut look.style)?;
        s.color("color", &mut look.color)?;
        match s.take("opacity") {
            None => {}
            Some(Value::StringLit(v)) if v.value.eq_ignore_ascii_case("auto") => {
                look.opacity = None
            }
            Some(Value::NumberLit(lit))
                if let Ok(n) = lit.value.parse::<f64>()
                    && (0.0..=1.0).contains(&n) =>
            {
                look.opacity = Some(n as f32)
            }
            Some(_) => {
                return Err(format!(
                    "{} must be \"auto\" or a number from 0 to 1",
                    s.name("opacity")
                ));
            }
        }
        s.finish()?;
    }
    if let Some(mut s) = root.child("border")? {
        s.number("width", MAX_BORDER, &mut look.border_width)?;
        s.color("color", &mut look.border_color)?;
        s.finish()?;
    }
    Ok(())
}

/// Missing settings keep their defaults. Unknown or invalid ones are errors.
pub fn parse(text: &str) -> Result<Config, String> {
    let mut c = Config::default();
    let mut root = Section::new(String::new(), parse_jsonc(text)?)?;

    // Accept legacy switches without disabling the shell or splitting monitor settings.
    let mut legacy_enabled = true;
    root.boolean("enabled", &mut legacy_enabled)?;
    root.boolean("run_admin", &mut c.run_admin)?;
    root.choice(
        "language",
        &[("system", "system"), ("ru-RU", "ru-RU"), ("en-US", "en-US")],
        &mut c.language,
    )?;
    let mut split = true;
    read_look(&mut root, &mut c.primary, &mut split)?;
    c.secondary = c.primary;
    if let Some(mut s) = root.child("secondary")? {
        s.boolean("override", &mut c.override_secondary)?;
        let mut look = c.primary;
        // Read even when it is not used, so that mistakes are found.
        read_look(&mut s, &mut look, &mut split)?;
        s.finish()?;
        if c.override_secondary {
            c.secondary = look;
        }
    }
    root.choice(
        "monitors",
        &[("all", false), ("primary", true)],
        &mut c.primary_only,
    )?;
    c.primary_only = false;
    c.override_secondary = false;
    c.secondary = c.primary;
    root.boolean("deep_transparency", &mut c.deep_transparency)?;
    root.boolean("hide_tray_icon", &mut c.hide_tray_icon)?;
    let levels = [
        ("off", LogLevel::Off),
        ("info", LogLevel::Info),
        ("debug", LogLevel::Debug),
    ];
    root.choice("log", &levels, &mut c.log)?;
    root.finish()?;
    Ok(c)
}

/// The folder that holds the executable, its config and its log.
pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn path() -> PathBuf {
    app_dir().join(FILE_NAME)
}

pub fn read(path: &Path) -> Result<String, String> {
    decode(&std::fs::read(path).map_err(|e| format!("cannot read the file: {e}"))?)
}

pub fn load(path: &Path) -> Result<Config, String> {
    parse(&read(path)?)
}

/// UTF-8, or UTF-16 with a byte order mark (PowerShell and old Notepad write that).
fn decode(bytes: &[u8]) -> Result<String, String> {
    let units = |f: fn([u8; 2]) -> u16| {
        bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f(*b))
            .collect::<Vec<_>>()
    };
    match bytes {
        [0xff, 0xfe, ..] => Ok(String::from_utf16_lossy(&units(u16::from_le_bytes))),
        [0xfe, 0xff, ..] => Ok(String::from_utf16_lossy(&units(u16::from_be_bytes))),
        _ => std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| "the file is not UTF-8 text".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_matches_default_values() {
        assert_eq!(parse(DEFAULT_TEXT).unwrap(), Config::default());
        assert_eq!(parse("{}").unwrap(), Config::default());
    }

    #[test]
    fn reads_every_kind_of_setting() {
        let c = parse(
            r##"{"mode":"full_width","margins":{"bottom":20},"border":{"color":"#11223344","width":2},
                "background":{"style":"solid","color":"#ABCDEF","opacity":0.5},"monitors":"primary","deep_transparency":true}"##,
        )
        .unwrap();
        let look = c.primary;
        assert_eq!(look, c.secondary);
        assert_eq!(look.mode, Mode::FullWidth);
        assert_eq!(look.margin_edge, 20.0);
        assert_eq!(look.border_color, Color::Rgba(0x11223344));
        assert_eq!(look.color, Color::Rgba(0xABCDEFFF));
        assert_eq!(look.opacity, Some(0.5));
        assert!(!c.primary_only && c.deep_transparency);
    }

    #[test]
    fn rejects_typos_and_bad_values() {
        for (text, needle) in [
            (r#"{"corner_raduis": 3}"#, "corner_raduis"),
            (r#"{"margins": {"bottom": -1}}"#, "margins.bottom"),
            (r#"{"margins": 4}"#, "margins"),
            (r#"{"corner_radius": "x"}"#, "corner_radius"),
            (r#"{"border": {"color": "red"}}"#, "border.color"),
            (r##"{"border": {"color": "#+12345"}}"##, "border.color"),
            (r#"{"mode": "tiny"}"#, "content_fit"),
            (
                r#"{"secondary": {"margins": {"botom": 1}}}"#,
                "secondary.margins.botom",
            ),
            (r#"{"secondary": {"enabled": true}}"#, "secondary.enabled"),
            ("[]", "object"),
        ] {
            let e = parse(text).unwrap_err();
            assert!(e.contains(needle), "{text}: {e}");
        }
    }

    #[test]
    fn decodes_utf16() {
        let mut b = vec![0xff, 0xfe];
        b.extend("{}".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode(&b).unwrap(), "{}");
    }

    #[test]
    fn legacy_monitor_overrides_are_ignored() {
        let text = r#"{"mode":"full_width","content_fit":{"layout":"split"},"corner_radius":20,"margins":{"sides":30,"right":5},
            "secondary":{"override":true,"mode":"content_fit","margins":{"bottom":3}}}"#;
        let c = parse(text).unwrap();
        assert_eq!((c.primary.margin_left, c.primary.margin_right), (30.0, 5.0));
        assert_eq!(c.primary.mode, Mode::FullWidth);
        assert_eq!(c.secondary, c.primary);
    }
}

#[cfg(test)]
mod jsonc_tests {
    use super::*;
    fn number(n: i32) -> Input {
        Input::Number(n.to_string())
    }
    #[test]
    fn accepts_comments_and_trailing_commas() {
        let v =
            parse_jsonc("\u{feff}// hi\n{\"a\": [1, -2.5,], /* x */ \"b\": \"q\\\"\\u0041é\",}").unwrap();
        let obj = v.as_object().unwrap();
        assert_eq!(
            obj.get("b").unwrap().value.as_string_lit().unwrap().value,
            "q\"Aé"
        );
        let arr = obj.get("a").unwrap().value.as_array().unwrap();
        assert_eq!(arr.elements[1].as_number_lit().unwrap().value, "-2.5");
    }

    #[test]
    fn reports_position() {
        let e = parse_jsonc("{\n  \"a\": 1\n  \"b\": 2\n}").unwrap_err();
        assert!(e.starts_with("line 2, column 9"), "{e}");
    }

    #[test]
    fn rejects_malformed_input_without_panicking() {
        for s in [
            "",
            "{",
            "{\"a\"",
            "[1,",
            "/*",
            "/",
            "\"\\",
            "\"\\u12",
            "{\"a\":1}x",
            "--1",
            "tru",
            "{foo: 1}",
            "{'a': 1}",
            "{\"a\": 0x10}",
            "{\"a\": +1}",
            "{\"a\": NaN}",
            "{\"a\":1,\"\\u0061\":2}",
            "{\"a\":1,\"a\":2}",
        ] {
            assert!(parse_jsonc(s).is_err(), "{s:?}");
        }
        assert!(parse_jsonc(&"[".repeat(10_000)).is_err());
    }

    #[test]
    fn set_changes_one_value_and_nothing_else() {
        let text = "// top\n{\n  \"a\": 1, // one\n  \"b\": { \"c\": \"x\" /* c */ },\n}\n";
        assert_eq!(
            set(text, &["a"], &number(2)).unwrap(),
            text.replace("1,", "2,")
        );
        assert_eq!(
            set(text, &["b", "c"], &Input::Bool(true)).unwrap(),
            text.replace("\"x\"", "true")
        );
    }

    #[test]
    fn set_adds_what_is_missing() {
        let get = |text: &str, path: &[&str]| {
            let root = parse_jsonc(text).unwrap();
            path.iter()
                .try_fold(&root, |v, k| Some(&v.as_object()?.get(k)?.value))
                .and_then(|v| v.as_number_lit())
                .map(|n| n.value.to_owned())
        };
        for text in [
            "{}",
            "{\r\n}",
            "\u{feff}{\"z\": 1}",
            "{ // note\n \"b\": {} }",
            "{\"b\": {\"z\": [1, 2],},}",
        ] {
            for path in [&["a"][..], &["b", "c"], &["b", "d", "e"]] {
                let new = set(text, path, &number(7)).unwrap();
                assert_eq!(
                    get(&new, path),
                    Some("7".to_owned()),
                    "{text:?} {path:?} {new:?}"
                );
                assert_eq!(get(&new, &["z"]), get(text, &["z"]));
                assert_eq!(get(&new, &["b", "z"]), get(text, &["b", "z"]));
            }
        }
        assert!(set("{\"a\": 1}", &["a", "b"], &number(1)).is_err());
        assert!(set("{", &["a"], &number(1)).is_err());
    }
}
