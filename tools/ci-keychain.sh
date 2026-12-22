#!/bin/sh
# CI only: put a code-signing identity into a temporary keychain and trust its certificate.
# Usage: ci-keychain.sh <identity.p12> <password>
set -eu
p12=$1
kc="$RUNNER_TEMP/sign.keychain-db"
pw=$(openssl rand -hex 16)
security create-keychain -p "$pw" "$kc"
security set-keychain-settings -lut 3600 "$kc"
security unlock-keychain -p "$pw" "$kc"
security import "$p12" -k "$kc" -P "$2" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple: -s -k "$pw" "$kc" >/dev/null
security list-keychains -d user -s "$kc" login.keychain-db
security find-certificate -c "Thock Signing" -p "$kc" >"$RUNNER_TEMP/sign.pem"
# codesign only accepts a self-signed certificate once it is trusted; root may do that unprompted.
sudo security add-trusted-cert -d -r trustRoot -p codeSign -k /Library/Keychains/System.keychain "$RUNNER_TEMP/sign.pem"
security find-identity -v -p codesigning | grep '"Thock Signing"'
