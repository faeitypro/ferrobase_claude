//! Connexion aux bases (MySQL/MariaDB ou SQLite choisis par l'URL) et création des tables.

use anyhow::{bail, Context, Result};
use sqlx::{any::AnyPoolOptions, AnyPool, Executor};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    MySql,
    Sqlite,
}

#[derive(Clone)]
pub struct Db {
    pub pool: AnyPool,
    pub kind: Kind,
}

impl Kind {
    fn from_url(url: &str) -> Result<Self> {
        let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
        match scheme.as_str() {
            "mysql" | "mariadb" => Ok(Kind::MySql),
            "sqlite" => Ok(Kind::Sqlite),
            _ => bail!(
                "URL de base non supportée: {:?}. Utilise mysql://user:pass@hote/base ou sqlite://chemin/fichier.db",
                scheme
            ),
        }
    }
}

/// Le schéma d'une URL est insensible à la casse (SQLITE://... == sqlite://...) : on le met en minuscules.
fn normalize_scheme(url: &str) -> String {
    match url.split_once(':') {
        Some((scheme, rest)) => format!("{}:{}", scheme.to_ascii_lowercase(), rest),
        None => url.to_string(),
    }
}

/// Masque le mot de passe d'une URL pour les logs.
pub fn redact(url: &str) -> String {
    if let (Some(scheme_end), Some(at)) = (url.find("://"), url.rfind('@')) {
        let creds_start = scheme_end + 3;
        if at > creds_start {
            let creds = &url[creds_start..at];
            let user = creds.split(':').next().unwrap_or("");
            return format!("{}{}:***{}", &url[..creds_start], user, &url[at..]);
        }
    }
    url.to_string()
}

impl Db {
    pub async fn connect(url: &str, max_connections: u32) -> Result<Self> {
        sqlx::any::install_default_drivers();
        let mut url = normalize_scheme(url);
        let kind = Kind::from_url(&url)?;
        let mut max = max_connections.max(1);

        match kind {
            Kind::MySql => {
                if url.to_ascii_lowercase().starts_with("mariadb://") {
                    url = format!("mysql://{}", &url["mariadb://".len()..]);
                }
            }
            Kind::Sqlite => {
                let rest = url
                    .strip_prefix("sqlite://")
                    .or_else(|| url.strip_prefix("sqlite:"))
                    .unwrap_or("");
                let path = rest.split('?').next().unwrap_or("");
                if path.is_empty() || path == ":memory:" {
                    max = 1; // chaque connexion mémoire est une base distincte
                } else {
                    if let Some(dir) = std::path::Path::new(path).parent() {
                        if !dir.as_os_str().is_empty() {
                            std::fs::create_dir_all(dir).with_context(|| {
                                format!("Création du dossier {} impossible", dir.display())
                            })?;
                        }
                    }
                    if !url.contains("mode=") {
                        url.push(if url.contains('?') { '&' } else { '?' });
                        url.push_str("mode=rwc");
                    }
                }
            }
        }

        let mut opts = AnyPoolOptions::new().max_connections(max);
        if kind == Kind::Sqlite {
            opts = opts.after_connect(|conn, _meta| {
                Box::pin(async move {
                    conn.execute("PRAGMA busy_timeout = 5000").await?;
                    conn.execute("PRAGMA foreign_keys = ON").await?;
                    // WAL : lectures concurrentes pendant une écriture (ignoré pour :memory:)
                    let _ = conn.execute("PRAGMA journal_mode = WAL").await;
                    Ok(())
                })
            });
        }

        let pool = opts
            .connect(&url)
            .await
            .with_context(|| format!("Connexion impossible à {}", redact(&url)))?;
        Ok(Db { pool, kind })
    }

    async fn run(&self, statements: &[&str]) -> Result<()> {
        for s in statements {
            sqlx::query(s).execute(&self.pool).await?;
        }
        Ok(())
    }

