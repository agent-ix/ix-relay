//! The `ix relay` module: its manifest, its packaging and what stays a service.

use std::fs;
use std::path::Path;

use ix_module::manifest::{DispatchMode, ModuleManifest};
use ix_trace_rs::trace;

const MANIFEST: &str = include_str!("../../../module/ix-module.toml");
const MAKEFILE: &str = include_str!("../../../Makefile");

const PLATFORMS: [&str; 3] = ["linux/x86_64", "linux/aarch64", "macos/aarch64"];

#[test]
#[trace("FR-080-AC-1")]
fn the_manifest_claims_relay_and_passes_everything_through() {
    let manifest = ModuleManifest::parse(MANIFEST);
    let Ok(manifest) = manifest else {
        panic!("module manifest: {manifest:?}");
    };
    assert_eq!(manifest.id.to_string(), "agent-ix/relay");
    let [command] = manifest.commands.as_slice() else {
        panic!("one command");
    };
    let [route] = command.routes.as_slice() else {
        panic!("one route");
    };
    assert_eq!(command.root, "relay");
    assert!(route.path.is_empty());
    assert_eq!(route.executable.entrypoint, "bin/agent-msg");
    assert_eq!(route.executable.mode, DispatchMode::Passthrough);
    let platforms: Vec<_> = manifest
        .compatibility
        .platforms
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(platforms, PLATFORMS);
}

#[test]
#[trace("FR-080-AC-2")]
fn module_package_requires_a_version_and_packages_each_platform()
-> Result<(), Box<dyn std::error::Error>> {
    let work = tempfile::tempdir()?;
    let root = work.path();
    fs::write(root.join("Makefile"), MAKEFILE)?;
    fs::create_dir_all(root.join("tools/bin"))?;
    // Both tools record their actual arguments, in invocation order, without network access.
    fs::write(
        root.join("record.rs"),
        r#"
fn main() -> std::io::Result<()> {
    use std::io::Write;
    let mut log = std::fs::File::options().append(true).create(true).open("calls")?;
    for arg in std::env::args() {
        writeln!(log, "{arg}")?;
    }
    Ok(())
}
"#,
    )?;
    let compiler = std::process::Command::new("rustc")
        .current_dir(root)
        .args(["record.rs", "-o", "cargo"])
        .status()?;
    assert!(compiler.success());
    fs::hard_link(root.join("cargo"), root.join("tools/bin/ix-module-release"))?;

    let mut make = std::process::Command::new("make");
    make.current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .args(["module-package", "CARGO=./cargo", "MODULE_TOOLS=tools"]);
    let calls = root.join("calls");
    let missing = make.output()?;
    assert!(!missing.status.success());
    assert!(!calls.exists(), "a tool ran without a version");

    let output = make.arg("VERSION=1.2.3").output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = fs::read_to_string(calls)?;
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        [
            "./cargo",
            "install",
            "--locked",
            "--git",
            "https://github.com/agent-ix/quire-cli",
            "--rev",
            "43875f49eb78bfbe218fc6be475a1fdb9847a0f2",
            "--root",
            "tools",
            "ix-module-release",
            "tools/bin/ix-module-release",
            "package",
            "--version",
            "1.2.3",
            "--module",
            "module",
            "--out",
            "dist/ix-module",
            "linux/x86_64=dist/bin/x86_64-unknown-linux-gnu/agent-msg",
            "linux/aarch64=dist/bin/aarch64-unknown-linux-gnu/agent-msg",
            "macos/aarch64=dist/bin/aarch64-apple-darwin/agent-msg",
        ]
    );
    Ok(())
}

/// The text of each service file under `deploy/`, with its name.
fn service_files() -> Vec<(String, String)> {
    let deploy = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy");
    let Ok(entries) = fs::read_dir(&deploy) else {
        panic!("{} is not readable", deploy.display());
    };
    entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "service" || extension == "plist")
        })
        .map(|path| {
            let name = path.display().to_string();
            (name, fs::read_to_string(&path).unwrap_or_default())
        })
        .collect()
}

#[test]
#[trace("FR-080-AC-3")]
fn the_watcher_stays_a_standalone_service() {
    let files = service_files();
    let watcher: Vec<_> = files
        .iter()
        .filter(|(name, _)| name.contains("relay-watcher"))
        .collect();
    assert_eq!(watcher.len(), 2, "one systemd unit and one launchd plist");
    for (name, text) in watcher {
        assert!(text.contains("/.cargo/bin/relay-watcher"), "{name}: {text}");
    }
    for (name, text) in &files {
        assert!(!text.contains("bin/agent-msg"), "{name} starts agent-msg");
    }
}
