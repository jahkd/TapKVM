// The GitHub repository the app updates from and the release keys that sign the
// release's checksum list (D171), built in as for the desktop client
// (crates/tapkvm-client/build.rs): a download is used only when one of these keys
// signed the list that names it.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=TAPKVM_REPO");
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let env_file = dir.join("../../packaging/project.env");
    println!("cargo:rerun-if-changed={}", env_file.display());
    let repo = match std::env::var("TAPKVM_REPO") {
        Ok(r) => r,
        Err(_) => std::fs::read_to_string(&env_file)
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.trim().strip_prefix("PROJECT_REPO=").map(|v| v.trim().trim_matches('"').to_string()))
            .unwrap_or_default(),
    };
    let repo = repo.trim();
    let part = |p: &str| {
        !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    assert!(
        repo.is_empty() || matches!(repo.split_once('/'), Some((o, n)) if part(o) && part(n)),
        "TAPKVM_REPO / PROJECT_REPO must be owner/name of a GitHub repository, got {repo:?}"
    );
    println!("cargo:rustc-env=TAPKVM_REPO={repo}");
    let keys_dir = dir.join("../../deploy/update-keys");
    println!("cargo:rerun-if-changed={}", keys_dir.display());
    let mut keys: Vec<String> = std::fs::read_dir(&keys_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "pub"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .map(|k| k.trim().to_string())
        .filter(|k| k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect();
    keys.sort();
    let list = keys.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(", ");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default()).join("release_keys.rs");
    std::fs::write(
        out,
        format!("/// Release keys (hex) built in from deploy/update-keys.\npub const RELEASE_KEYS: &[&str] = &[{list}];\n"),
    )
    .unwrap();
}
