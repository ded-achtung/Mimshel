use std::path::{Path, PathBuf};
use std::process::Command;

// git archive fills this even for an offline build with no Git executable.
const ARCHIVE_REVISION: &str = "$Format:%H$";

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(root)
        .arg("--no-optional-locks")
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

fn dirty_checkout(root: &Path) -> bool {
    // Watch source roots, including untracked modules. Watching the workspace
    // itself would also track target/ and rerun this script after every build.
    watch_git_path(root, "index");
    let Some(files) = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    ) else {
        return false;
    };
    let roots: std::collections::BTreeSet<_> = files
        .split_terminator('\0')
        .filter_map(|file| Path::new(file).components().next())
        .map(|component| root.join(component.as_os_str()))
        .collect();
    for path in roots {
        if path.exists() && !path.as_os_str().as_encoded_bytes().contains(&b'\n') {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    git(root, &["status", "--porcelain", "--untracked-files=normal"]).is_some_and(|s| !s.is_empty())
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let checkout = checkout_revision(&root);
    let dirty = checkout.is_some() && dirty_checkout(&root);
    let revision = checkout.unwrap_or_else(|| ARCHIVE_REVISION.to_owned());
    let mut version = std::env::var("CARGO_PKG_VERSION").unwrap();
    if revision.len() >= 12 && revision.bytes().all(|c| c.is_ascii_hexdigit()) {
        let suffix = if dirty { "-dirty" } else { "" };
        version.push_str(&format!(" ({}{suffix})", &revision[..12]));
    }
    println!("cargo:rustc-env=MIMSHEL_BUILD_VERSION={version}");
}
