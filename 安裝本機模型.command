#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
exec ./runtime/darwin-arm64/handoff-station --install-model
