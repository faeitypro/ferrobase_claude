//! Mots de passe (argon2id), tokens opaques (stockés hachés en SHA-256) et anti brute-force.

use crate::{
    db::Db,
    repo,
    roles::{Permission, RoleFactory},
};
use anyhow::{anyhow, Result};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::http::{header::AUTHORIZATION, HeaderMap};
use rand::RngCore;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Prefixe des cles API (cles serveur creees depuis le panel).
pub const KEY_PREFIX: &str = "sk_";

#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub role: String,
    /// Hash du token de session (vide si l'authentification se fait par cle API).
    pub token_hash: String,
    pub key_id: Option<String>,
}

impl AuthUser {
    pub fn can(&self, p: Permission) -> bool {
        RoleFactory::has(&self.role, p)
    }

    /// Identifiant de suivi d'activite : session ou cle.
    pub fn activity_id(&self) -> String {
        match &self.key_id {
            Some(k) => format!("key:{k}"),
            None => self.token_hash.clone(),
        }
    }

    pub fn kind(&self) -> &'static str {
        if self.key_id.is_some() {
            "key"
        } else {
            "token"
        }
    }
}

/// Injectés dans chaque requête GraphQL par le handler HTTP.
pub struct Viewer(pub Option<AuthUser>);
pub struct ClientIp(pub String);

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub async fn hash_password(password: String) -> Result<String> {
    let _permit = hash_gate().acquire().await?;
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(password.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| anyhow!("hachage impossible: {e}"))
    })
    .await?
}

pub async fn verify_password(password: String, hash: String) -> bool {
    let Ok(_permit) = hash_gate().acquire().await else {
        return false;
    };
    tokio::task::spawn_blocking(move || match PasswordHash::new(&hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    })
    .await
    .unwrap_or(false)
}

/// Génère un token aléatoire (256 bits) ; retourne (token en clair, hash à stocker).
pub fn new_token() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let token = hex::encode(bytes);
    let hash = hash_token(&token);
    (token, hash)
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Genere une cle API (prefixe sk_ + 256 bits) ; retourne (cle en clair, hash a stocker).
pub fn new_api_key() -> (String, String) {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let key = format!("{KEY_PREFIX}{}", hex::encode(bytes));
    let hash = hash_token(&key);
    (key, hash)
}

pub fn random_password() -> String {
    let mut bytes = [0u8; 15];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Lit `Authorization: Bearer <token ou cle>` et retrouve l'utilisateur (None si absent, invalide ou expire).
pub async fn authenticate(db: &Db, headers: &HeaderMap) -> Option<AuthUser> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?.trim();
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    if !scheme.eq_ignore_ascii_case("bearer") || token.is_empty() {
        return None;
    }
    let hash = hash_token(token);

    if token.starts_with(KEY_PREFIX) {
        return match repo::api_key_owner(db, &hash).await {
            Ok(Some((user, key_id, last_used))) => {
                let n = now();
                if last_used.map_or(true, |l| n - l >= 60) {
                    let _ = repo::touch_api_key(db, &key_id, n).await;
                }
                Some(AuthUser {
                    id: user.id,
                    username: user.username,
                    role: user.role,
                    token_hash: String::new(),
                    key_id: Some(key_id),
                })
            }
            Ok(None) => None,
            Err(e) => {
                tracing::error!("Erreur base lors de la verification de la cle: {e}");
                None
            }
        };
    }

    match repo::token_owner(db, &hash).await {
        Ok(Some((user, expires_at))) => {
            if let Some(exp) = expires_at {
                if exp <= now() {
                    let _ = repo::delete_token(db, &hash).await;
                    return None;
                }
            }
            Some(AuthUser {
                id: user.id,
                username: user.username,
                role: user.role,
                token_hash: hash,
                key_id: None,
            })
        }
        Ok(None) => None,
        Err(e) => {
            tracing::error!("Erreur base lors de la verification du token: {e}");
            None
        }
    }
}

/// Nombre maximal de clés suivies par compteur : la mémoire reste bornée même sous attaque.
const THROTTLE_MAX_ENTRIES: usize = 20_000;
/// Longueur maximale d'une clé (un nom d'utilisateur envoyé par un client peut être énorme).
const THROTTLE_MAX_KEY: usize = 64;

/// Nombre de hachages Argon2 simultanés (chacun consomme ~19 Mo et un cœur) : protège la machine
/// contre une rafale de connexions.
fn hash_gate() -> &'static tokio::sync::Semaphore {
    static GATE: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    GATE.get_or_init(|| {
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        tokio::sync::Semaphore::new(n.clamp(2, 8))
    })
}

/// Compteur d'échecs par clé, avec fenêtre de blocage et taille bornée.
pub struct LoginThrottle {
    max_attempts: u32,
    window: Duration,
    state: Mutex<HashMap<String, (u32, Instant)>>,
}

