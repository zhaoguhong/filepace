#!/bin/bash
# Run only on a trusted release runner, after both platform checks.
set -euo pipefail
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml | head -1)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
bundle=$1
win="Filepace_${version}_x64-setup.exe"
# The native updater preserves the installed bundle's architecture.
installers=("Filepace_${version}_aarch64.dmg" "Filepace_${version}_x64.dmg" "$win" "Filepace_${version}_universal.dmg")
for arch in aarch64 x64 universal; do
    installers+=("Filepace_${version}_${arch}.app.zip")
done
archive=Filepace.app.tar.gz
public=$(cat packaging/update.pub)
umask 077
temp=$(mktemp -d)
trap 'rm -rf -- "$temp"' EXIT
printf '%s' "$FILEPACE_UPDATE_SIGNING_KEY" | base64 --decode > "$temp/key"
unset FILEPACE_UPDATE_SIGNING_KEY
for name in "${installers[@]}"; do
    bash packaging/sign-update.sh "$temp/key" "$bundle/$name" <<< ""
done
# Tauri requires a base64 envelope and TAB-delimited authenticated version.
for name in "$archive" "$win"; do
    test -s "$bundle/$name" && test ! -L "$bundle/$name" || exit 2
    minisign -S -s "$temp/key" -m "$bundle/$name" -x "$temp/$name.sig" \
        -t "timestamp:$(date +%s)"$'\t'"file:$name"$'\t'"version:$version" <<< ""
    minisign -V -P "$public" -m "$bundle/$name" -x "$temp/$name.sig"
done
mkdir "$bundle/updates"
for name in "${installers[@]}"; do
    mv "$bundle/$name.sig" "$bundle/updates/"
done
python3 - "$version" "$temp" "$bundle/updates" "${installers[@]}" <<'PY'
import base64, json, os, pathlib, sys
version, private, output, *installers = sys.argv[1:]
release = f'https://github.com/zhaoguhong/filepace/releases/download/v{version}'
# Mirror only the fields validated by the native release selector.
folder = pathlib.Path(output)
assets = []
for name in installers:
    for path in (folder.parent / name, folder / (name + '.sig')):
        assets.append(dict(name=path.name, size=path.stat().st_size, state='uploaded',
                           browser_download_url=f'{release}/{path.name}'))
notes = os.environ.get('FILEPACE_RELEASE_NOTES', '').strip()
notes_path = pathlib.Path('docs/updates') / f'{version}.txt'
if not notes and notes_path.is_file():
    notes = notes_path.read_text(encoding='utf-8').strip()
if len(notes) > 4096:
    raise SystemExit('Update notes exceed 4096 characters')
native = dict(tag_name=f'v{version}', draft=False, prerelease=False, assets=assets, notes=notes)
(folder / 'native-latest.json').write_text(json.dumps(native, ensure_ascii=False, indent=2) + '\n')
platforms = {}
for target, name in [('darwin-aarch64','Filepace.app.tar.gz'),('windows-x86_64', f'Filepace_{version}_x64-setup.exe')]:
    sig = base64.b64encode((pathlib.Path(private) / (name + '.sig')).read_bytes()).decode()
    platforms[target] = dict(url=f'{release}/{name}', signature=sig)
    if target == 'darwin-aarch64':
        (pathlib.Path(output) / (name + '.sig')).write_text(sig)
(pathlib.Path(output) / 'latest.json').write_text(json.dumps(dict(version=version, platforms=platforms), indent=2)+'\n')
PY
manifest="$bundle/updates/native-latest.json"
minisign -S -s "$temp/key" -m "$manifest" -x "$manifest.sig" \
    -t "filepace-native version:$version file:native-latest.json" <<< ""
minisign -V -P "$public" -m "$manifest" -x "$manifest.sig"
