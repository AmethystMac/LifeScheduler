//! The app must never go online, so nothing that can is allowed into the Windows build.
//!
//! This covers all crates of the workspace. It is here and not in the app crate because tests there
//! would make cargo rebuild `lifescheduler.exe`, which fails while the app is running.

use std::collections::BTreeSet;
use std::process::Command;

/// Crates that open connections, or that are only useful together with one that does.
const NETWORK_CRATES: &[&str] = &[
    "async-std",
    "attohttpc",
    "awc",
    "curl",
    "curl-sys",
    "h2",
    "h3",
    "hickory-proto",
    "hickory-resolver",
    "http",
    "http-body",
    "hyper",
    "hyper-util",
    "isahc",
    "mio",
    "minreq",
    "native-tls",
    "openssl",
    "openssl-sys",
    "quinn",
    "reqwest",
    "rustls",
    "schannel",
    "smol",
    "socket2",
    "surf",
    "tiny_http",
    "tokio",
    "tokio-util",
    "tonic",
    "tungstenite",
    "ureq",
    "webbrowser",
    "websocket",
];

/// `name` and `features` of every line that `windows_build` returns.
fn crates(tree: &str) -> impl Iterator<Item = (&str, &str)> {
    tree.lines().filter_map(|line| {
        let (package, features) = line.split_once('|')?;
        // cargo marks a crate that it has listed before with "(*)".
        let features = features.trim_end_matches("(*)").trim_end();
        Some((package.split(' ').next()?, features))
    })
}

/// Names of the crates in `tree` that are made for networking.
fn network_crates(tree: &str) -> Vec<String> {
    let found: BTreeSet<&str> = crates(tree)
        .map(|(name, _)| name)
        .filter(|name| NETWORK_CRATES.contains(name))
        .collect();
    found.into_iter().map(str::to_owned).collect()
}

/// Features in `tree` that switch on the networking parts of the Windows API crates, as `crate/feature`.
fn networking_features(tree: &str) -> Vec<String> {
    let mut found = BTreeSet::new();
    for (name, features) in crates(tree) {
        if !matches!(name, "windows" | "windows-sys") {
            continue;
        }
        for feature in features.split(',') {
            let is_networking = feature
                .split('_')
                .any(|part| part.starts_with("Network") || part == "Web" || part == "Urlmon");
            if is_networking {
                found.insert((name, feature));
            }
        }
    }
    found
        .into_iter()
        .map(|(name, feature)| format!("{name}/{feature}"))
        .collect()
}

/// Every crate of the Windows build with its features, one `name version|feature,feature` per line.
fn windows_build() -> String {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--workspace", "--locked"])
        .args(["--target", "x86_64-pc-windows-msvc"])
        .args(["--edges", "normal,build,dev", "--prefix", "none"])
        .args(["--format", "{p}|{f}"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo should run");
    assert!(
        output.status.success(),
        "cargo tree failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("cargo writes UTF-8")
}

#[test]
fn a_network_crate_is_found() {
    let tree = "serde v1.0.230|derive\nreqwest v0.13.1|json,rustls\nregex v1.13.2|\n";
    assert_eq!(network_crates(tree), ["reqwest"]);
}

#[test]
fn a_network_crate_listed_twice_is_reported_once() {
    let tree = "tokio v1.50.0|net\nserde v1.0.230|\ntokio v1.50.0|net (*)\n";
    assert_eq!(network_crates(tree), ["tokio"]);
}

#[test]
fn networking_features_of_the_windows_crates_are_found() {
    let tree = "windows v0.101.0|Win32_Foundation,Win32_Networking_WinSock\n\
                windows-sys v0.61.2|Win32_NetworkManagement_IpHelper,Win32_System_Com_Urlmon (*)\n\
                windows v0.101.0|UI_Notifications,Web_Http (*)\n";
    assert_eq!(
        networking_features(tree),
        [
            "windows/Web_Http",
            "windows/Win32_Networking_WinSock",
            "windows-sys/Win32_NetworkManagement_IpHelper",
            "windows-sys/Win32_System_Com_Urlmon",
        ]
    );
}

#[test]
fn harmless_names_are_left_alone() {
    let tree = "web-time v1.1.0|\n\
                windows v0.101.0|Data_Xml_Dom,Win32_System_Power (*)\n\
                other v1.0.0|Web,network\n\
                lifescheduler-core v0.1.0 (C:\\Projects\\tokio)|\n";
    assert_eq!(network_crates(tree), [""; 0]);
    assert_eq!(networking_features(tree), [""; 0]);
}

#[test]
fn the_windows_build_has_no_networking() {
    let tree = windows_build();
    // Without these two the list would be of something else, and finding nothing would prove nothing.
    for expected in ["lifescheduler-app v", "windows v"] {
        assert!(
            tree.lines().any(|line| line.starts_with(expected)),
            "{expected} is missing from:\n{tree}"
        );
    }
    assert_eq!(network_crates(&tree), [""; 0]);
    assert_eq!(networking_features(&tree), [""; 0]);
}
