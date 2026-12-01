//! Configuration : tout vient des variables d'environnement (fichier .env chargé au démarrage).

use anyhow::{bail, Result};
use crate::accounts;
use std::{env, net::IpAddr, path::PathBuf, str::FromStr};

#[derive(Clone, Debug)]
pub struct Config {
    // Réseau
    pub host: String,
    pub port: u16,
    pub trust_proxy_headers: bool,
    pub cors_origins: Vec<String>,
    pub max_body_bytes: usize,
    // GraphQL
    pub graphql_path: String,
    pub version_path: String,
    pub latest_version: String,
    pub enable_graphiql: bool,
    pub enable_introspection: bool,
    pub max_depth: usize,
    pub max_complexity: usize,
    pub max_page_size: i64,
    // TLS
    pub tls_enabled: bool,
    pub tls_cert_path: PathBuf,
    pub tls_key_path: PathBuf,
    pub tls_auto_self_signed: bool,
    pub tls_self_signed_names: Vec<String>,
    // Bases de données
    pub db_auth_url: String,
    pub db_data_url: String,
    pub db_max_connections: u32,
    // Authentification
    pub token_ttl_hours: u64,
    pub allow_non_expiring_tokens: bool,
    pub allow_registration: bool,
    pub password_min_length: usize,
    pub admin_username: String,
    pub admin_password: String,
    pub login_max_attempts: u32,
    pub login_lockout_seconds: u64,
    // Logs
    pub log_level: String,
    pub log_to_file: bool,
    pub log_dir: PathBuf,
    pub log_max_files: usize,
    // Panel d'administration (local uniquement)
    pub panel_enabled: bool,
    pub panel_host: String,
    pub panel_port: u16,
    pub panel_username: String,
    pub panel_password: String,
    pub panel_session_minutes: u64,
    pub panel_login_max_attempts: u32,
    pub panel_lockout_seconds: u64,
    pub panel_allow_non_local: bool,
    pub panel_allowed_hosts: Vec<String>,
    pub request_log_size: usize,
    // Protections
    pub login_max_attempts_per_ip: u32,
    pub login_max_attempts_per_account: u32,
    pub rate_limit_per_minute: u32,
    pub rate_limit_exempt_ips: Vec<IpAddr>,
    pub request_timeout_seconds: u64,
    pub hsts_max_age_seconds: u64,
}

fn in_range<T: PartialOrd + std::fmt::Display + Copy>(key: &str, v: T, min: T, max: T) -> Result<()> {
    if v < min || v > max {
        bail!("{key}={v} hors limites (attendu entre {min} et {max})");
    }
    Ok(())
}

fn get(key: &str, default: &str) -> String {
    match env::var(key) {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => default.to_string(),
    }
}

fn get_parse<T: FromStr>(key: &str, default: T) -> Result<T> {
    match env::var(key) {
        Ok(v) if !v.trim().is_empty() => v
            .trim()
            .parse::<T>()
            .map_err(|_| anyhow::anyhow!("Valeur invalide pour {key}: {v:?}")),
        _ => Ok(default),
    }
}

fn get_bool(key: &str, default: bool) -> Result<bool> {
    match env::var(key) {
        Ok(v) if !v.trim().is_empty() => match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" | "oui" => Ok(true),
            "0" | "false" | "no" | "off" | "non" => Ok(false),
            _ => bail!("Valeur booléenne invalide pour {key}: {v:?} (utilise true ou false)"),
        },
        _ => Ok(default),
    }
}

