use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=macos/SnapSettingsUI.swift");
    println!("cargo:rerun-if-changed=macos/SnapExportHudUI.swift");
    println!("cargo:rerun-if-changed=macos/SnapMacosBridge.swift");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    println!("cargo:rerun-if-env-changed=SDKROOT");
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    let manifest_dir = PathBuf::from(
        env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set by Cargo"),
    );
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR must be set by Cargo"));
    let swift_settings_src = manifest_dir.join("macos").join("SnapSettingsUI.swift");
    let swift_hud_src = manifest_dir.join("macos").join("SnapExportHudUI.swift");
    let swift_bridge_src = manifest_dir.join("macos").join("SnapMacosBridge.swift");
    let lib_out = out_dir.join("libsnap_settings_ui.a");

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        other => panic!("Unsupported macOS target architecture for SnapSettingsUI: {other:?}"),
    };

    let deploy_target = env::var("MACOSX_DEPLOYMENT_TARGET")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "14.0".to_string());
    let swift_target = format!("{arch}-apple-macos{deploy_target}");

    let sdk_path = resolve_macos_sdk_path();
    let opt_flag = if env::var("PROFILE").as_deref() == Ok("release") {
        "-O"
    } else {
        "-Onone"
    };

    let status = Command::new("xcrun")
        .args([
            "swiftc",
            opt_flag,
            "-swift-version",
            "5",
            "-parse-as-library",
            "-emit-library",
            "-static",
            "-module-name",
            "SnapSettingsUI",
            "-sdk",
            &sdk_path,
            "-target",
            &swift_target,
            "-o",
        ])
        .arg(&lib_out)
        .arg(&swift_settings_src)
        .arg(&swift_hud_src)
        .arg(&swift_bridge_src)
        .status()
        .expect("Failed to invoke `xcrun swiftc` (Xcode / Command Line Tools required on macOS)");

    assert!(
        status.success(),
        "`xcrun swiftc` failed to compile {} & {} for target {}",
        swift_settings_src.display(),
        swift_hud_src.display(),
        swift_target
    );

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=snap_settings_ui");

    for path in resolve_swift_runtime_lib_paths(&swift_target) {
        if Path::new(&path).is_dir() {
            println!("cargo:rustc-link-search=native={path}");
        }
    }
    if let Some(darwin_rt_dir) = resolve_clang_darwin_rt_dir() {
        println!("cargo:rustc-link-search=native={}", darwin_rt_dir.display());
        println!("cargo:rustc-link-lib=static=clang_rt.osx");
    }
    println!("cargo:rustc-link-search=native=/usr/lib/swift");
    println!("cargo:rustc-link-lib=framework=SwiftUI");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=ScreenCaptureKit");
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}

fn resolve_macos_sdk_path() -> String {
    if let Ok(sdkroot) = env::var("SDKROOT") {
        let trimmed = sdkroot.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_dir() {
            return trimmed.to_string();
        }
    }
    let output = Command::new("xcrun")
        .args(["--show-sdk-path"])
        .output()
        .expect("Failed to run `xcrun --show-sdk-path`");
    assert!(
        output.status.success(),
        "`xcrun --show-sdk-path` exited with {}",
        output.status
    );
    let path = String::from_utf8(output.stdout)
        .expect("Invalid UTF-8 from `xcrun --show-sdk-path`")
        .trim()
        .to_string();
    assert!(
        !path.is_empty(),
        "`xcrun --show-sdk-path` returned empty path"
    );
    path
}

fn resolve_clang_darwin_rt_dir() -> Option<PathBuf> {
    let output = Command::new("xcrun")
        .args(["clang", "--print-resource-dir"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let dir = String::from_utf8(output.stdout).ok()?;
    let darwin_dir = PathBuf::from(dir.trim()).join("lib").join("darwin");
    darwin_dir
        .join("libclang_rt.osx.a")
        .is_file()
        .then_some(darwin_dir)
}

fn resolve_swift_runtime_lib_paths(swift_target: &str) -> Vec<String> {
    let Ok(output) = Command::new("xcrun")
        .args(["swiftc", "-target", swift_target, "-print-target-info"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let Ok(json) = String::from_utf8(output.stdout) else {
        return Vec::new();
    };
    extract_json_string_array(&json, "runtimeLibraryPaths")
}

/// Minimal std-only extractor for a flat JSON array of strings (avoids adding build-dependencies).
fn extract_json_string_array(json: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    let Some(key_pos) = json.find(&needle) else {
        return Vec::new();
    };
    let rest = &json[key_pos + needle.len()..];
    let Some(bracket_start) = rest.find('[') else {
        return Vec::new();
    };
    let bytes = &rest.as_bytes()[bracket_start + 1..];
    let mut results = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b']' => break,
            b'"' => {
                i += 1;
                let mut val = String::new();
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 1;
                        val.push(bytes[i] as char);
                        i += 1;
                    } else if bytes[i] == b'"' {
                        i += 1;
                        break;
                    } else {
                        val.push(bytes[i] as char);
                        i += 1;
                    }
                }
                if !val.is_empty() {
                    results.push(val);
                }
            }
            _ => i += 1,
        }
    }
    results
}