impl LoginThrottle {
    pub fn new(max_attempts: u32, window_seconds: u64) -> Self {
        Self {
            max_attempts,
            window: Duration::from_secs(window_seconds),
            state: Mutex::new(HashMap::new()),
        }
    }

    fn key(k: &str) -> String {
        k.chars().take(THROTTLE_MAX_KEY).collect()
    }

    /// Err(secondes restantes) si la clé est temporairement bloquée.
    pub fn check(&self, key: &str) -> Result<(), u64> {
        if self.max_attempts == 0 {
            return Ok(());
        }
        let key = Self::key(key);
        let mut map = self.state.lock().unwrap();
        if let Some((count, start)) = map.get(&key).copied() {
            let elapsed = start.elapsed();
            if elapsed >= self.window {
                map.remove(&key);
            } else if count >= self.max_attempts {
                return Err((self.window - elapsed).as_secs().max(1));
            }
        }
        Ok(())
    }

    pub fn failure(&self, key: &str) {
        if self.max_attempts == 0 {
            return;
        }
        let key = Self::key(key);
        let mut map = self.state.lock().unwrap();
        if map.len() >= THROTTLE_MAX_ENTRIES && !map.contains_key(&key) {
            let window = self.window;
            map.retain(|_, (_, start)| start.elapsed() < window);
            if map.len() >= THROTTLE_MAX_ENTRIES {
                // toujours plein : on retire les 10 % d'entrées les plus anciennes
                let mut ages: Vec<(Instant, String)> = map.iter().map(|(k, (_, s))| (*s, k.clone())).collect();
                ages.sort();
                for (_, k) in ages.into_iter().take(THROTTLE_MAX_ENTRIES / 10) {
                    map.remove(&k);
                }
            }
        }
        let entry = map.entry(key).or_insert((0, Instant::now()));
        if entry.1.elapsed() >= self.window {
            *entry = (0, Instant::now());
        }
        entry.0 += 1;
    }

    pub fn success(&self, key: &str) {
        self.state.lock().unwrap().remove(&Self::key(key));
    }

    /// Supprime les entrées expirées (appelé toutes les heures).
    pub fn purge(&self) {
        let window = self.window;
        self.state.lock().unwrap().retain(|_, (_, start)| start.elapsed() < window);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.state.lock().unwrap().len()
    }
}

/// Anti brute-force de la connexion : trois compteurs complémentaires.
/// - par couple (IP, compte) : bloque l'attaquant sans empêcher le vrai propriétaire du compte
///   (autre IP) de se connecter ;
/// - par IP : bloque le « password spraying » (beaucoup de comptes testés depuis une même IP) ;
/// - par compte (toutes IP confondues) : seuil plus haut contre les attaques distribuées.
/// Une connexion réussie ne remet à zéro que le compteur du couple (sinon un attaquant disposant
/// d'un compte valide pourrait remettre à zéro ses propres compteurs).
pub struct LoginGuard {
    pair: LoginThrottle,
    ip: LoginThrottle,
    account: LoginThrottle,
}

impl LoginGuard {
    pub fn new(pair_max: u32, ip_max: u32, account_max: u32, window_seconds: u64) -> Self {
        Self {
            pair: LoginThrottle::new(pair_max, window_seconds),
            ip: LoginThrottle::new(ip_max, window_seconds),
            account: LoginThrottle::new(account_max, window_seconds),
        }
    }

    fn pair_key(ip: &str, user: &str) -> String {
        format!("{ip}|{}", user.chars().take(THROTTLE_MAX_KEY).collect::<String>())
    }

    /// Err(secondes restantes) si la tentative doit être refusée.
    pub fn check(&self, ip: &str, user: &str) -> Result<(), u64> {
        let results = [self.pair.check(&Self::pair_key(ip, user)), self.ip.check(ip), self.account.check(user)];
        match results.iter().filter_map(|r| r.as_ref().err()).max() {
            Some(secs) => Err(*secs),
            None => Ok(()),
        }
    }

    pub fn failure(&self, ip: &str, user: &str) {
        self.pair.failure(&Self::pair_key(ip, user));
        self.ip.failure(ip);
        self.account.failure(user);
    }

    pub fn success(&self, ip: &str, user: &str) {
        self.pair.success(&Self::pair_key(ip, user));
    }