    /// Tables d'authentification (utilisateurs + tokens).
    pub async fn migrate_auth(&self) -> Result<()> {
        match self.kind {
            Kind::MySql => {
                self.run(&[
                    "CREATE TABLE IF NOT EXISTS users (
                        id VARCHAR(36) NOT NULL PRIMARY KEY,
                        username VARCHAR(64) NOT NULL,
                        password_hash VARCHAR(255) NOT NULL,
                        name VARCHAR(255) NOT NULL,
                        email VARCHAR(255) NOT NULL,
                        role VARCHAR(16) NOT NULL,
                        created_at BIGINT NOT NULL,
                        UNIQUE KEY uq_users_username (username)
                    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
                    "CREATE TABLE IF NOT EXISTS tokens (
                        token_hash VARCHAR(64) NOT NULL PRIMARY KEY,
                        user_id VARCHAR(36) NOT NULL,
                        created_at BIGINT NOT NULL,
                        expires_at BIGINT NULL,
                        KEY idx_tokens_user (user_id),
                        CONSTRAINT fk_tokens_user FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
                    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
                    "CREATE TABLE IF NOT EXISTS api_keys (
                        id VARCHAR(36) NOT NULL PRIMARY KEY,
                        name VARCHAR(100) NOT NULL,
                        key_hash VARCHAR(64) NOT NULL,
                        user_id VARCHAR(36) NOT NULL,
                        created_at BIGINT NOT NULL,
                        last_used_at BIGINT NULL,
                        UNIQUE KEY uq_api_keys_hash (key_hash),
                        KEY idx_api_keys_user (user_id),
                        CONSTRAINT fk_api_keys_user FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
                    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
                    "CREATE TABLE IF NOT EXISTS ip_bans (
                        ip VARCHAR(64) NOT NULL PRIMARY KEY,
                        reason VARCHAR(255) NOT NULL,
                        created_at BIGINT NOT NULL,
                        expires_at BIGINT NULL
                    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
                ])
                .await
            }
            Kind::Sqlite => {
                self.run(&[
                    "CREATE TABLE IF NOT EXISTS users (
                        id TEXT NOT NULL PRIMARY KEY,
                        username TEXT NOT NULL UNIQUE,
                        password_hash TEXT NOT NULL,
                        name TEXT NOT NULL,
                        email TEXT NOT NULL,
                        role TEXT NOT NULL,
                        created_at INTEGER NOT NULL
                    )",
                    "CREATE TABLE IF NOT EXISTS tokens (
                        token_hash TEXT NOT NULL PRIMARY KEY,
                        user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
                        created_at INTEGER NOT NULL,
                        expires_at INTEGER NULL
                    )",
                    "CREATE INDEX IF NOT EXISTS idx_tokens_user ON tokens (user_id)",
                    "CREATE TABLE IF NOT EXISTS api_keys (
                        id TEXT NOT NULL PRIMARY KEY,
                        name TEXT NOT NULL,
                        key_hash TEXT NOT NULL UNIQUE,
                        user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
                        created_at INTEGER NOT NULL,
                        last_used_at INTEGER NULL
                    )",
                    "CREATE INDEX IF NOT EXISTS idx_api_keys_user ON api_keys (user_id)",
                    "CREATE TABLE IF NOT EXISTS ip_bans (
                        ip TEXT NOT NULL PRIMARY KEY,
                        reason TEXT NOT NULL,
                        created_at INTEGER NOT NULL,
                        expires_at INTEGER NULL
                    )",
                ])
                .await
            }
        }
    }

    /// Tables métier (exemple : posts).
    pub async fn migrate_data(&self) -> Result<()> {
        match self.kind {
            Kind::MySql => {
                self.run(&["CREATE TABLE IF NOT EXISTS posts (
                        id VARCHAR(36) NOT NULL PRIMARY KEY,
                        author_id VARCHAR(36) NOT NULL,
                        title VARCHAR(255) NOT NULL,
                        body TEXT NOT NULL,
                        created_at BIGINT NOT NULL,
                        KEY idx_posts_author (author_id)
                    ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4"])
                    .await
            }
            Kind::Sqlite => {
                self.run(&[
                    "CREATE TABLE IF NOT EXISTS posts (
                        id TEXT NOT NULL PRIMARY KEY,
                        author_id TEXT NOT NULL,
                        title TEXT NOT NULL,
                        body TEXT NOT NULL,
                        created_at INTEGER NOT NULL
                    )",
                    "CREATE INDEX IF NOT EXISTS idx_posts_author ON posts (author_id)",
                ])
                .await
            }
        }
    }
}
