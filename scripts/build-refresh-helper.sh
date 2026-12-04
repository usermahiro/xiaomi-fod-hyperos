#!/bin/bash
# Reproduce the embedded helper using Google's R8/D8 8.3.37.
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
: "${R8_JAR:?Set R8_JAR to r8-8.3.37.jar}"
TASK_TMP="$(mktemp -d)"
trap 'rm -rf "$TASK_TMP"' EXIT
javac --release 8 -d "$TASK_TMP" "$REPO/scripts/java/FodRefreshSettings.java"
java -cp "$R8_JAR" com.android.tools.r8.D8 --release --min-api 31 \
    --output "$TASK_TMP" "$TASK_TMP/com/mahiro/fod/FodRefreshSettings.class"
cp "$TASK_TMP/classes.dex" "$REPO/prebuilt/fod-refresh-settings.dex"
chmod 0644 "$REPO/prebuilt/fod-refresh-settings.dex"
