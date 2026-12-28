//! Produit les pages de manuel et les complétions, pour le paquet : `cargo run --example assets -- DOSSIER`.

use std::{env, fs, io, path::PathBuf};

use clap::CommandFactory as _;
use clap_complete::Shell;
use hdg_share::cli::Cli;

fn main() -> io::Result<()> {
    let folder: PathBuf = env::args_os().nth(1).ok_or_else(|| io::Error::other("dossier attendu"))?.into();
    fs::create_dir_all(&folder)?;
    let mut command = Cli::command();
    for shell in [Shell::Bash, Shell::Zsh, Shell::Fish] {
        clap_complete::generate_to(shell, &mut command, "hdg-share", &folder)?;
    }
    clap_mangen::generate_to(Cli::command(), &folder)
}
