//! Identité de ce poste : une clé et un certificat autosigné, créés une fois. Comme pour tout appareil
//! LocalSend, l'empreinte SHA-256 du certificat est le seul nom qui compte.

use std::{
    fmt::Write as _,
    fs,
    io::{ErrorKind, Write as _},
    os::unix::fs::OpenOptionsExt as _,
    path::Path,
};

use anyhow::Context as _;
use aws_lc_rs::digest;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject as _};

pub(crate) struct Identity {
    pub certificate: CertificateDer<'static>,
    pub key: PrivateKeyDer<'static>,
    pub fingerprint: String,
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02X}");
        text
    })
}

/// Empreinte d'un certificat, au format de LocalSend.
pub(crate) fn fingerprint(certificate: &CertificateDer<'_>) -> String {
    hex(digest::digest(&digest::SHA256, certificate).as_ref())
}

impl Identity {
    /// Lit l'identité, ou la crée au premier lancement. Un fichier illisible est une erreur : en changer
    /// sans le dire ferait de ce poste un inconnu pour le téléphone.
    pub(crate) fn load(folder: &Path) -> anyhow::Result<Self> {
        let path = folder.join("identity.pem");
        let pem = match fs::read_to_string(&path) {
            Ok(pem) => pem,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let pem = generate()?;
                write_private(folder, "identity.pem", pem.as_bytes())?;
                pem
            }
            Err(error) => return Err(error).with_context(|| format!("lecture de {}", path.display())),
        };
        Self::read(&pem).with_context(|| format!("identité invalide : {}", path.display()))
    }

    fn read(pem: &str) -> anyhow::Result<Self> {
        let certificate = CertificateDer::from_pem_slice(pem.as_bytes())?;
        let key = PrivateKeyDer::from_pem_slice(pem.as_bytes())?;
        let fingerprint = fingerprint(&certificate);
        Ok(Self { certificate, key, fingerprint })
    }
}

/// Clé P-256, plus rapide et plus légère que la clé RSA de l'application, qui accepte les deux.
fn generate() -> anyhow::Result<String> {
    let key = rcgen::KeyPair::generate()?;
    let mut parameters = rcgen::CertificateParams::default();
    // Même nom que les autres appareils : celui de la machine n'a pas à être lisible par tout le réseau.
    parameters.distinguished_name.push(rcgen::DnType::CommonName, "LocalSend User");
    let certificate = parameters.self_signed(&key)?;
    Ok(certificate.pem() + &key.serialize_pem())
}

/// Remplace un fichier d'un coup : une coupure laisse l'ancien ou le nouveau, jamais un morceau.
pub(crate) fn write_private(folder: &Path, name: &str, content: &[u8]) -> anyhow::Result<()> {
    let temporary = folder.join(format!(".{name}.tmp"));
    let write = || {
        fs::create_dir_all(folder)?;
        let _ = fs::remove_file(&temporary);
        let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temporary)?;
        file.write_all(content)?;
        file.sync_all()?;
        fs::rename(&temporary, folder.join(name))
    };
    write().inspect_err(|_| drop(fs::remove_file(&temporary))).with_context(|| format!("écriture de {name}"))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn the_identity_is_created_once_and_private() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path().join("état");
        let first = Identity::load(&folder).unwrap();
        assert_eq!(first.fingerprint.len(), 64);
        assert_eq!(Identity::load(&folder).unwrap().fingerprint, first.fingerprint);
        let file = folder.join("identity.pem");
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        fs::write(&file, "abîmé").unwrap();
        assert!(Identity::load(&folder).is_err());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    }
}
