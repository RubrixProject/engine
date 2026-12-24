//! Servers have no graphics card, and an error in a graphics driver must never stop them. So the crates they consist of
//! must not even contain a library for graphics, windows or sound (decision D-0013).
#![allow(clippy::unwrap_used)]

use std::process::Command;

/// Everything a crate of this workspace is built from, on all systems, with the ways that lead there.
fn libraries(crate_name: &str) -> String {
    let cargo = std::env::var_os("CARGO").unwrap_or("cargo".into());
    let arguments = ["tree", "--offline", "--locked", "--target", "all", "--edges", "normal,build", "--prefix", "none"];
    let found = Command::new(cargo)
        .args(arguments)
        .args(["--format", "{p}", "--package", crate_name])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(found.status.success(), "{}", String::from_utf8_lossy(&found.stderr));
    String::from_utf8(found.stdout).unwrap()
}

#[test]
fn servers_contain_no_graphics() {
    // A native build only fetches the host's crates. The offline trees below also
    // need target-specific sources for every other platform in the lockfile.
    let cargo = std::env::var_os("CARGO").unwrap_or("cargo".into());
    let fetch =
        Command::new(cargo).args(["fetch", "--locked"]).current_dir(env!("CARGO_MANIFEST_DIR")).output().unwrap();
    assert!(
        fetch.status.success(),
        "fetching locked crates for all targets: {}",
        String::from_utf8_lossy(&fetch.stderr)
    );

    // Parts of names, so that relatives are found as well.
    let forbidden = [
        "wgpu",
        "naga",
        "ash",
        "glow",
        "metal",
        "d3d12",
        "dxgi",
        "winit",
        "softbuffer",
        "gpu",
        "renderer",
        "cpal",
        "kira",
        "sound",
        "words",
    ];
    let has = |tree: &str| -> Vec<String> {
        let names = tree.lines().filter_map(|line| line.split(' ').next());
        let bad = |name: &&str| forbidden.iter().any(|f| name.split(['-', '_']).any(|part| part.starts_with(f)));
        names.filter(bad).map(str::to_owned).collect()
    };
    for name in ["supervisor", "runtime", "game-host", "sandbox", "headless", "server"] {
        let tree = libraries(name);
        assert!(tree.lines().count() > 3, "{name}: this is not the whole tree: {tree}");
        assert_eq!(has(&tree), Vec::<String>::new(), "{name} must not contain graphics or sound");
    }
    for name in ["game-host", "player"] {
        let tree = libraries(name);
        assert!(
            tree.contains("replication v") && !tree.contains("quinn v") && !tree.contains("transport v"),
            "{name} must not contain the endpoint"
        );
    }
    assert!(libraries("server").contains("quinn v"));
    // The same look at something that draws, or this test would prove nothing.
    let found = has(&libraries("renderer"));
    assert!(["wgpu", "naga", "gpu", "renderer"].iter().all(|n| found.iter().any(|f| f == n)), "{found:?}");
}
