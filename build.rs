fn main() {
    println!("cargo:rerun-if-changed=assets/ytm_logo.ico");
    println!("cargo:rerun-if-changed=assets/ytm_logo_144.png");
    println!("cargo:rerun-if-changed=assets/ytm_icon.rc");

    #[cfg(windows)]
    {
        embed_windows_icon();
    }
}

#[cfg(windows)]
fn embed_windows_icon() {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    let out_dir = match std::env::var("OUT_DIR") {
        Ok(d) => PathBuf::from(d),
        Err(_) => return,
    };
    let manifest_dir = match std::env::var("CARGO_MANIFEST_DIR") {
        Ok(d) => PathBuf::from(d),
        Err(_) => return,
    };

    let ico = manifest_dir.join("assets").join("ytm_logo.ico");
    if !ico.exists() {
        return;
    }

    let rc_file = out_dir.join("ytm_icon.rc");
    let res_file = out_dir.join("ytm_icon.res");
    let ico_escaped = ico.to_string_lossy().replace('\\', "\\\\");
    let rc_content = format!("1 ICON \"{ico_escaped}\"\n");
    if std::fs::write(&rc_file, rc_content).is_err() {
        return;
    }

    // Locate Windows SDK rc.exe (either on PATH or under Windows Kits\10\bin)
    let rc_exe = find_rc_exe();
    let Some(rc_bin) = rc_exe else {
        println!("cargo:warning=rc.exe not found; skipping EXE icon resource embedding");
        return;
    };

    let status = Command::new(rc_bin)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status();

    if let Ok(st) = status {
        if st.success() && Path::new(&res_file).exists() {
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }
    }
}

#[cfg(windows)]
fn find_rc_exe() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    use std::process::Command;

    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }

    let kits = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    versions.reverse();
    for ver in versions {
        let cand = ver.join("x64").join("rc.exe");
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}