fn get_list(key: &str, default: &str) -> Vec<String> {
    get(key, default)
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let mut graphql_path = get("GRAPHQL_PATH", "/graphql");
        if !graphql_path.starts_with('/') {
            graphql_path.insert(0, '/');
        }
        let mut version_path = get("VERSION_PATH", "/version");
        if !version_path.starts_with('/') {
            version_path.insert(0, '/');
        }
        // Dernière version sortie : saisie à la main dans le .env (ex. 1.6).
        let latest_version = get("LATEST_VERSION", env!("CARGO_PKG_VERSION"));
        if latest_version.len() > 32
            || !latest_version
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        {
            bail!("LATEST_VERSION invalide: {latest_version:?} (32 caractères max : lettres, chiffres, . - + _)");
        }
        let db_auth_url = get("DB_AUTH_URL", "sqlite://data/auth.db");
        // Si DB_DATA_URL est vide, la même base que l'authentification est utilisée.
        let db_data_url = get("DB_DATA_URL", &db_auth_url);

        let cfg = Config {
            host: get("HOST", "0.0.0.0"),
            port: get_parse("PORT", 8443u16)?,
            trust_proxy_headers: get_bool("TRUST_PROXY_HEADERS", false)?,
            cors_origins: get_list("CORS_ORIGINS", ""),
            max_body_bytes: get_parse("MAX_BODY_BYTES", 1_048_576usize)?,
            graphql_path,
            version_path,
            latest_version,
            enable_graphiql: get_bool("ENABLE_GRAPHIQL", false)?,
            enable_introspection: get_bool("ENABLE_INTROSPECTION", true)?,
            max_depth: get_parse("QUERY_MAX_DEPTH", 15usize)?,
            max_complexity: get_parse("QUERY_MAX_COMPLEXITY", 300usize)?,
            max_page_size: get_parse("MAX_PAGE_SIZE", 100i64)?,
            tls_enabled: get_bool("TLS_ENABLED", true)?,
            tls_cert_path: PathBuf::from(get("TLS_CERT_PATH", "certs/cert.pem")),
            tls_key_path: PathBuf::from(get("TLS_KEY_PATH", "certs/key.pem")),
            tls_auto_self_signed: get_bool("TLS_AUTO_SELF_SIGNED", true)?,
            tls_self_signed_names: get_list("TLS_SELF_SIGNED_NAMES", "localhost,127.0.0.1"),
            db_auth_url,
            db_data_url,
            db_max_connections: get_parse("DB_MAX_CONNECTIONS", 10u32)?,
            token_ttl_hours: get_parse("TOKEN_TTL_HOURS", 24u64)?.min(876_000),
            allow_non_expiring_tokens: get_bool("ALLOW_NON_EXPIRING_TOKENS", true)?,
            allow_registration: get_bool("ALLOW_REGISTRATION", false)?,
            password_min_length: get_parse("PASSWORD_MIN_LENGTH", 8usize)?,
            admin_username: get("ADMIN_USERNAME", "admin").to_lowercase(),
            admin_password: env::var("ADMIN_PASSWORD").unwrap_or_default(),
            login_max_attempts: get_parse("LOGIN_MAX_ATTEMPTS", 5u32)?,
            login_lockout_seconds: get_parse("LOGIN_LOCKOUT_SECONDS", 300u64)?,
            log_level: get("LOG_LEVEL", "info,sqlx=warn"),
            log_to_file: get_bool("LOG_TO_FILE", true)?,
            log_dir: PathBuf::from(get("LOG_DIR", "logs")),
            log_max_files: get_parse("LOG_MAX_FILES", 14usize)?,
            panel_enabled: get_bool("PANEL_ENABLED", true)?,
            panel_host: get("PANEL_HOST", "127.0.0.1"),
            panel_port: get_parse("PANEL_PORT", 39517u16)?,
            panel_username: get("PANEL_USERNAME", "panel-admin"),
            panel_password: env::var("PANEL_PASSWORD").unwrap_or_default(),
            panel_session_minutes: get_parse("PANEL_SESSION_MINUTES", 120u64)?,
            panel_login_max_attempts: get_parse("PANEL_LOGIN_MAX_ATTEMPTS", 5u32)?,
            panel_lockout_seconds: get_parse("PANEL_LOCKOUT_SECONDS", 600u64)?,
            panel_allow_non_local: get_bool("PANEL_ALLOW_NON_LOCAL", false)?,
            panel_allowed_hosts: get_list("PANEL_ALLOWED_HOSTS", ""),
            request_log_size: get_parse("REQUEST_LOG_SIZE", 500usize)?,
            login_max_attempts_per_ip: get_parse("LOGIN_MAX_ATTEMPTS_PER_IP", 20u32)?,
            login_max_attempts_per_account: get_parse("LOGIN_MAX_ATTEMPTS_PER_ACCOUNT", 50u32)?,
            rate_limit_per_minute: get_parse("RATE_LIMIT_PER_MINUTE", 0u32)?,
            rate_limit_exempt_ips: get_list("RATE_LIMIT_EXEMPT_IPS", "")
                .iter()
                .map(|s| {
                    s.parse::<IpAddr>()
                        .map(crate::runtime::normalize_ip)
                        .map_err(|_| anyhow::anyhow!("RATE_LIMIT_EXEMPT_IPS invalide: {s:?} (adresses IP séparées par des virgules)"))
                })
                .collect::<Result<Vec<_>>>()?,
            request_timeout_seconds: get_parse("REQUEST_TIMEOUT_SECONDS", 30u64)?,
            hsts_max_age_seconds: get_parse("HSTS_MAX_AGE_SECONDS", 31_536_000u64)?,
        };

        in_range("QUERY_MAX_DEPTH", cfg.max_depth, 1, 100)?;
        in_range("QUERY_MAX_COMPLEXITY", cfg.max_complexity, 1, 1_000_000)?;
        in_range("MAX_BODY_BYTES", cfg.max_body_bytes, 1024, 67_108_864)?;
        in_range("MAX_PAGE_SIZE", cfg.max_page_size, 1, 1000)?;
        in_range("DB_MAX_CONNECTIONS", cfg.db_max_connections, 1, 500)?;
        in_range("PASSWORD_MIN_LENGTH", cfg.password_min_length, 1, 128)?;
        in_range("LOGIN_MAX_ATTEMPTS", cfg.login_max_attempts, 0, 1000)?;
        in_range("LOGIN_MAX_ATTEMPTS_PER_IP", cfg.login_max_attempts_per_ip, 0, 100_000)?;
        in_range("LOGIN_MAX_ATTEMPTS_PER_ACCOUNT", cfg.login_max_attempts_per_account, 0, 100_000)?;
        in_range("LOGIN_LOCKOUT_SECONDS", cfg.login_lockout_seconds, 1, 86_400)?;
        in_range("REQUEST_TIMEOUT_SECONDS", cfg.request_timeout_seconds, 1, 600)?;
        in_range("RATE_LIMIT_PER_MINUTE", cfg.rate_limit_per_minute, 0, 1_000_000)?;
        in_range("HSTS_MAX_AGE_SECONDS", cfg.hsts_max_age_seconds, 0, 63_072_000)?;
        in_range("LOG_MAX_FILES", cfg.log_max_files, 1, 3650)?;
        in_range("REQUEST_LOG_SIZE", cfg.request_log_size, 1, 100_000)?;
        in_range("PANEL_SESSION_MINUTES", cfg.panel_session_minutes, 1, 10_080)?;
        in_range("PANEL_LOGIN_MAX_ATTEMPTS", cfg.panel_login_max_attempts, 1, 1000)?;
        in_range("PANEL_LOCKOUT_SECONDS", cfg.panel_lockout_seconds, 1, 86_400)?;
        accounts::check_username(&cfg.admin_username)
            .map_err(|m| anyhow::anyhow!("ADMIN_USERNAME invalide : {m}"))?;
        if !cfg.admin_password.is_empty() {
            accounts::check_password(&cfg.admin_password, cfg.password_min_length)
                .map_err(|m| anyhow::anyhow!("ADMIN_PASSWORD invalide : {m}"))?;
        }
        if cfg.panel_enabled && !cfg.panel_password.is_empty() && cfg.panel_password.chars().count() < 10 {
            bail!("PANEL_PASSWORD trop court (10 caractères minimum)");
        }
        if cfg.version_path == cfg.graphql_path || cfg.version_path == "/health" || cfg.graphql_path == "/health" {
            bail!("GRAPHQL_PATH, VERSION_PATH et /health doivent être trois chemins différents");
        }
        if cfg.panel_enabled {
            if cfg.panel_port == cfg.port {
                bail!("PANEL_PORT doit être différent de PORT");
            }
            let ip: IpAddr = cfg
                .panel_host
                .parse()
                .map_err(|_| anyhow::anyhow!("PANEL_HOST invalide: {:?} (adresse IP attendue)", cfg.panel_host))?;
            if !ip.is_loopback() && !cfg.panel_allow_non_local {
                bail!(
                    "PANEL_HOST={} n'est pas une adresse locale : le panel doit rester local (127.0.0.1). \
                     Sous Docker uniquement : PANEL_ALLOW_NON_LOCAL=true et publier le port sur 127.0.0.1 de l'hôte.",
                    cfg.panel_host
                );
            }
            if cfg.panel_username.is_empty() {
                bail!("PANEL_USERNAME ne peut pas être vide");
            }
        }
        if cfg.max_page_size < 1 {
            bail!("MAX_PAGE_SIZE doit être >= 1");
        }
        if cfg.token_ttl_hours == 0 && !cfg.allow_non_expiring_tokens {
            bail!("TOKEN_TTL_HOURS=0 (tokens sans expiration) exige ALLOW_NON_EXPIRING_TOKENS=true");
        }
        if cfg.password_min_length < 1 {
            bail!("PASSWORD_MIN_LENGTH doit être >= 1");
        }
        Ok(cfg)
    }
}
