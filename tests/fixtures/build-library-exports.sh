#!/usr/bin/env bash
# Compile the dependent library export fixtures in dependency order.
# Arguments: CLI executable path and existing output directory.
# Run from the repository root; writes model, widget and application bytecode.

set -euo pipefail
# Caller runs from the Nexa root with a built native compiler and a fresh output directory.
cli=$1
out=$2

# Build the model dependency before the widget library and both consumers.
"$cli" compile --library --module demo/models --out "$out/models.nxdynlb" tests/fixtures/library-models.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --library --module demo/widgets --lib "$out/models.nxdynlb" --out "$out/widgets.nxdynlb" tests/fixtures/library-widgets.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --lib "$out/models.nxdynlb" --lib "$out/widgets.nxdynlb" --out "$out/exports-app.nxb" tests/fixtures/library-exports-app.nxsh tests/fixtures/ui.host.nxsh
"$cli" compile --lib "$out/models.nxdynlb" --lib "$out/widgets.nxdynlb" --out "$out/transitive.nxb" tests/fixtures/library-transitive.nxsh tests/fixtures/ui.host.nxsh
