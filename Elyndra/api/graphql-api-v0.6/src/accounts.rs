//! Validation des champs et création de comptes (partagé par l'API GraphQL et le panel).

use crate::{
    auth,
    config::Config,
    db::Db,
    repo::{self, UserRow},
    roles::RoleFactory,
    schema::Dbs,
};

pub enum AccountError {
    Invalid(String),
    Taken,
    Internal(String),
}

pub fn check_username(u: &str) -> Result<String, String> {
    let u = u.trim().to_lowercase();
    let ok_len = (3..=32).contains(&u.chars().count());
    let ok_chars = u.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if ok_len && ok_chars {
        Ok(u)
    } else {
        Err("Username must be 3-32 characters: letters, digits, '_', '.' or '-'".into())
    }
}

pub fn check_password(p: &str, min: usize) -> Result<(), String> {
    if p.chars().count() < min {
        return Err(format!("Password must be at least {min} characters"));
    }
    if p.len() > 256 {
        return Err("Password too long (max 256 bytes)".into());
    }
    Ok(())
}

pub fn check_text(value: &str, field: &str, max: usize) -> Result<String, String> {
    let v = value.trim();
    if v.is_empty() || v.chars().count() > max {
        return Err(format!("{field} must be 1-{max} characters"));
    }
    Ok(v.to_string())
}

pub fn check_email(value: &str) -> Result<String, String> {
    let v = check_text(value, "Email", 255)?;
    match v.split_once('@') {
        Some((l, d))
            if !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.') && !v.contains(' ') =>
        {
            Ok(v)
        }
        _ => Err("Invalid email address".into()),
    }
}

pub async fn create(
    cfg: &Config,
    db: &Db,
    username_in: &str,
    password_in: &str,
    name_in: &str,
    email_in: &str,
    role: &str,
) -> Result<UserRow, AccountError> {
    use AccountError::*;
    let internal = |e: &dyn std::fmt::Display| Internal(e.to_string());
    if RoleFactory::get(role).is_none() {
        return Err(Invalid(format!("Unknown role. Available: {}", RoleFactory::names().join(", "))));
    }
    let username = check_username(username_in).map_err(Invalid)?;
    check_password(password_in, cfg.password_min_length).map_err(Invalid)?;
    let name = check_text(name_in, "Name", 100).map_err(Invalid)?;
    let email = check_email(email_in).map_err(Invalid)?;

    if repo::user_by_username(db, &username).await.map_err(|e| internal(&e))?.is_some() {
        return Err(Taken);
    }
    let row = UserRow {
        id: uuid::Uuid::now_v7().to_string(),
        username,
        password_hash: auth::hash_password(password_in.to_string()).await.map_err(|e| internal(&e))?,
        name,
        email,
        role: role.to_string(),
        created_at: auth::now(),
    };
    if let Err(e) = repo::insert_user(db, &row).await {
        // course possible entre deux créations simultanées
        if repo::user_by_username(db, &row.username).await.map_err(|e| internal(&e))?.is_some() {
            return Err(Taken);
        }
        return Err(internal(&e));
    }
    Ok(row)
}

/// Supprime un compte avec ses tokens, ses clés et ses posts.
/// - Même base pour tout : une seule transaction (tout ou rien).
/// - Deux bases : les posts d'abord, puis le compte. Si une étape échoue, le compte existe encore et
///   l'opération peut être relancée sans laisser de posts orphelins.
pub async fn delete_user(dbs: &Dbs, user_id: &str) -> Result<(), String> {
    let e = |e: sqlx::Error| e.to_string();
    if dbs.shared {
        let mut tx = dbs.auth.pool.begin().await.map_err(e)?;
        for q in [
            "DELETE FROM posts WHERE author_id = ?",
            "DELETE FROM tokens WHERE user_id = ?",
            "DELETE FROM api_keys WHERE user_id = ?",
            "DELETE FROM users WHERE id = ?",
        ] {
            sqlx::query(q).bind(user_id).execute(&mut *tx).await.map_err(e)?;
        }
        tx.commit().await.map_err(e)
    } else {
        repo::delete_posts_by_author(&dbs.data, user_id).await.map_err(e)?;
        repo::delete_user(&dbs.auth, user_id).await.map_err(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_is_trimmed_and_lowercased() {
        assert_eq!(check_username("  Alice ").unwrap(), "alice");
        assert_eq!(check_username("a.b-c_d9").unwrap(), "a.b-c_d9");
    }

    #[test]
    fn username_rejects_bad_values() {
        for bad in ["ab", "a b", "ali/ce", "été", "<script>", &"x".repeat(33), ""] {
            assert!(check_username(bad).is_err(), "{bad:?} devrait être refusé");
        }
        assert!(check_username(&"x".repeat(32)).is_ok());
    }

    #[test]
    fn password_length_rules() {
        assert!(check_password("1234567", 8).is_err());
        assert!(check_password("12345678", 8).is_ok());
        assert!(check_password(&"a".repeat(257), 8).is_err());
        assert!(check_password(&"a".repeat(256), 8).is_ok());
    }

    #[test]
    fn email_rules() {
        for ok in ["a@b.fr", "prenom.nom@exemple.com"] {
            assert!(check_email(ok).is_ok(), "{ok}");
        }
        for bad in ["", "abc", "@b.fr", "a@b", "a@.fr", "a@b.", "a b@c.fr"] {
            assert!(check_email(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn text_is_trimmed_and_bounded() {
        assert_eq!(check_text("  hello ", "T", 10).unwrap(), "hello");
        assert!(check_text("   ", "T", 10).is_err());
        assert!(check_text("12345678901", "T", 10).is_err());
        assert!(check_text(&"é".repeat(10), "T", 10).is_ok(), "la limite compte des caractères, pas des octets");
    }
}
