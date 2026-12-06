//! Embeds the helper's `Info.plist` in the `ampoule-cell` binary on macOS, with a placeholder bundle
//! identifier that each container's copy replaces (ADR 0017, ADR 0050). The App Sandbox reads a bare binary's
//! bundle identifier from this section.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let plist = out.join("Info.plist");
    std::fs::write(
        &plist,
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{}</string>
<key>CFBundleName</key><string>ampoule-cell</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
"#,
            "org.chrysopoet.ampoule.cell.00000000.00000000"
        ),
    )
    .expect("write Info.plist");
    println!(
        "cargo:rustc-link-arg-bin=ampoule-cell=-Wl,-sectcreate,__TEXT,__info_plist,{}",
        plist.display()
    );
}
