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

/// The lines of the recipe of `target`, with its continuation lines joined.
fn recipe(target: &str) -> String {
    MAKEFILE
        .replace("\\\n", " ")
        .lines()
        .skip_while(|line| !line.starts_with(&format!("{target}:")))
        .skip(1)
        .take_while(|line| line.starts_with('\t'))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
#[trace("FR-080-AC-2")]
fn module_package_packages_one_binary_for_each_platform() {
    let recipe = recipe("module-package");
    let revision = MAKEFILE
        .lines()
        .find_map(|line| line.strip_prefix("IX_MODULE_RELEASE_REV ?= "))
        .unwrap_or_default();
    assert_eq!(revision.len(), 40, "a full commit: {revision:?}");
    assert!(revision.chars().all(|digit| digit.is_ascii_hexdigit()));
    assert!(
        recipe.contains("--rev $(IX_MODULE_RELEASE_REV)"),
        "{recipe}"
    );
    assert!(recipe.contains("test -n \"$(VERSION)\""), "{recipe}");

    let packaged: Vec<_> = recipe
        .split_whitespace()
        .filter_map(|word| word.split_once('='))
        .filter(|(platform, _)| platform.contains('/'))
        .collect();
    assert_eq!(
        packaged
            .iter()
            .map(|(platform, _)| *platform)
            .collect::<Vec<_>>(),
        PLATFORMS
    );
    for (platform, binary) in packaged {
        assert!(binary.ends_with("/agent-msg"), "{platform}: {binary}");
    }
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
