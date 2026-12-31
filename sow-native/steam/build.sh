#!/usr/bin/env bash
# Desktop builds for Steam: the Jest bundle of the version production published, with Steam in the
# place of Jest's SDK (steam_sdk.js). It has no web checkout or outside store, which Steam does not
# allow; gems are charged by Steam. Nothing here uploads anything, unlike `./sow jest`.
#
#   sow-native/steam/build.sh                            build Windows and Linux
#   STEAM_APP_ID=1234560 sow-native/steam/build.sh       also write the SteamPipe scripts
#
# Depots default to Steam's own numbering (app+1 Windows, app+2 Linux); override with
# STEAM_DEPOT_WINDOWS / STEAM_DEPOT_LINUX.
set -euo pipefail

ELECTRON_VERSION=44.11.2
PACKAGER_VERSION=20.3.1
root="$(cd "$(dirname "$0")/../.." && pwd)"
src="${root}/dist/jest"
released="${root}/dist/.released"
out="${root}/dist/steam"
app="${out}/app"

[[ -f "${released}/.sow-snapshot" ]] || { echo "dist/.released is missing: production has not published from here" >&2; exit 1; }
if [[ ! "${src}/index.html" -nt "${released}/.sow-snapshot" ]]; then
  (
    cd "${released}"
    # Same steps as `./sow jest`, without its upload.
    find . -type f ! -name .sow-snapshot -exec touch {} +
    export CARGO_TARGET_DIR="${root}/target/deploy-source"
    cargo build -p sow-dist
    "${CARGO_TARGET_DIR}/debug/sow" jest
  )
fi
version="$(node -p 'JSON.parse(require("fs").readFileSync(process.argv[1], "utf8")).version' "${src}/game-manifest.json")"

rm -rf "${app}" "${out}/windows" "${out}/linux" "${out}/packages"
mkdir -p "${app}/icons"
cp "${root}/sow-native/main.js" "${app}/main.js"
cp "${root}/sow-native/icons/128x128.png" "${app}/icons/128x128.png"
cp -r "${src}" "${app}/web"
mkdir "${app}/steam"
cp "${root}/sow-native/steam/browser.js" "${root}/sow-native/steam/preload.js" "${app}/steam/"
cp "${root}/sow-native/steam/steam_sdk.js" "${app}/web/sdk/steam_sdk.js"

node - "${app}" "${version}" <<'JS'
const fs = require('fs');
const [app, version] = process.argv.slice(2);
fs.writeFileSync(`${app}/package.json`, JSON.stringify({
  name: 'shackles-of-war',
  productName: 'Shackles of War',
  version,
  main: 'main.js',
}, null, 2));
const index = `${app}/web/index.html`;
let html = fs.readFileSync(index, 'utf8');
const swap = (from, to) => {
  if (html.split(from).length !== 2) throw new Error(`expected exactly once in index.html: ${from}`);
  html = html.replace(from, () => to);
};
swap('src="https://cdn.jest.com/sdk/latest/jestsdk.js"', 'src="sdk/steam_sdk.js"');
swap('window.SOW_PORTAL = "jest";', 'window.SOW_NATIVE = true; window.SOW_PORTAL = "jest";');
fs.writeFileSync(index, html);
// The sign-in prompt names the platform.
for (const locale of fs.readdirSync(`${app}/web/locales`).filter((name) => name !== 'index.json')) {
  const file = `${app}/web/locales/${locale}`;
  const text = fs.readFileSync(file, 'utf8');
  const named = text.replace(/("(?:menu\.)?save_progress_(?:body|login)_jest"\s*:\s*")([^"]*)/g, (_all, key, value) => key + value.replace('Jest', 'Steam'));
  if (named.split('Steam').length !== 3) throw new Error(`expected two platform names in locale ${locale}`);
  fs.writeFileSync(file, named);
}
JS

pack() {
  npx --yes "@electron/packager@${PACKAGER_VERSION}" "${app}" "Shackles of War" \
    --platform="$1" --arch=x64 --electron-version="${ELECTRON_VERSION}" --no-asar --no-prune \
    --executable-name=ShacklesOfWar --app-version="${version}" --icon="${root}/sow-native/icons/icon.ico" \
    --app-copyright="World of Unreal" --win32metadata.CompanyName="World of Unreal" \
    --win32metadata.FileDescription="Shackles of War" --out="${out}/packages" --overwrite
}
pack win32 & win=$!
pack linux & linux=$!
wait "${win}"
wait "${linux}"
mv "${out}/packages/Shackles of War-win32-x64" "${out}/windows"
mv "${out}/packages/Shackles of War-linux-x64" "${out}/linux"
rm -rf "${out}/packages" "${app}"
# Steam cannot install the root-owned sandbox helper; without the file Chromium uses the kernel's own sandbox.
rm -f "${out}/linux/chrome-sandbox"

if [[ -n "${STEAM_APP_ID:-}" ]]; then
  [[ "${STEAM_APP_ID}" =~ ^[0-9]+$ ]] || { echo "STEAM_APP_ID must be a number" >&2; exit 1; }
  mkdir -p "${out}/scripts" "${out}/output"
  sed -e "s/__APP_ID__/${STEAM_APP_ID}/g" -e "s/__VERSION__/${version}/g" \
    -e "s/__DEPOT_WINDOWS__/${STEAM_DEPOT_WINDOWS:-$((STEAM_APP_ID + 1))}/g" \
    -e "s/__DEPOT_LINUX__/${STEAM_DEPOT_LINUX:-$((STEAM_APP_ID + 2))}/g" \
    "${root}/sow-native/steam/app_build.vdf.template" > "${out}/scripts/app_build.vdf"
  echo "SteamPipe script: ${out}/scripts/app_build.vdf"
fi
echo "Steam builds ${version}: ${out}/windows and ${out}/linux"
