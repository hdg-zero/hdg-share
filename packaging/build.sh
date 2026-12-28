#!/usr/bin/env bash
# Construit le paquet Arch du dernier commit dans un conteneur, puis l'y installe pour essai.
#
#   packaging/build.sh DOSSIER    écrit DOSSIER/hdg-share-x86_64.pkg.tar.zst
#
# Le PKGBUILD récupère l'étiquette de la version ; ici, seule la source est remplacée par le
# dépôt local, pour vérifier un paquet avant de publier.
set -euo pipefail

readonly package=hdg-share-x86_64.pkg.tar.zst

inside() {
  # Arch ne prend pas en charge les mises à jour partielles : tout est mis à jour.
  # Les dépendances viennent toutes du PKGBUILD : un oubli y est ainsi détecté.
  local dependencies
  # shellcheck disable=SC1091,SC2154
  dependencies=$(source /depot/packaging/PKGBUILD && printf '%s\n' "${depends[@]}" "${makedepends[@]}")
  # shellcheck disable=SC2086  # un nom de paquet par mot
  pacman -Syu --noconfirm --needed base-devel $dependencies
  # makepkg refuse de tourner en root.
  useradd --create-home constructeur
  git config --system --add safe.directory '*'
  local work=/home/constructeur/paquet commit version
  mkdir "$work"
  # Le commit est désigné : sur une étiquette, le dépôt n'a pas de branche courante.
  commit=$(git -C /depot rev-parse HEAD)
  sed "s|^source=.*|source=(\"hdg-share::git+file:///depot#commit=$commit\")|" /depot/packaging/PKGBUILD > "$work/PKGBUILD"
  chown -R constructeur "$work"
  SOURCE_DATE_EPOCH=$(git -C /depot log -1 --format=%ct)
  export SOURCE_DATE_EPOCH
  (cd "$work" && runuser -u constructeur -- env HOME=/home/constructeur makepkg --noconfirm)

  pacman -U --noconfirm "$work"/hdg-share-*.pkg.tar.zst
  version=$(sed -n 's/^pkgver=//p' "$work/PKGBUILD")
  [[ "$(hdg-share --version)" == "hdg-share $version" ]]
  [[ -f /usr/share/hdg-share/ui/shell.qml && -f /usr/share/applications/hdg-share.desktop ]]
  # Le service est fourni, jamais activé d'office.
  XDG_RUNTIME_DIR=/run systemd-analyze verify --user /usr/lib/systemd/user/hdg-share-agent.service
  [[ ! -e /usr/lib/systemd/user/graphical-session.target.wants/hdg-share-agent.service ]]
  install -m644 "$work"/hdg-share-*.pkg.tar.zst "/sortie/$package"
}

if [[ "${1:-}" == --inside ]]; then
  inside
  exit
fi

output=${1:?usage : packaging/build.sh DOSSIER}
mkdir -p "$output"
output=$(realpath "$output")
cd "$(dirname "$0")/.."
engine=$(command -v docker || command -v podman) || {
  echo "podman ou docker est requis." >&2
  exit 1
}
"$engine" run --rm --volume "$PWD:/depot:ro" --volume "$output:/sortie" \
  docker.io/library/archlinux:latest bash /depot/packaging/build.sh --inside
