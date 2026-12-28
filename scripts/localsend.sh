#!/usr/bin/env bash
# Compile le client en ligne de commande de LocalSend, qui joue le téléphone dans les essais.
#
#   scripts/localsend.sh [DOSSIER]    écrit DOSSIER/localsend-cli (target/localsend par défaut)
set -euo pipefail

# Commit épinglé : les essais ne changent pas sans qu'on l'ait voulu.
readonly commit=0ec50e5829e8cdb3e8b53379b25edccbdb42f47d

cd "$(dirname "${BASH_SOURCE[0]}")/.."
folder=${1:-target/localsend}
mkdir -p "$folder"
folder=$(realpath "$folder")
[[ -x "$folder/localsend-cli" && "$(cat "$folder/commit" 2>/dev/null)" == "$commit" ]] && exit

sources=$(mktemp -d)
trap 'rm -rf "$sources"' EXIT
# Pas de « cargo install --git » : il téléchargerait aussi le sous-module de Flutter, inutile ici.
git -C "$sources" init --quiet
git -C "$sources" fetch --quiet --depth 1 https://github.com/localsend/localsend.git "$commit"
git -C "$sources" checkout --quiet FETCH_HEAD
(cd "$sources" && CARGO_TARGET_DIR="$sources/target" cargo build --locked --release --package localsend-cli)
install -m755 "$sources/target/release/localsend-cli" "$folder/"
echo "$commit" >"$folder/commit"
