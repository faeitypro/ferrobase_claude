//! Schéma GraphQL — reconstruit avec async_graphql::dynamic pour permettre
//! l'ajout d'entités factory (src/data/) sans recompiler le cœur du schéma.

use crate::{
    accounts::{self, AccountError},
    auth::{self, AuthUser, ClientIp, LoginGuard, Viewer},
    config::Config,
    db::Db,
    factory::{builder as factory_builder, def::EntityDef},
    repo::{self, PostRow, UserRow},
    roles::{Permission, RoleFactory, ROLE_USER},
};
use async_graphql::{
    dataloader::{DataLoader, Loader},
    dynamic::{
        self, Field, FieldFuture, FieldValue, InputObject, InputValue, Object, SchemaBuilder,
        TypeRef,
    },
    ErrorExtensions, Value,
};
use std::{collections::HashMap, sync::Arc};

pub type AppSchema = dynamic::Schema;

/// Les deux bases utilisées par l'API (peuvent être la même).
#[derive(Clone)]
pub struct Dbs {
    pub auth: Db,
    pub data: Db,
    pub shared: bool,
}

pub struct UserLoader {
    pub db: Db,
}

impl Loader<String> for UserLoader {
    type Value = UserRow;
    type Error = Arc<sqlx::Error>;

    async fn load(&self, keys: &[String]) -> Result<HashMap<String, UserRow>, Self::Error> {
        let rows = repo::users_by_ids(&self.db, keys).await.map_err(Arc::new)?;
        Ok(rows.into_iter().map(|u| (u.id.clone(), u)).collect())
    }
}

pub struct DummyHash(pub String);

// ── helpers ──────────────────────────────────────────────────────────────────

fn err_ext(code: &'static str, msg: impl Into<String>) -> async_graphql::Error {
    async_graphql::Error::new(msg.into()).extend_with(move |_, e| e.set("code", code))
}

fn internal_err(e: impl std::fmt::Display) -> async_graphql::Error {
    tracing::error!("Erreur interne: {e}");
    err_ext("INTERNAL", "Internal server error")
}

fn viewer<'a>(ctx: &'a dynamic::ResolverContext<'_>) -> async_graphql::Result<&'a AuthUser> {
    ctx.data_unchecked::<Viewer>()
        .0
        .as_ref()
        .ok_or_else(|| err_ext("UNAUTHENTICATED", "Authentication required (header Authorization: Bearer <token>)"))
}

fn need<'a>(ctx: &'a dynamic::ResolverContext<'_>, p: Permission) -> async_graphql::Result<&'a AuthUser> {
    let v = viewer(ctx)?;
    if v.can(p) {
        Ok(v)
    } else {
        Err(err_ext("FORBIDDEN", format!("Missing permission: {}", p.as_str())))
    }
}

fn dbs<'a>(ctx: &'a dynamic::ResolverContext<'_>) -> &'a Dbs {
    ctx.data_unchecked::<Dbs>()
}

fn cfg<'a>(ctx: &'a dynamic::ResolverContext<'_>) -> &'a Config {
    ctx.data_unchecked::<Arc<Config>>().as_ref()
}

fn client_ip<'a>(ctx: &'a dynamic::ResolverContext<'_>) -> &'a str {
    ctx.data_unchecked::<ClientIp>().0.as_str()
}

fn page(ctx: &dynamic::ResolverContext<'_>) -> (i64, i64) {
    let max = cfg(ctx).max_page_size;
    let limit = ctx.args.try_get("limit").ok().and_then(|v| v.i64().ok()).unwrap_or(20).clamp(1, max);
    let offset = ctx.args.try_get("offset").ok().and_then(|v| v.i64().ok()).unwrap_or(0).max(0);
    (limit, offset)
}

