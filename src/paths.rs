//! Emplacements des fichiers de hdg-share, selon XDG.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::Context as _;

pub(crate) fn home() -> anyhow::Result<PathBuf> {
    env::home_dir().filter(|path| path.is_absolute()).context("dossier personnel inconnu")
}

fn xdg(variable: &str, fallback: &str) -> anyhow::Result<PathBuf> {
    let set = env::var_os(variable).map(PathBuf::from).filter(|path| path.is_absolute());
    set.map_or_else(|| Ok(home()?.join(fallback)), Ok)
}

pub(crate) fn config() -> anyhow::Result<PathBuf> {
    Ok(xdg("XDG_CONFIG_HOME", ".config")?.join("hdg-share/config.toml"))
}

/// Dossier de l'identité et des appareils approuvés.
pub(crate) fn state() -> anyhow::Result<PathBuf> {
    Ok(xdg("XDG_STATE_HOME", ".local/state")?.join("hdg-share"))
}

pub(crate) fn socket() -> anyhow::Result<PathBuf> {
    let folder = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR n'est pas défini")?;
    Ok(PathBuf::from(folder).join("hdg-share.sock"))
}

/// Dossier « Téléchargements » du bureau.
pub(crate) fn downloads() -> anyhow::Result<PathBuf> {
    let home = home()?;
    let list =
        fs::read_to_string(xdg("XDG_CONFIG_HOME", ".config")?.join("user-dirs.dirs")).unwrap_or_default();
    Ok(user_dir(&list, "XDG_DOWNLOAD_DIR", &home).unwrap_or_else(|| home.join("Downloads")))
}

/// Lit une ligne `XDG_DOWNLOAD_DIR="$HOME/Téléchargements"`.
fn user_dir(list: &str, key: &str, home: &Path) -> Option<PathBuf> {
    let value =
        list.lines().find_map(|line| line.trim().strip_prefix(key)?.trim_start().strip_prefix('='))?;
    expand(value.trim().trim_matches('"'), home)
}

/// Chemin absolu, dont le début peut être `~` ou `$HOME`.
pub(crate) fn expand(text: &str, home: &Path) -> Option<PathBuf> {
    for prefix in ["$HOME", "~"] {
        match text.strip_prefix(prefix) {
            Some("") => return Some(home.to_owned()),
            Some(rest) if rest.starts_with('/') => return Some(home.join(rest.trim_start_matches('/'))),
            _ => {}
        }
    }
    Some(PathBuf::from(text)).filter(|path| path.is_absolute())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_downloads_folder_follows_the_desktop() {
        let home = Path::new("/home/x");
        let list =
            "# commentaire\nXDG_DESKTOP_DIR=\"$HOME/Bureau\"\nXDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\"\n";
        assert_eq!(user_dir(list, "XDG_DOWNLOAD_DIR", home), Some("/home/x/Téléchargements".into()));
        assert_eq!(user_dir("XDG_DOWNLOAD_DIR=\"/data\"", "XDG_DOWNLOAD_DIR", home), Some("/data".into()));
        assert_eq!(user_dir("XDG_DOWNLOAD_DIR=\"relatif\"", "XDG_DOWNLOAD_DIR", home), None);
        assert_eq!(expand("~", home), Some(home.into()));
        assert_eq!(expand("~autre/x", home), None);
    }
}
