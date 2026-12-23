#!/bin/sh
# Checks the MSI that `make windows` just built, on the Mac and in CI before publishing. wixl
# ignores attributes it does not implement without a word, so the tables are read back rather
# than the source trusted.
# Usage: tools/check-msi.sh <file.msi> <version> <thock.exe>
set -eu
msi=$1 version=$2 exe=$3
fail() { echo "check-msi: $*" >&2; exit 1; }
table() { msiinfo export "$msi" "$1" | tr -d '\r'; } # the export ends lines with CRLF
row() { table "$1" | awk -F'\t' -v key="$2" 'toupper($1) == toupper(key)'; } # GUIDs differ in case per table
cell() { row "$1" "$2" | cut -f"$3"; }
expect() { [ "$2" = "$3" ] || fail "$1: got '$2', wanted '$3'"; } # <what> <actual> <wanted>
count() { table "$1" | sed 1,3d | grep -c . || true; }

expect "version inside the package" "$(cell Property ProductVersion 2)" "$version"
expect "product name" "$(cell Property ProductName 2)" "ThocKey"
expect "installs per user" "$(cell Property ALLUSERS 2) $(cell Property MSIINSTALLPERUSER 2)" "2 1"
expect "64-bit package" "$(msiinfo suminfo "$msi" | sed -n 's/^Template: //p')" "x64;1033"
expect "an earlier ThocKey is replaced, not kept side by side" \
    "$(cell Upgrade "$(cell Property UpgradeCode 2)" 3)" "$version"

expect "files in the package" "$(count File)" "1"
expect "installed program" "$(cell File ThocKeyExe 3)" "ThocKey.exe"
expect "the program is this build, not an older one" "$(cell File ThocKeyExe 4)" "$(wc -c < "$exe" | tr -d ' ')"
expect "Start Menu shortcut" "$(cell Shortcut StartMenu 2)/$(cell Shortcut StartMenu 5)" \
    "ProgramMenuFolder/[INSTALLFOLDER]ThocKey.exe"

for action in CloseThocKey LaunchThocKey ForgetThocKey; do
    expect "$action comes from the installer DLL" "$(cell CustomAction $action 3)/$(cell CustomAction $action 4)" \
        "InstallerCA/$action"
done
sequence() { cell InstallExecuteSequence "$1" 3; }
[ "$(sequence LaunchConditions)" -lt "$(sequence CloseThocKey)" ] &&
    [ "$(sequence CloseThocKey)" -lt "$(sequence InstallValidate)" ] ||
    fail "CloseThocKey must run after LaunchConditions and before InstallValidate: $(sequence CloseThocKey)"
[ "$(sequence LaunchThocKey)" -gt "$(sequence InstallFinalize)" ] ||
    fail "LaunchThocKey must run after InstallFinalize: $(sequence LaunchThocKey)"

expect "the start-up entry goes on uninstall, not on upgrade" "$(cell InstallExecuteSequence ForgetThocKey 2)" \
    'REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE'

echo "check-msi: ok ($msi, version $version)"