/// Timestamp UNIX (secondes) → ISO 8601 UTC.
pub fn iso(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

// ── Type : User ──────────────────────────────────────────────────────────────

fn register_user_type(sb: SchemaBuilder) -> SchemaBuilder {
    let user = Object::new("User")
        .field(Field::new("id", TypeRef::named_nn(TypeRef::ID), |ctx| {
            FieldFuture::new(async move {
                let (u, _): &(UserRow, bool) = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(u.id.clone()))))
            })
        }))
        .field(Field::new("username", TypeRef::named_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let (u, _): &(UserRow, bool) = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(u.username.clone()))))
            })
        }))
        .field(Field::new("name", TypeRef::named_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let (u, _): &(UserRow, bool) = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(u.name.clone()))))
            })
        }))
        .field(Field::new("email", TypeRef::named(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let (u, show): &(UserRow, bool) = ctx.parent_value.try_downcast_ref().unwrap();
                if *show {
                    return Ok(Some(FieldValue::value(Value::from(u.email.clone()))));
                }
                let viewer = ctx.data_unchecked::<Viewer>();
                let show = match &viewer.0 {
                    Some(v) if v.can(Permission::UsersList) || v.id == u.id => true,
                    _ => false,
                };
                Ok(Some(if show {
                    FieldValue::value(Value::from(u.email.clone()))
                } else {
                    FieldValue::NULL
                }))
            })
        }))
        .field(Field::new("role", TypeRef::named_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let (u, _): &(UserRow, bool) = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(u.role.clone()))))
            })
        }))
        .field(Field::new("permissions", TypeRef::named_nn_list_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let (u, _): &(UserRow, bool) = ctx.parent_value.try_downcast_ref().unwrap();
                let perms: Vec<FieldValue<'_>> = RoleFactory::get(&u.role)
                    .map(|r| r.permissions.iter().map(|p| FieldValue::value(Value::from(p.as_str()))).collect())
                    .unwrap_or_default();
                Ok(Some(FieldValue::list(perms)))
            })
        }))
        .field(Field::new("createdAt", TypeRef::named_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let (u, _): &(UserRow, bool) = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(iso(u.created_at)))))
            })
        }))
        .field(
            Field::new("posts", TypeRef::named_nn_list_nn("Post"), |ctx| {
                FieldFuture::new(async move {
                    let (u, _): &(UserRow, bool) = ctx.parent_value.try_downcast_ref().unwrap();
                    let uid = u.id.clone();
                    let (limit, offset) = page(&ctx);
                    let rows = repo::list_posts(&dbs(&ctx).data, Some(&uid), limit, offset)
                        .await
                        .map_err(internal_err)?;
                    let list: Vec<FieldValue<'_>> = rows.into_iter()
                        .map(|r| FieldValue::owned_any(Arc::new(r)))
                        .collect();
                    Ok(Some(FieldValue::list(list)))
                })
            })
            .argument(InputValue::new("limit", TypeRef::named(TypeRef::INT)))
            .argument(InputValue::new("offset", TypeRef::named(TypeRef::INT))),
        );
    sb.register(user)
}

// ── Type : Post ──────────────────────────────────────────────────────────────

fn register_post_type(sb: SchemaBuilder) -> SchemaBuilder {
    let post = Object::new("Post")
        .field(Field::new("id", TypeRef::named_nn(TypeRef::ID), |ctx| {
            FieldFuture::new(async move {
                let r: &Arc<PostRow> = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(r.id.clone()))))
            })
        }))
        .field(Field::new("title", TypeRef::named_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let r: &Arc<PostRow> = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(r.title.clone()))))
            })
        }))
        .field(Field::new("body", TypeRef::named_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let r: &Arc<PostRow> = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(r.body.clone()))))
            })
        }))
        .field(Field::new("createdAt", TypeRef::named_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let r: &Arc<PostRow> = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(iso(r.created_at)))))
            })
        }))
        .field(Field::new("authorId", TypeRef::named_nn(TypeRef::ID), |ctx| {
            FieldFuture::new(async move {
                let r: &Arc<PostRow> = ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(r.author_id.clone()))))
            })
        }))
        .field(Field::new("author", TypeRef::named("User"), |ctx| {
            FieldFuture::new(async move {
                let r: &Arc<PostRow> = ctx.parent_value.try_downcast_ref().unwrap();
                let author_id = r.author_id.clone();
                let loader = ctx.data_unchecked::<DataLoader<UserLoader>>();
                match loader.load_one(author_id).await.map_err(internal_err)? {
                    Some(u) => Ok(Some(FieldValue::owned_any((u, false)))),
                    None => Ok(None),
                }
            })
        }));
    sb.register(post)
}

