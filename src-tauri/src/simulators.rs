//! Xcode's simulator runtimes (iOS, watchOS, tvOS, visionOS). They live outside the home folder,
//! mostly in /System/Library/AssetsV2, where the scan never looks, and run to 8–9 GB each.
//! Kurz only reads them through `simctl` and removes them with `simctl runtime delete`, never by
//! deleting files: macOS manages those disk images itself.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

use crate::categories::Category;
use crate::recommend::Item;
use crate::rules::Risk;

pub const RULE: &str = "simulator-runtime";

#[derive(Debug, Clone, PartialEq)]
pub struct Runtime {
    /// What `simctl runtime delete` takes: the disk image's UUID.
    pub identifier: String,
    /// "iOS 18.3.1"
    pub name: String,
    pub build: String,
    pub size: u64,
    /// Unix seconds; 0 when never used.
    pub last_used: i64,
    /// Simulators (devices) made for it, which stop working without it.
    pub devices: usize,
    /// The newest runtime of its platform, likely the one Xcode builds for.
    pub newest: bool,
    pub path: String,
    pub deletable: bool,
}

fn platform(id: &str) -> &'static str {
    match id {
        "com.apple.platform.iphonesimulator" => "iOS",
        "com.apple.platform.watchsimulator" => "watchOS",
        "com.apple.platform.appletvsimulator" => "tvOS",
        "com.apple.platform.xrsimulator" => "visionOS",
        _ => "Simulator",
    }
}

fn version_key(v: &str) -> Vec<u64> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Reads `simctl runtime list -j`, `simctl list devices -j` and `simctl list runtimes -j`.
pub fn parse(images: &Value, devices: &Value, runtimes: &Value) -> Vec<Runtime> {
    let Some(images) = images.as_object() else { return Vec::new() };
    let mut list: Vec<(String, Runtime)> = images
        .values()
        .filter_map(|r| {
            let runtime_id = r["runtimeIdentifier"].as_str().unwrap_or("").to_string();
            let build = r["build"].as_str().unwrap_or("").to_string();
            let version = r["version"].as_str().unwrap_or("");
            // `list runtimes` knows when the runtime was last booted even when the image doesn't.
            let usage = runtimes["runtimes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|x| x["identifier"] == runtime_id.as_str() && x["buildversion"] == build.as_str())
                .flat_map(|x| x["lastUsage"].as_object().into_iter().flat_map(|m| m.values()))
                .filter_map(|t| t.as_str().map(crate::docker::rfc3339))
                .max()
                .unwrap_or(0);
            let last_used = r["lastUsedAt"].as_str().map_or(0, crate::docker::rfc3339).max(usage).max(0);
            Some((
                r["platformIdentifier"].as_str().unwrap_or("").to_string(),
                Runtime {
                    identifier: r["identifier"].as_str()?.to_string(),
                    name: format!("{} {version}", platform(r["platformIdentifier"].as_str().unwrap_or(""))),
                    devices: devices["devices"][runtime_id.as_str()].as_array().map_or(0, Vec::len),
                    build,
                    size: r["sizeBytes"].as_u64().unwrap_or(0),
                    last_used,
                    newest: false,
                    path: r["path"].as_str().unwrap_or("").to_string(),
                    deletable: r["deletable"].as_bool().unwrap_or(false),
                },
            ))
        })
        .collect();
    let platforms: Vec<String> = list.iter().map(|(p, _)| p.clone()).collect();
    for p in platforms {
        let newest = list.iter().filter(|(q, _)| *q == p).map(|(_, r)| version_key(r.name.rsplit(' ').next().unwrap_or(""))).max();
        for (q, r) in list.iter_mut() {
            if *q == p && Some(version_key(r.name.rsplit(' ').next().unwrap_or(""))) == newest {
                r.newest = true;
            }
        }
    }
    let mut out: Vec<Runtime> = list.into_iter().map(|(_, r)| r).filter(|r| r.deletable).collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.size));
    out
}

/// `simctl` from the Xcode that `xcode-select` points at, or None without Xcode. Never through
/// `xcrun`, which offers to install the developer tools when they're missing.
fn simctl() -> Option<PathBuf> {
    let out = Command::new("/usr/bin/xcode-select").arg("-p").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()).join("usr/bin/simctl");
    path.is_file().then_some(path)
}

fn json(simctl: &PathBuf, args: &[&str]) -> Result<Value, String> {
    let out = Command::new(simctl).args(args).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}

/// The runtimes Xcode can delete, largest first; empty without Xcode.
pub fn list() -> Result<Vec<Runtime>, String> {
    let Some(simctl) = simctl() else { return Ok(Vec::new()) };
    let images = json(&simctl, &["runtime", "list", "-j"])?;
    let devices = json(&simctl, &["list", "devices", "-j"]).unwrap_or(Value::Null);
    let runtimes = json(&simctl, &["list", "runtimes", "-j"]).unwrap_or(Value::Null);
    Ok(parse(&images, &devices, &runtimes))
}

/// Lets Xcode delete a runtime. Only takes a UUID, so nothing else reaches the command line.
pub fn delete(identifier: &str) -> Result<(), String> {
    let uuid = identifier.len() == 36 && identifier.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    if !uuid {
        return Err("Not a runtime identifier".into());
    }
    let simctl = simctl().ok_or("Xcode isn't installed")?;
    let out = Command::new(simctl).args(["runtime", "delete", identifier]).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
}

