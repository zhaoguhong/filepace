#!/bin/bash
# Sign a final app archive, DMG or NSIS installer, offline. Use the original Filepace
# update key in minisign's secret-key file format. Keep it outside the checkout.
# Usage: bash packaging/sign-update.sh /secure/filepace.key Filepace_0.20.0_aarch64.dmg
# Attach both the exact input file and its .sig sidecar to a regular vX.Y.Z
# release. The legacy feed uses separate signatures.
set -euo pipefail
if [[ $# != 2 ]]; then
    echo "Usage: bash packaging/sign-update.sh SECRET_KEY INSTALLER" >&2
    exit 2
fi
key=$1
installer=$2
name=${installer##*/}
if [[ ! "$name" =~ ^Filepace_([0-9]+\.[0-9]+\.[0-9]+)_((aarch64|x64|universal)\.(dmg|app\.zip)|x64-setup\.exe)$ ]]; then
    echo "Expected a final native Filepace installer with a stable version" >&2
    exit 2
fi
version=${BASH_REMATCH[1]}
[[ -f "$installer" && ! -L "$installer" && -s "$installer" ]] || exit 2
if [[ -e "$installer.sig" || -L "$installer.sig" ]]; then
    echo "A signature already exists for $name" >&2
    exit 2
fi
public="$(cat "$(dirname "$0")/update.pub")"
temporary=$(mktemp "${installer}.sig.XXXXXXXX")
trap 'rm -f "$temporary"' EXIT
minisign -S -s "$key" -m "$installer" -x "$temporary" \
    -t "filepace-native version:$version file:$name"
minisign -V -P "$public" -m "$installer" -x "$temporary"
# Never replace an already published signature.
ln "$temporary" "$installer.sig"