// ── Type : AuthPayload ───────────────────────────────────────────────────────

fn register_auth_payload_type(sb: SchemaBuilder) -> SchemaBuilder {
    let ap = Object::new("AuthPayload")
        .field(Field::new("token", TypeRef::named_nn(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let p: &Arc<(String, Option<String>, Arc<(UserRow, bool)>)> =
                    ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::value(Value::from(p.0.clone()))))
            })
        }))
        .field(Field::new("expiresAt", TypeRef::named(TypeRef::STRING), |ctx| {
            FieldFuture::new(async move {
                let p: &Arc<(String, Option<String>, Arc<(UserRow, bool)>)> =
                    ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(match &p.1 {
                    Some(s) => FieldValue::value(Value::from(s.clone())),
                    None => FieldValue::NULL,
                }))
            })
        }))
        .field(Field::new("user", TypeRef::named_nn("User"), |ctx| {
            FieldFuture::new(async move {
                let p: &Arc<(String, Option<String>, Arc<(UserRow, bool)>)> =
                    ctx.parent_value.try_downcast_ref().unwrap();
                Ok(Some(FieldValue::borrowed_any(p.2.as_ref())))
            })
        }));
    sb.register(ap)
}

// ── Inputs ───────────────────────────────────────────────────────────────────

fn register_input_types(sb: SchemaBuilder) -> SchemaBuilder {
    let register_input = InputObject::new("RegisterInput")
        .field(InputValue::new("username", TypeRef::named_nn(TypeRef::STRING)))
        .field(InputValue::new("password", TypeRef::named_nn(TypeRef::STRING)))
        .field(InputValue::new("name", TypeRef::named_nn(TypeRef::STRING)))
        .field(InputValue::new("email", TypeRef::named_nn(TypeRef::STRING)));

    let create_user_input = InputObject::new("CreateUserInput")
        .field(InputValue::new("username", TypeRef::named_nn(TypeRef::STRING)))
        .field(InputValue::new("password", TypeRef::named_nn(TypeRef::STRING)))
        .field(InputValue::new("name", TypeRef::named_nn(TypeRef::STRING)))
        .field(InputValue::new("email", TypeRef::named_nn(TypeRef::STRING)))
        .field(InputValue::new("role", TypeRef::named(TypeRef::STRING)));

    sb.register(register_input).register(create_user_input)
}

// ── Query root ───────────────────────────────────────────────────────────────