/// A runtime as a Clean up row.
pub fn item(r: &Runtime) -> Item {
    let warning = if r.devices > 0 {
        Some(if r.devices == 1 { "1 simulator uses it".to_string() } else { format!("{} simulators use it", r.devices) })
    } else if r.newest {
        Some("Newest".to_string())
    } else {
        None
    };
    Item {
        id: format!("sim:{}", r.identifier),
        rule: RULE,
        label: format!("{} Simulator runtime", r.name),
        risk: Risk::Rebuildable,
        category: Category::Sdk,
        location: format!("Xcode · build {}", r.build),
        paths: vec![r.path.clone()],
        size: r.size,
        modified: r.last_used,
        about: "The system image Xcode boots simulators from. macOS keeps it outside your home folder, in /System/Library/AssetsV2 or /Library/Developer/CoreSimulator.".into(),
        kind: "SDK".into(),
        after: if r.devices > 0 {
            "Its simulators stop working until you download it again in Xcode › Settings › Components.".into()
        } else {
            "Download it again in Xcode › Settings › Components.".into()
        },
        owner: None,
        warning,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn image(id: &str, runtime: &str, version: &str, size: u64, used: Option<&str>) -> Value {
        let mut v = json!({
            "build": "B", "deletable": true, "identifier": id, "sizeBytes": size, "version": version,
            "platformIdentifier": "com.apple.platform.iphonesimulator", "runtimeIdentifier": runtime,
            "path": format!("/Library/Developer/CoreSimulator/{id}.dmg"),
        });
        if let Some(u) = used {
            v["lastUsedAt"] = json!(u);
        }
        v
    }

    #[test]
    fn reads_runtimes_devices_and_the_newest() {
        let images = json!({
            "A": image("9E6A2B63-16E6-454E-8297-8ACB11BA5996", "com.apple.CoreSimulator.SimRuntime.iOS-18-3", "18.3.1", 8_708_125_252, None),
            "B": image("B041E4BD-EC03-4715-B6CC-5FD71977F96D", "com.apple.CoreSimulator.SimRuntime.iOS-26-3", "26.3.1", 8_393_503_393, Some("2026-11-13T15:55:44Z")),
            "C": image("CCC50BAE-9360-401E-BBBB-FF7E395EA337", "com.apple.CoreSimulator.SimRuntime.iOS-18-6", "18.6", 8_838_255_185, None),
        });
        let devices = json!({ "devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-26-3": [{ "name": "iPhone 17" }, { "name": "iPad" }],
            "com.apple.CoreSimulator.SimRuntime.iOS-18-3": [],
        }});
        let runtimes = json!({ "runtimes": [
            { "identifier": "com.apple.CoreSimulator.SimRuntime.iOS-18-3", "buildversion": "B",
              "lastUsage": { "arm64": "2026-05-28T13:59:20Z", "x86_64": "0001-01-01T00:00:00Z" } },
        ]});
        let list = parse(&images, &devices, &runtimes);
        let names: Vec<&str> = list.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["iOS 18.6", "iOS 18.3.1", "iOS 26.3.1"]);
        let ios26 = &list[2];
        assert_eq!((ios26.devices, ios26.newest, ios26.last_used), (2, true, 1_794_585_344));
        let ios183 = &list[1];
        assert_eq!((ios183.devices, ios183.newest, ios183.last_used), (0, false, 1_779_976_760));
        assert_eq!(list[0].last_used, 0);
    }

    #[test]
    fn leaves_out_what_xcode_cant_delete() {
        let mut v = image("9E6A2B63-16E6-454E-8297-8ACB11BA5996", "x", "1.0", 1, None);
        v["deletable"] = json!(false);
        assert!(parse(&json!({ "A": v }), &Value::Null, &Value::Null).is_empty());
        assert!(parse(&Value::Null, &Value::Null, &Value::Null).is_empty());
    }

    #[test]
    fn warns_about_runtimes_in_use() {
        let mut r = parse(
            &json!({ "A": image("9E6A2B63-16E6-454E-8297-8ACB11BA5996", "x", "18.3", 5, None) }),
            &json!({ "devices": { "x": [{}] } }),
            &Value::Null,
        );
        assert_eq!(item(&r[0]).warning.as_deref(), Some("1 simulator uses it"));
        r[0].devices = 0;
        assert_eq!(item(&r[0]).warning.as_deref(), Some("Newest"));
        assert!(item(&r[0]).paths[0].ends_with(".dmg"));
    }

    #[test]
    fn refuses_odd_identifiers() {
        assert!(delete("all").is_err());
        assert!(delete("--help; rm -rf /tmp/x-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx").is_err());
    }

    /// `cargo test live_simulators -- --ignored --nocapture` on a Mac with Xcode.
    #[test]
    #[ignore]
    fn live_simulators() {
        for r in list().unwrap() {
            println!("{} {} {} B, used {}, {} devices, newest {}", r.identifier, r.name, r.size, r.last_used, r.devices, r.newest);
        }
    }
}
