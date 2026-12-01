//! Requêtes SQL. Les placeholders `?` fonctionnent à la fois sur MySQL et SQLite.

use crate::db::Db;
use sqlx::{any::AnyRow, Row};

type R<T> = Result<T, sqlx::Error>;

#[derive(Clone, Debug)]
pub struct UserRow {
    pub id: String,
    pub username: String,
    pub password_hash: String,
    pub name: String,
    pub email: String,
    pub role: String,
    pub created_at: i64,
}

#[derive(Clone, Debug)]
pub struct PostRow {
    pub id: String,
    pub author_id: String,
    pub title: String,
    pub body: String,
    pub created_at: i64,
}

const USER_COLS: &str = "id, username, password_hash, name, email, role, created_at";
const POST_COLS: &str = "id, author_id, title, body, created_at";

/// Lit une colonne texte. MySQL/MariaDB déclare parfois les colonnes TEXT comme BLOB via le driver
/// générique : on retombe alors sur la lecture en octets (UTF-8).
fn text(r: &AnyRow, col: &str) -> R<String> {
    match r.try_get::<String, _>(col) {
        Ok(s) => Ok(s),
        Err(_) => {
            let bytes: Vec<u8> = r.try_get(col)?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
    }
}

fn user_row(r: &AnyRow) -> R<UserRow> {
    Ok(UserRow {
        id: text(r, "id")?,
        username: text(r, "username")?,
        password_hash: text(r, "password_hash")?,
        name: text(r, "name")?,
        email: text(r, "email")?,
        role: text(r, "role")?,
        created_at: r.try_get("created_at")?,
    })
}

fn post_row(r: &AnyRow) -> R<PostRow> {
    Ok(PostRow {
        id: text(r, "id")?,
        author_id: text(r, "author_id")?,
        title: text(r, "title")?,
        body: text(r, "body")?,
        created_at: r.try_get("created_at")?,
    })
}

// ---------- utilisateurs ----------

pub async fn user_by_username(db: &Db, username: &str) -> R<Option<UserRow>> {
    let q = format!("SELECT {USER_COLS} FROM users WHERE username = ?");
    sqlx::query(&q)
        .bind(username)
        .fetch_optional(&db.pool)
        .await?
        .map(|r| user_row(&r))
        .transpose()
}

pub async fn user_by_id(db: &Db, id: &str) -> R<Option<UserRow>> {
    let q = format!("SELECT {USER_COLS} FROM users WHERE id = ?");
    sqlx::query(&q)
        .bind(id)
        .fetch_optional(&db.pool)
        .await?
        .map(|r| user_row(&r))
        .transpose()
}

pub async fn list_users(db: &Db, limit: i64, offset: i64) -> R<Vec<UserRow>> {
    let q = format!("SELECT {USER_COLS} FROM users ORDER BY created_at ASC, id ASC LIMIT ? OFFSET ?");
    sqlx::query(&q)
        .bind(limit)
        .bind(offset)
        .fetch_all(&db.pool)
        .await?
        .iter()
        .map(user_row)
        .collect()
}

pub async fn any_user_exists(db: &Db) -> R<bool> {
    Ok(sqlx::query("SELECT id FROM users LIMIT 1")
        .fetch_optional(&db.pool)
        .await?
        .is_some())
}

pub async fn insert_user(db: &Db, u: &UserRow) -> R<()> {
    sqlx::query(
        "INSERT INTO users (id, username, password_hash, name, email, role, created_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&u.id)
    .bind(&u.username)
    .bind(&u.password_hash)
    .bind(&u.name)
    .bind(&u.email)
    .bind(&u.role)
    .bind(u.created_at)
    .execute(&db.pool)
    .await?;
    Ok(())
}

pub async fn set_password(db: &Db, user_id: &str, hash: &str) -> R<()> {
    sqlx::query("UPDATE users SET password_hash = ? WHERE id = ?")
        .bind(hash)
        .bind(user_id)
        .execute(&db.pool)
        .await?;
    Ok(())
}

pub async fn delete_user(db: &Db, user_id: &str) -> R<()> {
    sqlx::query("DELETE FROM tokens WHERE user_id = ?")
        .bind(user_id)
        .execute(&db.pool)
        .await?;
    sqlx::query("DELETE FROM api_keys WHERE user_id = ?")
        .bind(user_id)
        .execute(&db.pool)
        .await?;
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(user_id)
        .execute(&db.pool)
        .await?;
    Ok(())
}

// ---------- tokens ----------

pub async fn insert_token(db: &Db, hash: &str, user_id: &str, created_at: i64, expires_at: Option<i64>) -> R<()> {
    sqlx::query("INSERT INTO tokens (token_hash, user_id, created_at, expires_at) VALUES (?, ?, ?, ?)")
        .bind(hash)
        .bind(user_id)
        .bind(created_at)
        .bind(expires_at)
        .execute(&db.pool)
        .await?;
    Ok(())
}

/// Retourne (utilisateur, expiration) pour un hash de token.
pub async fn token_owner(db: &Db, hash: &str) -> R<Option<(UserRow, Option<i64>)>> {
    let q = "SELECT u.id, u.username, u.password_hash, u.name, u.email, u.role, u.created_at, \
             t.expires_at AS expires_at \
             FROM tokens t JOIN users u ON u.id = t.user_id WHERE t.token_hash = ?";
    match sqlx::query(q).bind(hash).fetch_optional(&db.pool).await? {
        None => Ok(None),
        Some(r) => {
            let exp: Option<i64> = r.try_get("expires_at")?;
            Ok(Some((user_row(&r)?, exp)))
        }
    }
}

pub async fn delete_token(db: &Db, hash: &str) -> R<()> {
    sqlx::query("DELETE FROM tokens WHERE token_hash = ?")
        .bind(hash)
        .execute(&db.pool)
        .await?;
    Ok(())
}

/// Supprime tous les tokens d'un utilisateur, sauf `keep` si fourni.
pub async fn delete_user_tokens(db: &Db, user_id: &str, keep: Option<&str>) -> R<()> {
    match keep {
        Some(k) => {
            sqlx::query("DELETE FROM tokens WHERE user_id = ? AND token_hash <> ?")
                .bind(user_id)
                .bind(k)
                .execute(&db.pool)
                .await?
        }
        None => {
            sqlx::query("DELETE FROM tokens WHERE user_id = ?")
                .bind(user_id)
                .execute(&db.pool)
                .await?
        }
    };
    Ok(())
}

pub async fn purge_expired_tokens(db: &Db, now: i64) -> R<u64> {
    let res = sqlx::query("DELETE FROM tokens WHERE expires_at IS NOT NULL AND expires_at <= ?")
        .bind(now)
        .execute(&db.pool)
        .await?;
    Ok(res.rows_affected())
}

// ---------- posts ----------

pub async fn insert_post(db: &Db, p: &PostRow) -> R<()> {
    sqlx::query("INSERT INTO posts (id, author_id, title, body, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(&p.id)
        .bind(&p.author_id)
        .bind(&p.title)
        .bind(&p.body)
        .bind(p.created_at)
        .execute(&db.pool)
        .await?;
    Ok(())
}

pub async fn post_by_id(db: &Db, id: &str) -> R<Option<PostRow>> {
    let q = format!("SELECT {POST_COLS} FROM posts WHERE id = ?");
    sqlx::query(&q)
        .bind(id)
        .fetch_optional(&db.pool)
        .await?
        .map(|r| post_row(&r))
        .transpose()
}

pub async fn list_posts(db: &Db, author: Option<&str>, limit: i64, offset: i64) -> R<Vec<PostRow>> {
    let rows = match author {
        Some(a) => {
            let q = format!(
                "SELECT {POST_COLS} FROM posts WHERE author_id = ? \
                 ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?"
            );
            sqlx::query(&q).bind(a).bind(limit).bind(offset).fetch_all(&db.pool).await?
        }
        None => {
            let q = format!("SELECT {POST_COLS} FROM posts ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?");
            sqlx::query(&q).bind(limit).bind(offset).fetch_all(&db.pool).await?
        }
    };
    rows.iter().map(post_row).collect()
}

pub async fn delete_post(db: &Db, id: &str) -> R<()> {
    sqlx::query("DELETE FROM posts WHERE id = ?").bind(id).execute(&db.pool).await?;
    Ok(())
}

pub async fn delete_posts_by_author(db: &Db, author_id: &str) -> R<()> {
    sqlx::query("DELETE FROM posts WHERE author_id = ?")
        .bind(author_id)
        .execute(&db.pool)
        .await?;
    Ok(())
}

// ---------- administration (panel) ----------

#[derive(Clone, Debug)]
pub struct SessionRow {
    pub token_hash: String,
    pub user_id: String,
    pub username: String,
    pub role: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct KeyRow {
    pub id: String,
    pub name: String,
    pub user_id: String,
    pub username: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct BanRow {
    pub ip: String,
    pub reason: String,
    pub created_at: i64,
    pub expires_at: Option<i64>,
}

pub async fn set_role(db: &Db, user_id: &str, role: &str) -> R<()> {
    sqlx::query("UPDATE users SET role = ? WHERE id = ?")
        .bind(role)
        .bind(user_id)
        .execute(&db.pool)
        .await?;
    Ok(())
}

/// Sessions ouvertes (tokens non expires).
pub async fn list_sessions(db: &Db, now: i64) -> R<Vec<SessionRow>> {
    let q = "SELECT t.token_hash AS token_hash, t.user_id AS user_id, t.created_at AS created_at, \
             t.expires_at AS expires_at, u.username AS username, u.role AS role \
             FROM tokens t JOIN users u ON u.id = t.user_id \
             WHERE t.expires_at IS NULL OR t.expires_at > ? ORDER BY t.created_at DESC LIMIT 1000";
    let rows = sqlx::query(q).bind(now).fetch_all(&db.pool).await?;
    rows.iter()
        .map(|r| {
            Ok(SessionRow {
                token_hash: text(r, "token_hash")?,
                user_id: text(r, "user_id")?,
                username: text(r, "username")?,
                role: text(r, "role")?,
                created_at: r.try_get("created_at")?,
                expires_at: r.try_get("expires_at")?,
            })
        })
        .collect()
}

pub async fn insert_api_key(db: &Db, id: &str, name: &str, key_hash: &str, user_id: &str, created_at: i64) -> R<()> {
    sqlx::query("INSERT INTO api_keys (id, name, key_hash, user_id, created_at) VALUES (?, ?, ?, ?, ?)")
        .bind(id)
        .bind(name)
        .bind(key_hash)
        .bind(user_id)
        .bind(created_at)
        .execute(&db.pool)
        .await?;
    Ok(())
}

/// Retourne (utilisateur, id de la cle, derniere utilisation) pour un hash de cle.
pub async fn api_key_owner(db: &Db, hash: &str) -> R<Option<(UserRow, String, Option<i64>)>> {
    let q = "SELECT u.id AS id, u.username AS username, u.password_hash AS password_hash, u.name AS name, \
             u.email AS email, u.role AS role, u.created_at AS created_at, k.id AS key_id, \
             k.last_used_at AS last_used_at \
             FROM api_keys k JOIN users u ON u.id = k.user_id WHERE k.key_hash = ?";
    match sqlx::query(q).bind(hash).fetch_optional(&db.pool).await? {
        None => Ok(None),
        Some(r) => {
            let last: Option<i64> = r.try_get("last_used_at")?;
            Ok(Some((user_row(&r)?, text(&r, "key_id")?, last)))
        }
    }
}

pub async fn touch_api_key(db: &Db, id: &str, now: i64) -> R<()> {
    sqlx::query("UPDATE api_keys SET last_used_at = ? WHERE id = ?")
        .bind(now)
        .bind(id)
        .execute(&db.pool)
        .await?;
    Ok(())
}

pub async fn list_api_keys(db: &Db) -> R<Vec<KeyRow>> {
    let q = "SELECT k.id AS id, k.name AS name, k.user_id AS user_id, k.created_at AS created_at, \
             k.last_used_at AS last_used_at, u.username AS username \
             FROM api_keys k JOIN users u ON u.id = k.user_id ORDER BY k.created_at DESC LIMIT 1000";
    let rows = sqlx::query(q).fetch_all(&db.pool).await?;
    rows.iter()
        .map(|r| {
            Ok(KeyRow {
                id: text(r, "id")?,
                name: text(r, "name")?,
                user_id: text(r, "user_id")?,
                username: text(r, "username")?,
                created_at: r.try_get("created_at")?,
                last_used_at: r.try_get("last_used_at")?,
            })
        })
        .collect()
}

pub async fn delete_api_key(db: &Db, id: &str) -> R<()> {
    sqlx::query("DELETE FROM api_keys WHERE id = ?").bind(id).execute(&db.pool).await?;
    Ok(())
}

pub async fn insert_ban(db: &Db, b: &BanRow) -> R<()> {
    sqlx::query("DELETE FROM ip_bans WHERE ip = ?").bind(&b.ip).execute(&db.pool).await?;
    sqlx::query("INSERT INTO ip_bans (ip, reason, created_at, expires_at) VALUES (?, ?, ?, ?)")
        .bind(&b.ip)
        .bind(&b.reason)
        .bind(b.created_at)
        .bind(b.expires_at)
        .execute(&db.pool)
        .await?;
    Ok(())
}

pub async fn list_bans(db: &Db) -> R<Vec<BanRow>> {
    let rows = sqlx::query("SELECT ip, reason, created_at, expires_at FROM ip_bans ORDER BY created_at DESC")
        .fetch_all(&db.pool)
        .await?;
    rows.iter()
        .map(|r| {
            Ok(BanRow {
                ip: text(r, "ip")?,
                reason: text(r, "reason")?,
                created_at: r.try_get("created_at")?,
                expires_at: r.try_get("expires_at")?,
            })
        })
        .collect()
}

pub async fn delete_ban(db: &Db, ip: &str) -> R<()> {
    sqlx::query("DELETE FROM ip_bans WHERE ip = ?").bind(ip).execute(&db.pool).await?;
    Ok(())
}

pub async fn purge_expired_bans(db: &Db, now: i64) -> R<()> {
    sqlx::query("DELETE FROM ip_bans WHERE expires_at IS NOT NULL AND expires_at <= ?")
        .bind(now)
        .execute(&db.pool)
        .await?;
    Ok(())
}

// ---------- robustesse ----------

/// Vérifie que la base répond (utilisé par /health).
pub async fn ping(db: &Db) -> R<()> {
    sqlx::query("SELECT 1").execute(&db.pool).await?;
    Ok(())
}

/// Charge plusieurs utilisateurs en une requête (DataLoader).
pub async fn users_by_ids(db: &Db, ids: &[String]) -> R<Vec<UserRow>> {
    let mut out = Vec::new();
    for chunk in ids.chunks(200) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let q = format!("SELECT {USER_COLS} FROM users WHERE id IN ({placeholders})");
        let mut query = sqlx::query(&q);
        for id in chunk {
            query = query.bind(id.as_str());
        }
        for r in query.fetch_all(&db.pool).await? {
            out.push(user_row(&r)?);
        }
    }
    Ok(out)
}

/// Met à jour uniquement les champs fournis, en une seule instruction SQL :
/// deux modifications simultanées de champs différents ne s'écrasent plus.
pub async fn update_post_fields(db: &Db, id: &str, title: Option<&str>, body: Option<&str>) -> R<()> {
    sqlx::query("UPDATE posts SET title = COALESCE(?, title), body = COALESCE(?, body) WHERE id = ?")
        .bind(title.map(|s| s.to_string()))
        .bind(body.map(|s| s.to_string()))
        .bind(id)
        .execute(&db.pool)
        .await?;
    Ok(())
}