fn build_query() -> Object {
    Object::new("Query")
        // me
        .field(Field::new("me", TypeRef::named("User"), |ctx| {
            FieldFuture::new(async move {
                let v = viewer(&ctx)?;
                let uid = v.id.clone();
                let row = repo::user_by_id(&dbs(&ctx).auth, &uid).await.map_err(internal_err)?;
                Ok(row.map(|u| FieldValue::owned_any((u, false))))
            })
        }))
        // user
        .field(
            Field::new("user", TypeRef::named("User"), |ctx| {
                FieldFuture::new(async move {
                    need(&ctx, Permission::ProfileRead)?;
                    let id = ctx.args.try_get("id")?.string()?.to_string();
                    let row = repo::user_by_id(&dbs(&ctx).auth, &id).await.map_err(internal_err)?;
                    Ok(row.map(|u| FieldValue::owned_any((u, false))))
                })
            })
            .argument(InputValue::new("id", TypeRef::named_nn(TypeRef::ID))),
        )
        // users
        .field(
            Field::new("users", TypeRef::named_nn_list_nn("User"), |ctx| {
                FieldFuture::new(async move {
                    need(&ctx, Permission::UsersList)?;
                    let (limit, offset) = page(&ctx);
                    let rows = repo::list_users(&dbs(&ctx).auth, limit, offset).await.map_err(internal_err)?;
                    let list: Vec<FieldValue<'_>> = rows.into_iter()
                        .map(|u| FieldValue::owned_any((u, false)))
                        .collect();
                    Ok(Some(FieldValue::list(list)))
                })
            })
            .argument(InputValue::new("limit", TypeRef::named(TypeRef::INT)))
            .argument(InputValue::new("offset", TypeRef::named(TypeRef::INT))),
        )
        // post
        .field(
            Field::new("post", TypeRef::named("Post"), |ctx| {
                FieldFuture::new(async move {
                    need(&ctx, Permission::PostsRead)?;
                    let id = ctx.args.try_get("id")?.string()?.to_string();
                    let row = repo::post_by_id(&dbs(&ctx).data, &id).await.map_err(internal_err)?;
                    Ok(row.map(|r| FieldValue::owned_any(Arc::new(r))))
                })
            })
            .argument(InputValue::new("id", TypeRef::named_nn(TypeRef::ID))),
        )
        // posts
        .field(
            Field::new("posts", TypeRef::named_nn_list_nn("Post"), |ctx| {
                FieldFuture::new(async move {
                    need(&ctx, Permission::PostsRead)?;
                    let author_id = ctx.args.try_get("authorId").ok().and_then(|v| v.string().ok().map(|s| s.to_string()));
                    let (limit, offset) = page(&ctx);
                    let rows = repo::list_posts(&dbs(&ctx).data, author_id.as_deref(), limit, offset)
                        .await
                        .map_err(internal_err)?;
                    let list: Vec<FieldValue<'_>> = rows.into_iter()
                        .map(|r| FieldValue::owned_any(Arc::new(r)))
                        .collect();
                    Ok(Some(FieldValue::list(list)))
                })
            })
            .argument(InputValue::new("authorId", TypeRef::named(TypeRef::ID)))
            .argument(InputValue::new("limit", TypeRef::named(TypeRef::INT)))
            .argument(InputValue::new("offset", TypeRef::named(TypeRef::INT))),
        )
}

// ── Mutation root ────────────────────────────────────────────────────────────

