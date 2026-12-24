#!/usr/bin/env bash
# Makes the Debian package of Kubetaro from its release binary, for the Linux job of the
# release workflow:
#
#     .github/scripts/deb.sh <binary> <version> <package>
#
# Run it where the binary was built: dpkg-shlibdeps reads the packages the app depends on, and
# their versions, from the libraries installed there.
set -euo pipefail

binary=$(realpath "$1")
version=$2
package=$(realpath -m "$3")
repository=$(realpath "$(dirname "$0")/../..")
architecture=$(dpkg --print-architecture)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
umask 022

files=$work/kubetaro
assets=$repository/crates/ui-dioxus/assets
documents=$files/usr/share/doc/kubetaro
install -Dm755 "$binary" "$files/usr/bin/kubetaro"
install -Dm644 "$assets/linux/kubetaro.desktop" -t "$files/usr/share/applications"
install -Dm644 "$assets/macos/icon.svg" \
  "$files/usr/share/icons/hicolor/scalable/apps/kubetaro.svg"
install -Dm644 "$assets/icon-128.png" "$files/usr/share/icons/hicolor/128x128/apps/kubetaro.png"
install -Dm644 "$repository"/crates/tokens/assets/fonts/OFL-*.txt \
  "$repository/crates/ui-dioxus/src/ui/LICENSE-Lucide.txt" -t "$documents"
{
  cat "$repository/NOTICE"
  printf '\nThe Apache License 2.0 is in /usr/share/common-licenses/Apache-2.0.\n'
} > "$documents/copyright"

# dpkg-shlibdeps wants the control file of a source package beside it.
mkdir "$work/debian" "$files/DEBIAN"
printf 'Source: kubetaro\n\nPackage: kubetaro\nArchitecture: any\n' > "$work/debian/control"
depends=$(cd "$work" && dpkg-shlibdeps -O kubetaro/usr/bin/kubetaro | sed -n 's/^shlibs:Depends=//p')
test -n "$depends"
# Not a library: the roots that check the API servers whose kubeconfig gives no CA.
depends="ca-certificates, $depends"

cat > "$files/DEBIAN/control" <<EOF
Package: kubetaro
Version: $version
Architecture: $architecture
Maintainer: Samy Tahri <26411808+samytsb@users.noreply.github.com>
Installed-Size: $(du -sk --exclude=DEBIAN "$files" | cut -f1)
Depends: $depends
Suggests: kubectl
Section: admin
Priority: optional
Homepage: https://github.com/samytsb/kubetaro
Description: Kubernetes desktop client
 Browse the objects of your clusters, see why one of them fails, read logs, open
 shells and forward ports.
 .
 Shells, port-forwards and drains go through your own kubectl.
EOF

# xz: every dpkg reads it, zstd only the recent ones.
dpkg-deb --root-owner-group -Zxz --build "$files" "$package"
