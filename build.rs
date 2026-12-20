// SPDX-License-Identifier: MPL-2.0
fn main() {
    // Explicitly request the interactive user's permissions even for files named setup.exe.
    println!("cargo:rustc-link-arg-examples=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-examples=/MANIFESTUAC:level='asInvoker' uiAccess='false'");
    println!("cargo:rerun-if-changed=Orbit.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");
    // Folder blur and small, sharp style thumbnails never need a full wallpaper decode.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for name in ["Horizon", "MonkeyHome"] {
        let path = format!("assets/{name}.png");
        println!("cargo:rerun-if-changed={path}");
        let pixels = image::open(path).unwrap().into_rgba8();
        let soft = image::imageops::blur(&image::imageops::thumbnail(&pixels, 160, 68), 6.);
        std::fs::write(out.join(format!("{name}-soft.rgba")), soft.as_raw()).unwrap();
        let card = image::imageops::thumbnail(&pixels, 384, 160);
        std::fs::write(out.join(format!("{name}-card.rgba")), card.as_raw()).unwrap();
    }
    println!("cargo:rerun-if-env-changed=ORBIT_PAYLOAD");
    let payload = if let Some(source) = std::env::var_os("ORBIT_PAYLOAD") {
        let path = std::path::PathBuf::from(source).canonicalize().unwrap();
        println!("cargo:rerun-if-changed={}", path.display());
        let data = std::fs::read(&path).unwrap();
        let offset = u32::from_le_bytes(data[60..64].try_into().unwrap()) as usize;
        let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        let expected = match arch.as_str() {
            "aarch64" => 0xaa64u16,
            "x86_64" => 0x8664,
            _ => panic!("unsupported target"),
        };
        assert!(
            data.starts_with(b"MZ")
                && &data[offset..offset + 4] == b"PE\0\0"
                && data[offset + 4..offset + 6] == expected.to_le_bytes(),
            "wrong setup payload"
        );
        path
    } else {
        let empty = out.join("empty.bin");
        std::fs::write(&empty, []).unwrap();
        empty
    };
    println!("cargo:rustc-env=ORBIT_EMBEDDED_EXE={}", payload.display());
    winresource::WindowsResource::new()
        .set_icon("Orbit.ico")
        .set("CompanyName", "Terminal Monkey")
        .set("ProductName", "MonkeyRoam")
        .set("FileDescription", "MonkeyRoam")
        .compile()
        .unwrap();
}
