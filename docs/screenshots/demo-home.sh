#!/bin/sh
# Builds a made-up home folder for the README screenshots, so no real path
# or cache shows up in them. macOS only (`mkfile`, `date -v`).
#
#   docs/screenshots/demo-home.sh <demo dir> <disk-cleanup binary>
#
# Writes about 3.5 GB of real bytes (reclaimable size counts disk blocks, so
# sparse files would show as 0 B): delete <demo dir> when done. Also writes
# <demo dir>/bin/disk-cleanup, a wrapper that runs the binary with HOME and
# every XDG and tool-cache variable pointed into the demo, and the fake
# `tmutil` first on PATH.
set -eu

demo=$1
binary=$2
home=$demo/home
repo=$(cd "$(dirname "$0")/../.." && pwd)

# file <path> <MB>: one file of real zeros.
file() {
    mkdir -p "$(dirname "$1")"
    mkfile "$2m" "$1"
}

# project <dir> <marker>: a project folder with its marker file.
project() {
    mkdir -p "$1"
    : > "$1/$2"
}

rm -rf "$demo"
mkdir -p "$home" "$demo/bin" "$demo/config/disk-cleanup" "$demo/state"

# Build artifacts. The first three belong to dormant projects (aged below).
project "$home/code/old-portfolio" package.json
file "$home/code/old-portfolio/node_modules/.pnpm/blob" 420
project "$home/code/rust-raytracer" Cargo.toml
file "$home/code/rust-raytracer/target/debug/deps/blob" 610
project "$home/code/ml-experiments" pyproject.toml
file "$home/code/ml-experiments/.venv/lib/blob" 380
project "$home/code/webapp" package.json
file "$home/code/webapp/node_modules/.pnpm/blob" 260
file "$home/code/webapp/.next/cache/blob" 140
project "$home/code/api" Cargo.toml
file "$home/code/api/target/debug/deps/blob" 330

# Tool caches.
file "$home/.cargo/registry/cache/blob" 240
file "$home/Library/Caches/Homebrew/downloads/blob" 310
file "$home/.cache/uv/wheels/blob" 150
file "$home/Library/Caches/go-build/blob" 120

# App caches.
file "$home/Library/Caches/com.spotify.client/Data/blob" 180
file "$home/Library/Caches/com.figma.Desktop/blob" 95
# Made-up app, so never running: an app cache that is not in use.
file "$home/Library/Caches/com.example.notes/blob" 140

# A large file.
file "$home/Movies/screen-recording.mov" 330

# Dormant: nothing changed in 90 days.
old=$(date -v-90d +%Y%m%d%H%M)
for dir in old-portfolio rust-raytracer ml-experiments; do
    find "$home/code/$dir" -exec touch -h -t "$old" {} +
done

cat > "$demo/config/disk-cleanup/config.toml" <<'TOML'
large_file_min = "300 MB"
TOML

cat > "$demo/bin/disk-cleanup" <<WRAPPER
#!/bin/sh
exec env -u XDG_DATA_HOME -u XDG_CACHE_HOME \\
    -u CARGO_HOME -u HOMEBREW_CACHE -u UV_CACHE_DIR -u PIP_CACHE_DIR \\
    -u BUN_INSTALL_CACHE_DIR -u npm_config_cache -u GOMODCACHE -u GOPATH \\
    -u GOCACHE -u PNPM_HOME -u YARN_CACHE_FOLDER \\
    HOME="$home" XDG_CONFIG_HOME="$demo/config" XDG_STATE_HOME="$demo/state" \\
    PATH="$repo/tests/fakes:\$PATH" "$binary" "\$@"
WRAPPER
chmod +x "$demo/bin/disk-cleanup"

# A first scan, then growth, so the screenshot's scan shows "Since last scan".
"$demo/bin/disk-cleanup" scan > /dev/null 2>&1
file "$home/code/webapp/node_modules/.pnpm/blob2" 180
