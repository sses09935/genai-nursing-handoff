#!/bin/sh
set -eu
base=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
exec "$base/啟動GenAI護理交接班系統.command" --admin "$@"
