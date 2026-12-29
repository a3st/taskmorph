use std::env::var;

fn main() {
    let dir = var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\app.manifest");
    let out = var("OUT_DIR").expect("cargo sets OUT_DIR");
    let write = |bin: &str, description: &str| {
        let version = format!("{out}/{bin}.res");
        std::fs::write(&version, version_resource(bin, description)).expect("OUT_DIR is writable");
        println!("cargo:rustc-link-arg-bin=taskmorph-{bin}={version}");
    };
    write(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_DESCRIPTION"));
    if env!("CARGO_PKG_NAME") == "shell" {
        write("guard", "TaskMorph Guard");
    }
}

fn node(name: &str, text: bool, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0; 6];
    b.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
    b.resize(b.len().next_multiple_of(4), 0);
    b.extend(value);
    for child in children {
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend(child);
    }
    let value_len = if text { value.len() / 2 } else { value.len() };
    let head = [b.len() as u16, value_len as u16, text.into()];
    b[..6].copy_from_slice(&head.map(u16::to_le_bytes).concat());
    b
}

/// A compiled resource file. Windows shows the description as the app's name, for example in
/// notifications and in Task Manager.
fn version_resource(bin: &str, description: &str) -> Vec<u8> {
    let part = |name: &str| var(format!("CARGO_PKG_VERSION_{name}")).ok().and_then(|v| v.parse().ok()).unwrap_or(0u32);
    let (high, low) = (part("MAJOR") << 16 | part("MINOR"), part("PATCH") << 16);
    // Signature, structure version, file version, product version, flags, Windows, application.
    let fixed = [0xfeef_04bd, 0x1_0000, high, low, high, low, 0x3f, 0, 0x4_0004, 1, 0, 0, 0];
    let string = |name: &str, value: &str| {
        let value: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        node(name, true, &value, &[])
    };
    let number = var("CARGO_PKG_VERSION").unwrap_or_default();
    let strings = [
        string("FileDescription", description),
        string("FileVersion", &number),
        string("InternalName", bin),
        string("OriginalFilename", &format!("taskmorph-{bin}.exe")),
        string("ProductName", "TaskMorph"),
        string("ProductVersion", &number),
    ];
    // US English, UTF-16.
    let table = node("StringFileInfo", true, &[], &[node("040904B0", true, &[], &strings)]);
    let language = node("VarFileInfo", true, &[], &[node("Translation", false, &0x04b0_0409u32.to_le_bytes(), &[])]);
    let data = node("VS_VERSION_INFO", false, &fixed.map(u32::to_le_bytes).concat(), &[table, language]);

    let header = |size: u32, kind: u32, name: u32, flags: u32| {
        [size, 32, kind << 16 | 0xffff, name << 16 | 0xffff, 0, flags, 0, 0].map(u32::to_le_bytes).concat()
    };
    // The empty first entry marks a 32-bit resource file. Type 16 is a version resource.
    [header(0, 0, 0, 0), header(data.len() as u32, 16, 1, 0x0409_0030), data].concat()
}

