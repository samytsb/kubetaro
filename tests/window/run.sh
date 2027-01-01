#!/usr/bin/env bash
# tests/window/run.sh: a screen for the app, then the scenarios of run.py on it.
#
# Usage: tests/window/run.sh <the app> <folder> <kubeconfig> <context> <scenario>...
#
# The screen is a virtual one (Xvfb), with a window manager, which gives the focus, and the bus of
# the screen readers, which says what is on the page. The app gets a home folder of its own.
# Only for a runner of GitHub Actions: it refuses to run anywhere else.
set -euo pipefail

[ "${GITHUB_ACTIONS:-}" = "true" ] || {
  echo "run.sh: only a runner of GitHub Actions opens the app" >&2
  exit 2
}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
if [ "${1:-}" != --inside ]; then
  exec dbus-run-session -- "$0" --inside "$@"
fi
shift

out=$2
mkdir -p "$out"
HOME=$(mktemp -d)
export HOME XDG_CONFIG_HOME="$HOME/.config" XDG_DATA_HOME="$HOME/.local/share" \
  XDG_STATE_HOME="$HOME/.local/state" XDG_CACHE_HOME="$HOME/.cache" XDG_RUNTIME_DIR="$HOME/run"
mkdir -m 700 "$XDG_RUNTIME_DIR"
# The app looks for it when it starts, and never makes it.
mkdir "$HOME/Downloads"
export DISPLAY=:9 LIBGL_ALWAYS_SOFTWARE=1 GTK_MODULES=gail:atk-bridge NO_AT_BRIDGE=0
unset KUBECONFIG
Xvfb "$DISPLAY" -screen 0 1440x930x24 -nolisten tcp 2>/dev/null &
until xdpyinfo >/dev/null 2>&1; do sleep 0.2; done
openbox >/dev/null 2>&1 &
/usr/libexec/at-spi-bus-launcher --launch-immediately > "$out/screen-readers.txt" 2>&1 &
sleep 1
# The page only builds its tree when a screen reader is there.
gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
  --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null
gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
  --method org.freedesktop.DBus.Properties.Set org.a11y.Status ScreenReaderEnabled '<true>' >/dev/null
{
  gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus --method org.a11y.Bus.GetAddress
  xprop -root AT_SPI_BUS
  ls -lR "$XDG_RUNTIME_DIR"
} >> "$out/screen-readers.txt" 2>&1 || true
exec python3 "$here/run.py" "$@"
