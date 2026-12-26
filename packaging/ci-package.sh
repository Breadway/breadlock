#!/usr/bin/env bash
# Build breadlock for one track and upload it, unsigned, to that track's group
# in the Forgejo Arch registry. Runs as root in an archlinux container.
#   ci-package.sh dev|beta|stable
set -euo pipefail

TRACK="$1"
SRC="$(cd "$(dirname "$0")/.." && pwd)"
REF="${GITHUB_REF_NAME:?}"
REGISTRY="https://git.breadway.dev/api/packages/Breadway/arch"
git config --global --add safe.directory '*'
cd "$SRC"

case "$TRACK" in
  dev)
    # One patch above the newest release, so: dev < rc < release.
    last="$(git ls-remote --tags --refs origin 'v*' | sed 's#.*/v##' | grep -E '^[0-9]+\.[0-9]+\.[0-9]+$' | sort -V | tail -1)"
    VERSION="${last%.*}.$((${last##*.} + 1))dev$(TZ=UTC git show -s --date=format-local:%Y%m%d%H%M%S --format=%cd HEAD)"
    GROUP=breadlock-dev ;;
  beta)
    [[ $REF =~ ^v([0-9]+\.[0-9]+\.[0-9]+)-rc\.([0-9]+)$ ]] || { echo "not a release candidate tag: $REF" >&2; exit 1; }
    VERSION="${BASH_REMATCH[1]}rc${BASH_REMATCH[2]}"
    GROUP=breadlock-beta ;;
  stable)
    [[ $REF =~ ^v([0-9]+\.[0-9]+\.[0-9]+)$ ]] || { echo "not a release tag: $REF" >&2; exit 1; }
    VERSION="${BASH_REMATCH[1]}"
    GROUP=os
    bash "$SRC/packaging/check-promotion.sh" "$VERSION" ;;
  *) echo "unknown track: $TRACK" >&2; exit 1 ;;
esac

pacman -Syu --noconfirm base-devel git rust cargo libgit2 openssl pam wayland libxkbcommon gtk4
id builder >/dev/null 2>&1 || useradd -m builder
git archive --format=tar.gz --prefix="breadlock-${VERSION}/" HEAD > "packaging/arch/breadlock-${VERSION}.tar.gz"
SHA="$(sha256sum "packaging/arch/breadlock-${VERSION}.tar.gz" | awk '{print $1}')"
sed -i "s/^pkgver=.*/pkgver=${VERSION}/; s/^sha256sums=.*/sha256sums=('${SHA}')/" packaging/arch/PKGBUILD
chown -R builder:builder "$SRC"
su builder -c "cd '$SRC/packaging/arch' && makepkg -f --noconfirm"
PKG="$(find "$SRC/packaging/arch" -name 'breadlock-*.pkg.tar.zst' | head -1)"

mkdir -p /tmp/breadlock-pkg
cp "$PKG" /tmp/breadlock-pkg/
echo "$VERSION" > /tmp/breadlock-pkg/VERSION

code="$(curl -sS -o /tmp/upload.log -w '%{http_code}' -X PUT \
  -H "Authorization: token ${PUBLISH_TOKEN:?}" -H "Content-Type: application/octet-stream" \
  --data-binary "@${PKG}" "${REGISTRY}/${GROUP}")"
# 409: this exact version is already there, as on a re-run.
[[ $code == 201 || $code == 409 ]] || { cat /tmp/upload.log >&2; echo "upload failed: HTTP $code" >&2; exit 1; }
echo "published breadlock ${VERSION} to ${GROUP}"
