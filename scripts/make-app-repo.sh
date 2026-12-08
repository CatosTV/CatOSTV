#!/usr/bin/env bash
# Make the signed CatosTV app repository.
#
#   scripts/make-app-repo.sh OUTDIR --key KEYID \
#       [--cattube TARBALL SHA256] [--catfyn TARBALL SHA256] \
#       [--version 1.0.5-1] [--cattube-version V] [--catfyn-version V]
#
# Each TARBALL is the app's own x86_64 release tarball, checked against
# SHA256 before anything is read from it; its top folder must be
# <app>-<version>-x86_64 with bin/<app> and share/<app>/ inside, and
# <version> must be the package version without its release number.
# GPG_PASSPHRASE (if set) unlocks the key.
#
# Writes to OUTDIR (new or empty): catostv-<app>-<version>-x86_64.pkg.tar.zst
# and .sig for each app, catostv-apps.db and .sig (real files, no
# symlinks), catalog.tsv and .sig. Upload in that order to
# https://updates.catostv.com/apps/x86_64/, the database and catalog last
# and uncached, so a TV never sees a catalog whose packages are missing.
set -euo pipefail
usage() { sed -n '2,18p' "$0"; exit 2; }
[[ $# -ge 1 ]] || usage
OUT="$1"; shift
KEY="" VERSION="1.0.5-1"
declare -A TARBALL=() SHA=() PKGVER=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --key) KEY="$2"; shift ;;
    --version) VERSION="$2"; shift ;;
    --cattube|--catfyn) TARBALL[${1#--}]="$2"; SHA[${1#--}]="$3"; shift 2 ;;
    --cattube-version|--catfyn-version) a="${1#--}"; PKGVER[${a%-version}]="$2"; shift ;;
    *) usage ;;
  esac
  shift
