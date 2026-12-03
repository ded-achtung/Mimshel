use std::path::{Path, PathBuf};
use std::process::Command;

// git archive fills this even for an offline build with no Git executable.
const ARCHIVE_REVISION: &str = "$Format:%H$";

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn watch_git_path(root: &Path, name: &str) {
    if let Some(path) = git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-path", name],
    ) {
        // With packed refs, also watch for the loose ref being created again.
        if let Some(existing) = Path::new(&path).ancestors().find(|p| p.exists()) {
            println!("cargo:rerun-if-changed={}", existing.display());
        }
    }
}

fn checkout_revision(root: &Path) -> Option<String> {
    // An unpacked source tree may be inside an unrelated repository.
    if !root.join(".git").exists() {
        return None;
    }
    watch_git_path(root, "HEAD");
    if let Some(branch) = git(root, &["symbolic-ref", "-q", "HEAD"]) {
        watch_git_path(root, &branch);
        let packed = git(
            root,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "packed-refs",
            ],
        )?;
        if Path::new(&packed).is_file() {
            println!("cargo:rerun-if-changed={packed}");
        }
    }
    git(root, &["rev-parse", "--verify", "HEAD"])
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let revision = checkout_revision(&root).unwrap_or_else(|| ARCHIVE_REVISION.to_owned());
    let mut version = std::env::var("CARGO_PKG_VERSION").unwrap();
    if revision.len() >= 12 && revision.bytes().all(|c| c.is_ascii_hexdigit()) {
        version.push_str(&format!(" ({})", &revision[..12]));
    }
    println!("cargo:rustc-env=MIMSHEL_BUILD_VERSION={version}");
}
