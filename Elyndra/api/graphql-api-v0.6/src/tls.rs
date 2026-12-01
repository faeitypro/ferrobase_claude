//! Préparation du certificat TLS (génération auto d'un certificat auto-signé si absent).

use crate::config::Config;
use anyhow::{bail, Context, Result};

pub fn ensure_certificate(cfg: &Config) -> Result<()> {
    let have_cert = cfg.tls_cert_path.exists();
    let have_key = cfg.tls_key_path.exists();
    if have_cert && have_key {
        return Ok(());
    }
    if have_cert != have_key {
        bail!(
            "Un seul des deux fichiers TLS existe ({} / {}). Fournis les deux, ou supprime le fichier restant pour régénérer un certificat auto-signé.",
            cfg.tls_cert_path.display(),
            cfg.tls_key_path.display()
        );
    }
    if !cfg.tls_auto_self_signed {
        bail!(
            "Certificat TLS introuvable ({}). Fournis-le ou mets TLS_AUTO_SELF_SIGNED=true.",
            cfg.tls_cert_path.display()
        );
    }

    let names = if cfg.tls_self_signed_names.is_empty() {
        vec!["localhost".to_string()]
    } else {
        cfg.tls_self_signed_names.clone()
    };
    let certified = rcgen::generate_simple_self_signed(names.clone())
        .context("Génération du certificat auto-signé impossible")?;

    for p in [&cfg.tls_cert_path, &cfg.tls_key_path] {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
    }
    // Écriture atomique (fichier temporaire puis renommage) : jamais de fichier tronqué en cas d'interruption.
    write_atomic(&cfg.tls_key_path, certified.key_pair.serialize_pem().as_bytes(), true)?;
    write_atomic(&cfg.tls_cert_path, certified.cert.pem().as_bytes(), false)?;
    tracing::warn!(
        "Certificat auto-signé généré pour {:?}. Pour un usage public avec de vrais clients, \
         remplace-le par un certificat valide (Let's Encrypt) ou place l'API derrière un reverse proxy.",
        names
    );
    Ok(())
}

fn write_atomic(path: &std::path::Path, data: &[u8], secret: bool) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    #[cfg(unix)]
    if secret {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = secret;
    std::fs::rename(&tmp, path)
}
