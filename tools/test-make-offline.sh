#!/usr/bin/env bash
# Exercise the real packer in an unpublished fixture. Local Git origins also
# let Cargo exercise its git source replacement with a completely cold cache.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
export CARGO_HOME="$tmp/cargo" CARGO_TARGET_DIR="$tmp/target"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME="$GIT_AUTHOR_NAME" GIT_COMMITTER_EMAIL="$GIT_AUTHOR_EMAIL"

fixture_commit() {
    git init -q
    git add .
    git commit -qm fixture
}

mkdir -p "$tmp/dep/src" "$tmp/project"/{tools,packaging,src}
cd "$tmp/dep"
printf '[package]\nname="fixture_dep"\nversion="1.0.0"\nedition="2021"\n' >Cargo.toml
echo 'pub fn value() -> u32 { 42 }' >src/lib.rs
fixture_commit
rev="$(git rev-parse HEAD)"

cd "$tmp/project"
cp "$root/tools/make-offline.sh" tools/
cat >packaging/third-party.sh <<EOF
COLLOID_ICON_URL='file://$tmp/dep'
COLLOID_GTK_URL='file://$tmp/dep'
COLLOID_ICON_REV='$rev'
COLLOID_GTK_REV='$rev'
EOF
cat >Cargo.toml <<EOF
[package]
name = "mimshel"
version = "1.0.0"
edition = "2021"
[dependencies]
fixture_dep = { git = "file://$tmp/dep", rev = "$rev" }
EOF
echo 'fn main() { assert_eq!(fixture_dep::value(), 42); }' >src/main.rs
cargo generate-lockfile
fixture_commit
# All three dirty files must be ignored, exactly like the source code.
echo 'exit 1' >packaging/third-party.sh
echo 'invalid' >Cargo.lock
echo 'invalid' >Cargo.toml
bash tools/make-offline.sh
tar xzf dist/mimshel-offline.tar.gz -C "$tmp"
cd "$tmp/Mimshel"
test "$(sha256sum <Cargo.lock | cut -d' ' -f1)" = "$(cat offline/vendor.lock-sha256)"
test "$(cat offline/Colloid-icon-theme/.mimshel-rev)" = "$rev"
sed "s|@VENDOR@|$PWD/offline/vendor|" offline/cargo-config.toml >"$tmp/vendor.toml"
CARGO_HOME="$tmp/empty-cache" cargo build --offline --locked --config "$tmp/vendor.toml"
