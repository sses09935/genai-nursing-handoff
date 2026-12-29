#!/bin/zsh -f
exec "${0:A:h}/runtime/darwin-arm64/handoff-release" build "$@"
