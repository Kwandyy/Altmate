//! Додає до програми значок, версію та маніфест Windows.

use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

fn main() {
    for file in ["app.ico", "app.manifest"] {
        println!("cargo:rerun-if-changed={file}");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let numbers = version.replace('.', ",");
    let script = format!(
        r#"#pragma code_page(65001)
1 ICON "app.ico"
1 24 "app.manifest"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Kwandy"
      VALUE "FileDescription", "Altmate, a Roblox account manager and multi-launcher"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "Altmate"
      VALUE "LegalCopyright", "© 2026 Kwandy"
      VALUE "OriginalFilename", "Altmate.exe"
      VALUE "ProductName", "Altmate"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 1200
  END
END
"#
    );
    let (source, object) = (out.join("app.rc"), out.join("app.res.o"));
    fs::write(&source, script).unwrap();
    // Є і в MinGW для Linux, і в MSYS2 для Windows.
    let done = ["x86_64-w64-mingw32-windres", "windres"].iter().any(|tool| {
        Command::new(tool).args(["--codepage=65001", "-O", "coff", "-i"]).arg(&source).arg("-o").arg(&object).status().is_ok_and(|s| s.success())
    });
    if done {
        println!("cargo:rustc-link-arg-bins={}", object.display());
    } else {
        println!("cargo:warning=Немає windres, тому програма збереться без значка та версії.");
    }
}