fn build_mutation() -> Object {
    Object::new("Mutation")
        // register
        .field(
            Field::new("register", TypeRef::named_nn("User"), |ctx| {
                FieldFuture::new(async move {
                    if !cfg(&ctx).allow_registration {
                        return Err(err_ext("FORBIDDEN", "Public registration is disabled"));
                    }
                    let input = ctx.args.try_get("input")?;
                    let obj = input.object()?;
                    let username = obj.try_get("username")?.string()?.to_string();
                    let password = obj.try_get("password")?.string()?.to_string();
                    let name = obj.try_get("name")?.string()?.to_string();
                    let email = obj.try_get("email")?.string()?.to_string();
                    let row = accounts::create(cfg(&ctx), &dbs(&ctx).auth, &username, &password, &name, &email, ROLE_USER)
                        .await
                        .map_err(map_account_err)?;
                    tracing::info!("Inscription user={} ip={}", row.username, client_ip(&ctx));
                    Ok(Some(FieldValue::owned_any((row, true))))
                })
            })
            .argument(InputValue::new("input", TypeRef::named_nn("RegisterInput"))),
        )
        // login
        .field(
            Field::new("login", TypeRef::named_nn("AuthPayload"), |ctx| {
                FieldFuture::new(async move {
                    let username = ctx.args.try_get("username")?.string()?.trim().to_lowercase();
                    let password = ctx.args.try_get("password")?.string()?.to_string();
                    let never_expires = ctx.args.try_get("neverExpires").ok().and_then(|v| v.boolean().ok()).unwrap_or(false);
                    let c = cfg(&ctx);
                    let d = dbs(&ctx);
                    let ip = client_ip(&ctx);
                    let guard = ctx.data_unchecked::<Arc<LoginGuard>>();
                    let dummy = ctx.data_unchecked::<DummyHash>();

                    if let Err(secs) = guard.check(ip, &username) {
                        tracing::warn!("Connexion bloquée user={username} ip={ip}");
                        return Err(err_ext("TOO_MANY_ATTEMPTS", format!("Too many failed attempts, retry in {secs} seconds")));
                    }
                    let user = repo::user_by_username(&d.auth, &username).await.map_err(internal_err)?;
                    let (hash, known) = match &user {
                        Some(u) => (u.password_hash.clone(), true),
                        None => (dummy.0.clone(), false),
                    };
                    let password_ok = auth::verify_password(password, hash).await;
                    let user = match (known, password_ok, user) {
                        (true, true, Some(u)) => u,
                        _ => {
                            guard.failure(ip, &username);
                            tracing::warn!("Connexion refusée user={username} ip={ip}");
                            return Err(err_ext("UNAUTHENTICATED", "Invalid username or password"));
                        }
                    };
                    guard.success(ip, &username);

                    if never_expires && !c.allow_non_expiring_tokens {
                        return Err(err_ext("FORBIDDEN", "Non-expiring tokens are disabled on this server"));
                    }
                    if never_expires && !RoleFactory::has(&user.role, Permission::TokenNeverExpires) {
                        return Err(err_ext("FORBIDDEN", "Your role cannot request non-expiring tokens"));
                    }
                    let now = auth::now();
                    let expires_at = if never_expires || c.token_ttl_hours == 0 {
                        None
                    } else {
                        Some(now + (c.token_ttl_hours as i64) * 3600)
                    };
                    let (token, token_hash) = auth::new_token();
                    repo::insert_token(&d.auth, &token_hash, &user.id, now, expires_at)
                        .await
                        .map_err(internal_err)?;
                    tracing::info!("Connexion réussie user={} ip={}", user.username, ip);
                    let payload = Arc::new((token, expires_at.map(iso), Arc::new((user, true))));
                    Ok(Some(FieldValue::owned_any(payload)))
                })
            })
            .argument(InputValue::new("username", TypeRef::named_nn(TypeRef::STRING)))
            .argument(InputValue::new("password", TypeRef::named_nn(TypeRef::STRING)))
            .argument(InputValue::new("neverExpires", TypeRef::named(TypeRef::BOOLEAN))),
        )
        // logout
        .field(Field::new("logout", TypeRef::named_nn(TypeRef::BOOLEAN), |ctx| {
            FieldFuture::new(async move {
                let v = viewer(&ctx)?;
                if v.key_id.is_some() {
                    return Err(err_ext("BAD_USER_INPUT", "API keys cannot log out: revoke the key from the admin panel"));
                }
                let hash = v.token_hash.clone();
                repo::delete_token(&dbs(&ctx).auth, &hash).await.map_err(internal_err)?;
                tracing::info!("Déconnexion user={}", v.username);
                Ok(Some(FieldValue::value(Value::from(true))))
            })
        }))
        // logoutAll
        .field(Field::new("logoutAll", TypeRef::named_nn(TypeRef::BOOLEAN), |ctx| {
            FieldFuture::new(async move {
                let v = viewer(&ctx)?;
                let uid = v.id.clone();
                repo::delete_user_tokens(&dbs(&ctx).auth, &uid, None).await.map_err(internal_err)?;
                tracing::info!("Déconnexion globale user={}", v.username);
                Ok(Some(FieldValue::value(Value::from(true))))
            })
        }))
        // changePassword
        .field(
            Field::new("changePassword", TypeRef::named_nn(TypeRef::BOOLEAN), |ctx| {
                FieldFuture::new(async move {
                    let v = viewer(&ctx)?;
                    let old_password = ctx.args.try_get("oldPassword")?.string()?.to_string();
                    let new_password = ctx.args.try_get("newPassword")?.string()?.to_string();
                    accounts::check_password(&new_password, cfg(&ctx).password_min_length)
                        .map_err(|m| err_ext("BAD_USER_INPUT", m))?;
                    let uid = v.id.clone();
                    let uname = v.username.clone();
                    let token_hash = v.token_hash.clone();
                    let d = dbs(&ctx);
                    let user = repo::user_by_id(&d.auth, &uid)
                        .await
                        .map_err(internal_err)?
                        .ok_or_else(|| err_ext("UNAUTHENTICATED", "Unknown user"))?;
                    if !auth::verify_password(old_password, user.password_hash).await {
                        tracing::warn!("Changement de mot de passe refusé user={} ip={}", uname, client_ip(&ctx));
                        return Err(err_ext("UNAUTHENTICATED", "Current password is incorrect"));
                    }
                    let hash = auth::hash_password(new_password).await.map_err(internal_err)?;
                    repo::set_password(&d.auth, &uid, &hash).await.map_err(internal_err)?;
                    repo::delete_user_tokens(&d.auth, &uid, Some(&token_hash)).await.map_err(internal_err)?;
                    tracing::info!("Mot de passe changé user={uname}");
                    Ok(Some(FieldValue::value(Value::from(true))))
                })
            })
            .argument(InputValue::new("oldPassword", TypeRef::named_nn(TypeRef::STRING)))
            .argument(InputValue::new("newPassword", TypeRef::named_nn(TypeRef::STRING))),
        )
        // createUser
        .field(
            Field::new("createUser", TypeRef::named_nn("User"), |ctx| {
                FieldFuture::new(async move {
                    let a = need(&ctx, Permission::UsersManage)?;
                    let aname = a.username.clone();
                    let input = ctx.args.try_get("input")?;
                    let obj = input.object()?;
                    let username = obj.try_get("username")?.string()?.to_string();
                    let password = obj.try_get("password")?.string()?.to_string();
                    let name = obj.try_get("name")?.string()?.to_string();
                    let email = obj.try_get("email")?.string()?.to_string();
                    let role_str = obj.try_get("role").ok().and_then(|v| v.string().ok().map(|s| s.to_string()))
                        .unwrap_or_else(|| ROLE_USER.to_string());
                    let role = RoleFactory::get(&role_str)
                        .ok_or_else(|| err_ext("BAD_USER_INPUT", format!("Unknown role. Available: {}", RoleFactory::names().join(", "))))?
                        .name;
                    let row = accounts::create(cfg(&ctx), &dbs(&ctx).auth, &username, &password, &name, &email, role)
                        .await
                        .map_err(map_account_err)?;
                    tracing::info!("Compte créé user={} role={} par={}", row.username, row.role, aname);
                    Ok(Some(FieldValue::owned_any((row, true))))
                })
            })
            .argument(InputValue::new("input", TypeRef::named_nn("CreateUserInput"))),
        )
        // deleteUser
        .field(
            Field::new("deleteUser", TypeRef::named_nn(TypeRef::BOOLEAN), |ctx| {
                FieldFuture::new(async move {
                    let a = need(&ctx, Permission::UsersManage)?;
                    let aid = a.id.clone();
                    let aname = a.username.clone();
                    let id = ctx.args.try_get("id")?.string()?.to_string();
                    if id == aid {
                        return Err(err_ext("BAD_USER_INPUT", "You cannot delete your own account"));
                    }
                    let d = dbs(&ctx);
                    let target = repo::user_by_id(&d.auth, &id)
                        .await
                        .map_err(internal_err)?
                        .ok_or_else(|| err_ext("NOT_FOUND", "User not found"))?;
                    accounts::delete_user(d, &target.id).await.map_err(|e| {
                        tracing::error!("Suppression compte {} incomplète: {e}", target.username);
                        internal_err(e)
                    })?;
                    tracing::info!("Compte supprimé user={} par={}", target.username, aname);
                    Ok(Some(FieldValue::value(Value::from(true))))
                })
            })
            .argument(InputValue::new("id", TypeRef::named_nn(TypeRef::ID))),
        )
        // createPost
        .field(
            Field::new("createPost", TypeRef::named_nn("Post"), |ctx| {
                FieldFuture::new(async move {
                    let v = need(&ctx, Permission::PostsWriteOwn)?;
                    let uid = v.id.clone();
                    let title = ctx.args.try_get("title")?.string()?.to_string();
                    let body = ctx.args.try_get("body")?.string()?.to_string();
                    let title = accounts::check_text(&title, "Title", 255).map_err(|m| err_ext("BAD_USER_INPUT", m))?;
                    let body = accounts::check_text(&body, "Body", 20_000).map_err(|m| err_ext("BAD_USER_INPUT", m))?;
                    let row = PostRow {
                        id: uuid::Uuid::now_v7().to_string(),
                        author_id: uid,
                        title,
                        body,
                        created_at: auth::now(),
                    };
                    repo::insert_post(&dbs(&ctx).data, &row).await.map_err(internal_err)?;
                    Ok(Some(FieldValue::owned_any(Arc::new(row))))
                })
            })
            .argument(InputValue::new("title", TypeRef::named_nn(TypeRef::STRING)))
            .argument(InputValue::new("body", TypeRef::named_nn(TypeRef::STRING))),
        )
        // updatePost
        .field(
            Field::new("updatePost", TypeRef::named_nn("Post"), |ctx| {
                FieldFuture::new(async move {
                    let v = viewer(&ctx)?;
                    let vid = v.id.clone();
                    let can_any = v.can(Permission::PostsWriteAny);
                    let can_own = v.can(Permission::PostsWriteOwn);
                    let id = ctx.args.try_get("id")?.string()?.to_string();
                    let title = ctx.args.try_get("title").ok().and_then(|v| v.string().ok().map(|s| s.to_string()));
                    let body = ctx.args.try_get("body").ok().and_then(|v| v.string().ok().map(|s| s.to_string()));
                    let d = dbs(&ctx);
                    let post = repo::post_by_id(&d.data, &id)
                        .await
                        .map_err(internal_err)?
                        .ok_or_else(|| err_ext("NOT_FOUND", "Post not found"))?;
                    let allowed = can_any || (post.author_id == vid && can_own);
                    if !allowed {
                        return Err(err_ext("FORBIDDEN", "You can only edit your own posts"));
                    }
                    let new_title = title.map(|t| accounts::check_text(&t, "Title", 255).map_err(|m| err_ext("BAD_USER_INPUT", m))).transpose()?;
                    let new_body = body.map(|b| accounts::check_text(&b, "Body", 20_000).map_err(|m| err_ext("BAD_USER_INPUT", m))).transpose()?;
                    repo::update_post_fields(&d.data, &post.id, new_title.as_deref(), new_body.as_deref())
                        .await
                        .map_err(internal_err)?;
                    let updated = repo::post_by_id(&d.data, &post.id)
                        .await
                        .map_err(internal_err)?
                        .ok_or_else(|| err_ext("NOT_FOUND", "Post not found"))?;
                    Ok(Some(FieldValue::owned_any(Arc::new(updated))))
                })
            })
            .argument(InputValue::new("id", TypeRef::named_nn(TypeRef::ID)))
            .argument(InputValue::new("title", TypeRef::named(TypeRef::STRING)))
            .argument(InputValue::new("body", TypeRef::named(TypeRef::STRING))),
        )
        // deletePost
        .field(
            Field::new("deletePost", TypeRef::named_nn(TypeRef::BOOLEAN), |ctx| {
                FieldFuture::new(async move {
                    let v = viewer(&ctx)?;
                    let vid = v.id.clone();
                    let can_any = v.can(Permission::PostsWriteAny);
                    let can_own = v.can(Permission::PostsWriteOwn);
                    let id = ctx.args.try_get("id")?.string()?.to_string();
                    let d = dbs(&ctx);
                    let post = repo::post_by_id(&d.data, &id)
                        .await
                        .map_err(internal_err)?
                        .ok_or_else(|| err_ext("NOT_FOUND", "Post not found"))?;
                    let allowed = can_any || (post.author_id == vid && can_own);
                    if !allowed {
                        return Err(err_ext("FORBIDDEN", "You can only delete your own posts"));
                    }
                    repo::delete_post(&d.data, &post.id).await.map_err(internal_err)?;
                    Ok(Some(FieldValue::value(Value::from(true))))
                })
            })
            .argument(InputValue::new("id", TypeRef::named_nn(TypeRef::ID))),
        )
}

