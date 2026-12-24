#!/usr/bin/env bash
# Installs the Debian package given by its path on a bare Ubuntu or Debian, opens the app on a
# cluster that does not exist, checks that its window comes up and stays, saves a picture of
# the screen and removes the package:
#
#     .github/scripts/open-on-linux.sh <package> <picture>
#
# For the release workflow, as root in a container: no test of this repository opens a window.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive

package=$(realpath "$1")
picture=$2
apt-get update -qq
# Without what the package only recommends: its dependencies have to be enough.
apt-get install -y -qq --no-install-recommends "$package" > /dev/null
apt-get install -y -qq --no-install-recommends \
  xvfb xdotool x11-utils imagemagick desktop-file-utils > /dev/null
desktop-file-validate /usr/share/applications/kubetaro.desktop
dpkg-query -W -f '${Package} ${Version}, ${Installed-Size} KB\n' kubetaro

useradd --create-home someone
cat > /home/someone/kubeconfig.yaml <<'EOF'
apiVersion: v1
kind: Config
current-context: nowhere
clusters: [{name: nowhere, cluster: {server: "https://127.0.0.1:9"}}]
users: [{name: nobody, user: {token: none}}]
contexts: [{name: nowhere, context: {cluster: nowhere, user: nobody}}]
EOF
export DISPLAY=:9
Xvfb "$DISPLAY" -screen 0 1280x800x24 2> /dev/null &
until xdpyinfo > /dev/null 2>&1; do sleep 0.2; done
runuser -u someone -- kubetaro --kubeconfig /home/someone/kubeconfig.yaml --context nowhere \
  --window 1200x760 > /tmp/output.txt 2>&1 &
app=$!
window=
for _ in $(seq 80); do
  window=$(xdotool search --onlyvisible --name '^Kubetaro$' | head -1) && [ -n "$window" ] && break
  sleep 0.5
done
# The page, its styles and its fonts.
sleep 8
import -window root "$picture"
if ! kill -0 "$app" || [ -z "$window" ]; then
  echo "no window of the app:"
  cat /tmp/output.txt
  exit 1
fi
echo "The window is open: $(xdotool getwindowname "$window")"
xprop -id "$window" WM_CLASS
kill "$app"

apt-get remove -y -qq kubetaro > /dev/null
test ! -e /usr/bin/kubetaro
