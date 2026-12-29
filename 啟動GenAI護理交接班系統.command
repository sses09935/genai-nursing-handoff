#!/bin/sh
set -eu
base=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
platform=$(uname -s | tr '[:upper:]' '[:lower:]')
case $(uname -m) in
  x86_64|amd64) arch=x64 ;;
  aarch64|arm64) arch=arm64 ;;
  *) arch=$(uname -m) ;;
esac
for bin in "$base/runtime/$platform-$arch/handoff-station" "$base/target/release/handoff-station"; do
  if [ -x "$bin" ] && [ -f "$bin" ]; then exec "$bin" --launch "$@"; fi
done
cargo_bin=${CARGO:-$(command -v cargo 2>/dev/null || true)}
if [ -z "$cargo_bin" ] && [ -x "$HOME/.cargo/bin/cargo" ]; then cargo_bin="$HOME/.cargo/bin/cargo"; fi
if [ -n "$cargo_bin" ] && [ -x "$cargo_bin" ]; then
  exec "$cargo_bin" run --release --locked --manifest-path "$base/Cargo.toml" --bin handoff-station -- --launch "$@"
fi
printf '%s\n' '找不到可用的 Rust 原生執行檔 handoff-station。請參閱「使用說明.txt」或安裝 Rust 工具鏈後於資料夾執行 cargo build --release --bin handoff-station。' >&2
exit 1
