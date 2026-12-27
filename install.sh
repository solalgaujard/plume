#!/bin/sh
# Installs Plume on a Mac, or updates it:
#   curl -fsSL https://raw.githubusercontent.com/solalgaujard/plume/main/install.sh | sh
set -eu

# The certificate every version of Plume is signed with.
certificate=235755cacae2115fe607831b50272450b125eba3
apps=${PLUME_APPS:-/Applications}
releases=${PLUME_RELEASES:-https://github.com/solalgaujard/plume/releases/latest/download}

[ "$(uname -s)" = Darwin ] || { echo "This script is for a Mac. For Windows, see the README." >&2; exit 1; }
if [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; then arch=aarch64; else arch=x64; fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
echo "Downloading Plume…"
curl -fL --progress-bar -o "$work/plume.tar.gz" "$releases/Plume_$arch.app.tar.gz"
tar -xzf "$work/plume.tar.gz" -C "$work"
codesign --verify --deep --strict -R="certificate leaf = H\"$certificate\"" "$work/Plume.app" || { echo "This is not a genuine Plume: nothing was installed." >&2; exit 1; }

if [ "$apps" = /Applications ] && pkill -x plume; then
  for _ in 1 2 3 4 5; do sleep 1; pgrep -qx plume || break; done
fi
[ ! -d "$apps/Plume.app" ] || mv "$apps/Plume.app" "$work/before"
mv "$work/Plume.app" "$apps/"
echo "Plume is in $apps."
[ "$apps" != /Applications ] || open "$apps/Plume.app"
