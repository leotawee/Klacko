#!/bin/sh
# Checks the MSI that `make windows` just built, on the Mac and in CI before publishing. wixl
# ignores attributes it does not implement without a word, so the tables are read back rather
# than the source trusted.
# Usage: tools/check-msi.sh <file.msi> <version> <Klacko.exe>
set -eu
msi=$1 version=$2 exe=$3
fail() { echo "check-msi: $*" >&2; exit 1; }
table() { msiinfo export "$msi" "$1" | tr -d '\r'; } # the export ends lines with CRLF
row() { table "$1" | awk -F'\t' -v key="$2" 'toupper($1) == toupper(key)'; } # GUIDs differ in case per table
cell() { row "$1" "$2" | cut -f"$3"; }
expect() { [ "$2" = "$3" ] || fail "$1: got '$2', wanted '$3'"; } # <what> <actual> <wanted>
count() { table "$1" | sed 1,3d | grep -c . || true; }

expect "version inside the package" "$(cell Property ProductVersion 2)" "$version"
expect "product name" "$(cell Property ProductName 2)" "Klacko"
expect "installs per user" "$(cell Property ALLUSERS 2) $(cell Property MSIINSTALLPERUSER 2)" "2 1"
expect "64-bit package" "$(msiinfo suminfo "$msi" | sed -n 's/^Template: //p')" "x64;1033"
expect "an earlier Klacko is replaced, not kept side by side" \
    "$(cell Upgrade "$(cell Property UpgradeCode 2)" 3)" "$version"

expect "files in the package" "$(count File)" "1"
expect "installed program" "$(cell File KlackoExe 3)" "Klacko.exe"
expect "the program is this build, not an older one" "$(cell File KlackoExe 4)" "$(wc -c < "$exe" | tr -d ' ')"
# wixl leaves File.Version empty, and Windows Installer never replaces a versioned file with an
# unversioned one: with a version resource in the exe the next update would remove Klacko.
expect "file version in the package" "$(cell File KlackoExe 5)" ""
if LC_ALL=C tr -d '\000' < "$exe" | LC_ALL=C grep -aq VS_VERSION_INFO; then
    fail "Klacko.exe carries a version resource: updates would remove it instead of replacing it"
fi
expect "Start Menu shortcut" "$(cell Shortcut StartMenu 2)/$(cell Shortcut StartMenu 5)" \
    "ProgramMenuFolder/[INSTALLFOLDER]Klacko.exe"

for action in CloseKlacko LaunchKlacko ForgetKlacko; do
    expect "$action comes from the installer DLL" "$(cell CustomAction $action 3)/$(cell CustomAction $action 4)" \
        "InstallerCA/$action"
done
sequence() { cell InstallExecuteSequence "$1" 3; }
[ "$(sequence LaunchConditions)" -lt "$(sequence CloseKlacko)" ] &&
    [ "$(sequence CloseKlacko)" -lt "$(sequence InstallValidate)" ] ||
    fail "CloseKlacko must run after LaunchConditions and before InstallValidate: $(sequence CloseKlacko)"
[ "$(sequence LaunchKlacko)" -gt "$(sequence InstallFinalize)" ] ||
    fail "LaunchKlacko must run after InstallFinalize: $(sequence LaunchKlacko)"

expect "the start-up entry goes on uninstall, not on upgrade" "$(cell InstallExecuteSequence ForgetKlacko 2)" \
    'REMOVE="ALL" AND NOT UPGRADINGPRODUCTCODE'

echo "check-msi: ok ($msi, version $version)"
