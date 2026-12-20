#!/usr/bin/env bash
# Compile one public example or all examples into a caller-selected directory.
# Arguments: CLI executable path, output directory, optional example name (default: all).
# Run from the repository root; linked examples build their libraries first.

set -euo pipefail
# Run from the Nexa root with a built native compiler and a fresh output directory.
cli=$1
out=$2
name=${3:-all}
mkdir -p "$out"
case "$name" in
  all|dashboard|json-editor|library-app|windows|generic-library|task-cancel|event-arguments|conditional-events) ;;
  *) printf 'Unknown example: %s\n' "$name" >&2; exit 1 ;;
esac
if [[ $name == all || $name == dashboard ]]; then
  "$cli" compile --out "$out/dashboard.nxb" examples/dashboard/Main.nxsh examples/dashboard/Counter.nxsh examples/ui.host.nxsh
fi
if [[ $name == all || $name == json-editor ]]; then
  "$cli" compile --out "$out/json-editor.nxb" examples/json-editor/Main.nxsh examples/json-editor/Model.nxsh examples/ui.host.nxsh
fi

# Compile the widget library before its dependent application.
if [[ $name == all || $name == library-app ]]; then
  mkdir -p "$out/libs/demo"
  "$cli" compile --library --module demo/widgets --out "$out/libs/demo/widgets.nxdynlb" examples/library-app/Widgets.nxsh examples/ui.host.nxsh
  "$cli" compile --lib "$out/libs/demo/widgets.nxdynlb" --out "$out/library-app.nxb" examples/library-app/Main.nxsh examples/ui.host.nxsh
fi

if [[ $name == all || $name == windows ]]; then
  "$cli" compile --out "$out/windows.nxb" examples/windows/Main.nxsh examples/ui.host.nxsh
fi

# Emit specialized math exports before compiling their consumer.
if [[ $name == all || $name == generic-library ]]; then
  mkdir -p "$out/libs/demo"
  "$cli" compile --library --module demo/math --out "$out/libs/demo/math.nxdynlb" examples/generic-library/Math.nxsh
  "$cli" compile --lib "$out/libs/demo/math.nxdynlb" --out "$out/generic-library.nxb" examples/generic-library/Main.nxsh examples/ui.host.nxsh
fi

# Use the fixture-specific host contract for asynchronous cancellation.
if [[ $name == all || $name == task-cancel ]]; then
  "$cli" compile --out "$out/task-cancel.nxb" examples/task-cancel/Main.nxsh examples/task-cancel/host.nxsh
fi

if [[ $name == all || $name == event-arguments ]]; then
  "$cli" compile --out "$out/event-arguments.nxb" examples/event-arguments/Main.nxsh examples/ui.host.nxsh
fi
if [[ $name == all || $name == conditional-events ]]; then
  "$cli" compile --out "$out/conditional-events.nxb" examples/conditional-events/Main.nxsh examples/ui.host.nxsh
fi
