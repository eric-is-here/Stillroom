use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rc");
    println!("cargo:rerun-if-changed=src/icon.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }

    let resource = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("icon.res");
    let status = Command::new(resource_compiler())
        .args(["/nologo", "/fo"])
        .arg(&resource)
        .arg("icon.rc")
        .current_dir("src")
        .status()
        .expect("could not run the Windows SDK resource compiler (rc.exe)");
    assert!(status.success(), "could not compile the application icon");
    println!("cargo:rustc-link-arg-bin=stillroom={}", resource.display());
}

fn resource_compiler() -> PathBuf {
    // Use the developer shell's compiler when it is available.
    if let Some(compiler) = env::var_os("PATH")
        .iter()
        .flat_map(env::split_paths)
        .map(|directory| directory.join("rc.exe"))
        .find(|path| path.is_file())
    {
        return compiler;
    }

    let host_arch = match env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => "x86",
    };
    env::var_os("ProgramFiles(x86)")
        .or_else(|| env::var_os("ProgramFiles"))
        .and_then(|root| PathBuf::from(root).join("Windows Kits/10/bin").read_dir().ok())
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path().join(host_arch).join("rc.exe"))
        .filter(|path| path.is_file())
        .max()
        .unwrap_or_else(|| PathBuf::from("rc.exe"))
}
