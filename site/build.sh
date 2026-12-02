#!/bin/sh
# Build the site: the wasm engine plus the static web app into site/public.
set -e
cd "$(dirname "$0")/.."
CARGO_TARGET_DIR=target-wasm cargo build --profile wasm --lib --target wasm32-unknown-unknown
rm -rf site/public && mkdir -p site/public/pkg
wasm-bindgen --target web --out-dir site/public/pkg target-wasm/wasm32-unknown-unknown/wasm/aspic.wasm
cp web/*.html web/*.css web/*.js web/*.svg web/robots.txt web/sitemap.xml site/public/
cp web/*.png site/public/
# Landing pages live as <slug>/index.html so the canonical trailing-slash URL answers 200
# (html_handling auto-trailing-slash); samples/ holds the one-click demo PDF.
for d in web/*/; do cp -r "$d" site/public/; done
cp site/public-claim.js site/public/claim.js
PUB=$(grep -o '"LICENCE_PUBLIC_KEY": "[^"]*"' site/wrangler.jsonc | cut -d'"' -f4)
sed -i "s/__ASPIC_PUBLIC_KEY__/$PUB/" site/public/licence.js
echo "site/public built"
