#!/bin/sh
# Run once, by the repository owner: copies the two release signing keys into the GitHub
# "release" environment, which only v* tags can use and only after the owner approves.
# Anyone who controls that GitHub account can then ship updates to every user.
set -eu
repo=leotawee/ThocKey
env=repos/$repo/environments/release

# "security export" takes every identity in the keychain, so insist there is only ours.
[ "$(security find-identity "$HOME/Library/Keychains/login.keychain-db" | grep -cE '^ +[0-9]+\) ')" = 1 ] ||
	{ echo "more than one identity in the login keychain; export Thock Signing by hand" >&2; exit 1; }

me=$(gh api user -q .id)
printf '{"reviewers":[{"type":"User","id":%s}],"deployment_branch_policy":{"protected_branches":false,"custom_branch_policies":true}}' "$me" |
	gh api -X PUT "$env" --input - >/dev/null
gh api "$env/deployment-branch-policies" -q '.branch_policies[].name' | grep -qx 'v*' ||
	gh api -X POST "$env/deployment-branch-policies" -f name='v*' -f type=tag >/dev/null

umask 077
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
password=$(openssl rand -hex 24)
security export -k "$HOME/Library/Keychains/login.keychain-db" -t identities -f pkcs12 -P "$password" -o "$tmp/sign.p12"
base64 -i "$tmp/sign.p12" | gh secret set SIGN_P12 -R "$repo" --env release
printf %s "$password" | gh secret set SIGN_P12_PASSWORD -R "$repo" --env release
base64 -i "$HOME/.config/thock/update.key" | gh secret set UPDATE_KEY -R "$repo" --env release
echo "done: approve each release under https://github.com/$repo/actions"