fn map_account_err(e: AccountError) -> async_graphql::Error {
    match e {
        AccountError::Invalid(m) => err_ext("BAD_USER_INPUT", m),
        AccountError::Taken => err_ext("USERNAME_TAKEN", "Username already taken"),
        AccountError::Internal(m) => internal_err(m),
    }
}

// ── Point d'entrée ───────────────────────────────────────────────────────────

pub fn build(
    cfg: Arc<Config>,
    dbs: Dbs,
    throttle: Arc<LoginGuard>,
    dummy_hash: String,
    entities: Vec<EntityDef>,
) -> AppSchema {
    let mut sb = dynamic::Schema::build("Query", Some("Mutation"), None);

    // Types existants
    sb = register_user_type(sb);
    sb = register_post_type(sb);
    sb = register_auth_payload_type(sb);
    sb = register_input_types(sb);

    let mut query = build_query();
    let mut mutation = build_mutation();

    // Entités factory
    for entity in &entities {
        let (new_sb, new_q, new_m) = factory_builder::register_entity(sb, entity, query, mutation);
        sb = new_sb;
        query = new_q;
        mutation = new_m;
    }

    sb = sb.register(query).register(mutation);

    if !cfg.enable_introspection {
        sb = sb.disable_introspection();
    }

    sb.data(cfg)
        .data(dbs.clone())
        .data(DataLoader::new(UserLoader { db: dbs.auth.clone() }, tokio::spawn))
        .data(throttle)
        .data(DummyHash(dummy_hash))
        .finish()
        .expect("Schéma GraphQL invalide")
}

// ── SDL pour apidoc (sans DB, sans config) ───────────────────────────────────

#[cfg(test)]
pub fn sdl_for_docs() -> String {
    // Schéma minimal pour les tests de documentation
    let sb = dynamic::Schema::build("Query", Some("Mutation"), None);
    let sb = register_user_type(sb);
    let sb = register_post_type(sb);
    let sb = register_auth_payload_type(sb);
    let sb = register_input_types(sb);
    let query = build_query();
    let mutation = build_mutation();
    let sb = sb.register(query).register(mutation);
    sb.finish().expect("schéma test invalide").sdl()
}

#[cfg(test)]
mod tests {
    use super::iso;

    #[test]
    fn iso_formats_known_dates() {
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(86_399), "1970-01-01T23:59:59Z");
        assert_eq!(iso(-1), "1969-12-31T23:59:59Z");
        assert_eq!(iso(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso(1_700_000_000), "2023-11-14T22:13:20Z");
    }
}