    pub fn purge(&self) {
        self.pair.purge();
        self.ip.purge();
        self.account.purge();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_hash_is_deterministic_sha256_hex() {
        let h = hash_token("abc");
        assert_eq!(h, hash_token("abc"));
        assert_eq!(h.len(), 64);
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn tokens_are_unique_and_match_their_hash() {
        let (t1, h1) = new_token();
        let (t2, _) = new_token();
        assert_ne!(t1, t2);
        assert_eq!(t1.len(), 64);
        assert_eq!(hash_token(&t1), h1);
        assert!(!t1.starts_with(KEY_PREFIX), "un token de session ne doit pas être pris pour une clé API");
    }

    #[test]
    fn api_keys_have_prefix_and_match_their_hash() {
        let (k, h) = new_api_key();
        assert!(k.starts_with(KEY_PREFIX));
        assert_eq!(k.len(), KEY_PREFIX.len() + 64);
        assert_eq!(hash_token(&k), h);
    }

    #[tokio::test]
    async fn password_hashing_roundtrip() {
        let h = hash_password("S3cret!pass".into()).await.unwrap();
        assert_ne!(h, "S3cret!pass");
        assert!(h.starts_with("$argon2"));
        assert!(verify_password("S3cret!pass".into(), h.clone()).await);
        assert!(!verify_password("s3cret!pass".into(), h.clone()).await);
        assert!(!verify_password("x".into(), "pas-un-hash".into()).await);
        let h2 = hash_password("S3cret!pass".into()).await.unwrap();
        assert_ne!(h, h2, "le sel doit être aléatoire");
    }

    #[test]
    fn throttle_blocks_after_max_failures_and_resets_on_success() {
        let t = LoginThrottle::new(3, 60);
        for _ in 0..2 {
            t.failure("bob");
            assert!(t.check("bob").is_ok());
        }
        t.failure("bob");
        assert!(t.check("bob").is_err());
        assert!(t.check("alice").is_ok(), "le blocage est par compte");
        t.success("bob");
        assert!(t.check("bob").is_ok());
    }

    #[test]
    fn throttle_window_expires() {
        let t = LoginThrottle::new(1, 1);
        t.failure("bob");
        assert!(t.check("bob").is_err());
        std::thread::sleep(Duration::from_millis(1200));
        assert!(t.check("bob").is_ok());
    }

    #[test]
    fn throttle_disabled_when_max_is_zero() {
        let t = LoginThrottle::new(0, 60);
        for _ in 0..50 {
            t.failure("bob");
        }
        assert!(t.check("bob").is_ok());
    }
}

#[cfg(test)]
mod guard_tests {
    use super::*;

    #[test]
    fn pair_limit_blocks_the_attacker_not_the_owner() {
        let g = LoginGuard::new(3, 1000, 1000, 60);
        for _ in 0..3 {
            g.failure("9.9.9.9", "bob");
        }
        assert!(g.check("9.9.9.9", "bob").is_err());
        assert!(g.check("1.1.1.1", "bob").is_ok(), "le vrai propriétaire, depuis une autre IP, n'est pas bloqué");
        assert!(g.check("9.9.9.9", "alice").is_ok());
    }

    #[test]
    fn ip_limit_stops_password_spraying() {
        let g = LoginGuard::new(1000, 3, 1000, 60);
        for u in ["u1", "u2", "u3"] {
            g.failure("8.8.8.8", u);
        }
        assert!(g.check("8.8.8.8", "u4").is_err());
        assert!(g.check("7.7.7.7", "u4").is_ok());
    }

    #[test]
    fn account_limit_stops_distributed_attacks() {
        let g = LoginGuard::new(1000, 1000, 3, 60);
        for ip in ["1.1.1.1", "2.2.2.2", "3.3.3.3"] {
            g.failure(ip, "bob");
        }
        assert!(g.check("4.4.4.4", "bob").is_err());
        assert!(g.check("4.4.4.4", "alice").is_ok());
    }

    #[test]
    fn success_resets_only_the_pair_counter() {
        let g = LoginGuard::new(3, 3, 1000, 60);
        g.failure("1.1.1.1", "bob");
        g.failure("1.1.1.1", "bob");
        g.success("1.1.1.1", "bob");
        assert!(g.check("1.1.1.1", "bob").is_ok());
        g.failure("1.1.1.1", "bob");
        assert!(g.check("1.1.1.1", "bob").is_err(), "le compteur par IP n'a pas été remis à zéro par le succès");
    }

    #[test]
    fn memory_is_bounded_under_flood() {
        let t = LoginThrottle::new(5, 3600);
        for i in 0..(THROTTLE_MAX_ENTRIES + 5_000) {
            t.failure(&format!("faux-compte-{i}"));
        }
        assert!(t.len() <= THROTTLE_MAX_ENTRIES, "{} entrées", t.len());
    }

    #[test]
    fn huge_usernames_do_not_blow_up_keys() {
        let g = LoginGuard::new(2, 100, 100, 60);
        let long = "x".repeat(100_000);
        g.failure("1.1.1.1", &long);
        g.failure("1.1.1.1", &long);
        assert!(g.check("1.1.1.1", &long).is_err());
    }

    #[test]
    fn purge_removes_expired_entries() {
        let t = LoginThrottle::new(1, 1);
        t.failure("a");
        t.failure("b");
        std::thread::sleep(Duration::from_millis(1200));
        t.purge();
        assert_eq!(t.len(), 0);
    }
}