done
[[ -n "$KEY" && ${#TARBALL[@]} -gt 0 ]] || usage
if [[ -e "$OUT" && -n "$(ls -A "$OUT")" ]]; then
  echo "$OUT is not empty" >&2; exit 1
fi
for t in bsdtar zstd repo-add gpg sha256sum; do
  command -v "$t" >/dev/null || { echo "needs $t" >&2; exit 1; }
done

declare -A URL=([cattube]=https://github.com/coderastic/CatTube [catfyn]=https://github.com/coderastic/Catfyn)
declare -A NAME=([cattube]=CatTube [catfyn]=Catfyn)
EPOCH="${SOURCE_DATE_EPOCH:-$(date +%s)}"
PACKAGER="CatosTV Releases <releases@catostv.com>"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

sign() {
  gpg --batch --yes ${GPG_PASSPHRASE:+--pinentry-mode loopback --passphrase-fd 3} \
    --local-user "$KEY" --detach-sign -o "$1.sig" "$1" 3<<<"${GPG_PASSPHRASE:-}"
}

PKGS=()
CATALOG=""
for app in cattube catfyn; do
  [[ -n "${TARBALL[$app]:-}" ]] || continue
  ver="${PKGVER[$app]:-$VERSION}"
  [[ "$ver" =~ ^([0-9]+(\.[0-9]+)*)-([0-9]+)$ ]] || { echo "$app: version must look like 1.0.5-1" >&2; exit 2; }
  upstream="${BASH_REMATCH[1]}"
  file="${TARBALL[$app]}"
  [[ "${SHA[$app]}" =~ ^[0-9a-f]{64}$ ]] || { echo "$app: sha256 must be 64 lowercase hex digits" >&2; exit 2; }
  got="$(sha256sum "$file" | cut -d' ' -f1)"
  [[ "$got" == "${SHA[$app]}" ]] || { echo "$app: sha256 of $file is $got, expected ${SHA[$app]}" >&2; exit 1; }

  # Everything under the one expected top folder; only plain files and
  # folders once unpacked.
  top="$app-$upstream-x86_64"
  bad="$(bsdtar -tf "$file" | awk -v top="$top" '
    (index($0, top "/") != 1 && $0 != top) || $0 ~ /(^|\/)\.\.(\/|$)/ { print; exit }')"
  [[ -z "$bad" ]] || { echo "$app: unexpected entry in $file: $bad" >&2; exit 1; }
  ex="$WORK/$app-extract"
  mkdir -p "$ex"
  bsdtar -xf "$file" -C "$ex" --no-same-owner
  src="$ex/$top"
  [[ -x "$src/bin/$app" && -f "$src/bin/$app" ]] || { echo "$app: no bin/$app in $file" >&2; exit 1; }
  [[ -d "$src/share/$app" ]] || { echo "$app: no share/$app/ in $file" >&2; exit 1; }
  [[ -z "$(find "$src" ! -type f ! -type d)" ]] || { echo "$app: links or special files in $file" >&2; exit 1; }

  pkgname="catostv-$app"
  root="$WORK/$app-pkg"
  lib="/usr/lib/catostv/apps/$app"
  mkdir -p "$root$lib" "$root/usr/bin"
  cp -R "$src/." "$root$lib/"
  cat > "$root/usr/bin/$pkgname" <<EOF
#!/bin/sh
# ${NAME[$app]} from the CatosTV app repository ($pkgname).
export ${app^^}_DATA=$lib/share/$app
exec $lib/bin/$app "\$@"
EOF
  chmod 755 "$root/usr/bin/$pkgname"
  chmod -R u=rwX,go=rX "$root"

  size="$(( $(du -sk --apparent-size "$root" | cut -f1) * 1024 ))"
  cat > "$root/.PKGINFO" <<EOF
pkgname = $pkgname
pkgbase = $pkgname
xdata = pkgtype=pkg
pkgver = $ver
pkgdesc = ${NAME[$app]} for CatosTV
url = ${URL[$app]}
builddate = $EPOCH
packager = $PACKAGER
size = $size
arch = x86_64
EOF
  find "$root" -exec touch -h -d "@$EPOCH" {} +
  tar_ids=(--uid 0 --gid 0 --uname root --gname root)
  (
    cd "$root"
    { echo .PKGINFO; find usr | LC_ALL=C sort; } \
      | LANG=C bsdtar -cnf - "${tar_ids[@]}" --format=mtree \
          --options='!all,use-set,type,uid,gid,mode,time,size,md5,sha256,link' -T - \
      | gzip -c -f -n > .MTREE
    touch -d "@$EPOCH" .MTREE
    pkg="$OUT/$pkgname-$ver-x86_64.pkg.tar.zst"
    { printf '%s\n' .PKGINFO .MTREE; find usr | LC_ALL=C sort; } \
      | LANG=C bsdtar -cnf - "${tar_ids[@]}" -T - | zstd -q -19 -T0 -c > "$pkg"
  )
  pkg="$OUT/$pkgname-$ver-x86_64.pkg.tar.zst"
  sign "$pkg"
  PKGS+=("$pkg")
  CATALOG+="$pkgname"$'\t'"$ver"$'\n'
done

# repo-add puts each package's .sig into the database.
repo-add -q --include-sigs "$WORK/catostv-apps.db.tar.gz" "${PKGS[@]}"
cp "$WORK/catostv-apps.db.tar.gz" "$OUT/catostv-apps.db"
sign "$OUT/catostv-apps.db"
printf '%s' "$CATALOG" > "$OUT/catalog.tsv"
sign "$OUT/catalog.tsv"

for f in "${PKGS[@]}" "$OUT/catostv-apps.db" "$OUT/catalog.tsv"; do
  gpg --batch --quiet --verify "$f.sig" "$f" 2>/dev/null || { echo "signature check failed: $f" >&2; exit 1; }
done
echo "Made in $OUT:"
for f in "${PKGS[@]}" "$OUT/catostv-apps.db" "$OUT/catalog.tsv"; do
  echo "  $(basename "$f") $(basename "$f").sig"
done
