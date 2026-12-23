#!/bin/sh
# Compile Ponton.
#
#   creer-app.sh           fabrique dist/Ponton.dmg, signé anonymement, à distribuer
#   creer-app.sh --local   fabrique dist/Ponton.app, signée par le certificat de
#                          développement de ce Mac : macOS garde alors les autorisations
#                          d'une compilation à l'autre. À ne pas distribuer, car ce
#                          certificat identifie son auteur.
set -eu
cd "$(dirname "$0")/.."
PATH="$HOME/.cargo/bin:$PATH"

identite=-
if [ "${1:-}" = "--local" ]; then
    identite=$(security find-identity -v -p codesigning | awk '/Apple Development/ { print $2; exit }')
    [ -n "$identite" ] || { echo "Aucun certificat « Apple Development » sur ce Mac." >&2; exit 1; }
fi

# Sans cela, les messages d'erreur de Rust garderaient les chemins de ce Mac.
sep=$(printf '\037')
CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME/.cargo=/cargo${sep}--remap-path-prefix=$PWD=/ponton" \
    cargo build --release --locked
if [ ! -f paquet/Ponton.icns ]; then
    tmp=$(mktemp -d)
    swift paquet/icone.swift "$tmp/Ponton.iconset"
    iconutil -c icns "$tmp/Ponton.iconset" -o paquet/Ponton.icns
    rm -r "$tmp"
fi

image=$(mktemp -d)
trap 'rm -rf "$image"' EXIT
app="$image/Ponton.app"
mkdir -p dist "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/ponton "$app/Contents/MacOS/ponton"
cp paquet/Info.plist "$app/Contents/Info.plist"
cp -R paquet/Ponton.icns paquet/fr.lproj paquet/en.lproj LICENSE "$app/Contents/Resources/"
codesign --force --sign "$identite" "$app"

if [ "$identite" != - ]; then
    rm -rf dist/Ponton.app
    ditto "$app" dist/Ponton.app
    echo "Prêt : dist/Ponton.app"
    exit
fi

# Image disque classique : on glisse Ponton sur le raccourci Applications.
ln -s /Applications "$image/Applications"
hdiutil create -quiet -ov -volname Ponton -srcfolder "$image" -fs HFS+ -format UDZO dist/Ponton.dmg
(cd dist && shasum -a 256 Ponton.dmg > Ponton.dmg.sha256)
echo "Prêt : dist/Ponton.dmg"
