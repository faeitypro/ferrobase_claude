//! Panel d'administration : serveur HTTP séparé, local uniquement, protégé par identifiant + mot de passe.

use crate::{
    accounts::{self, AccountError},
    auth::{self, LoginThrottle},
    config::Config,
    repo::{self, BanRow},
    roles::{RoleFactory, ROLE_ADMIN},
    runtime::{Ban, Runtime},
    schema::Dbs,
};
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use std::sync::Arc as StdArc;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const COOKIE: &str = "panel_session";
const INDEX_HTML: &str = include_str!("../panel/index.html");
const APP_JS: &str = include_str!("../panel/app.js");
const APP_CSS: &str = include_str!("../panel/app.css");

type Res = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn fail(code: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<Value>) {
    (code, Json(json!({ "error": msg.into() })))
}

fn internal(e: impl std::fmt::Display) -> (StatusCode, Json<Value>) {
    tracing::error!("Panel: erreur interne: {e}");
    fail(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
}

fn ok(v: Value) -> Res {
    Ok(Json(v))
}

fn deny(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn digest(s: &str) -> [u8; 32] {
    Sha256::digest(s.as_bytes()).into()
}

/// Comparaison en temps constant.
fn ct_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[derive(Clone)]
pub struct PanelState {
    cfg: Arc<Config>,
    dbs: Dbs,
    rt: Arc<Runtime>,
    sessions: Arc<Mutex<HashMap<String, Instant>>>,
    throttle: Arc<LoginThrottle>,
    routes: StdArc<Value>,
    user_digest: [u8; 32],
    pass_digest: [u8; 32],
    allowed_hosts: Arc<Vec<String>>,
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    let h = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in h.split(';') {
        if let Some(v) = part.trim().strip_prefix("panel_session=") {
            return Some(v.to_string());
        }
    }
    None
}

impl PanelState {
    fn session_valid(&self, headers: &HeaderMap) -> bool {
        let Some(tok) = cookie_token(headers) else {
            return false;
        };
        let hash = auth::hash_token(&tok);
        let now = Instant::now();
        let mut m = self.sessions.lock().unwrap();
        m.retain(|_, exp| *exp > now);
        match m.get_mut(&hash) {
            Some(exp) => {
                *exp = now + Duration::from_secs(self.cfg.panel_session_minutes * 60);
                true
            }
            None => false,
        }
    }
}

pub fn build(cfg: Arc<Config>, dbs: Dbs, rt: Arc<Runtime>, password: &str, routes: StdArc<Value>) -> Router {
    let port = cfg.panel_port;
    let mut hosts = vec![format!("127.0.0.1:{port}"), format!("localhost:{port}"), format!("[::1]:{port}")];
    hosts.extend(cfg.panel_allowed_hosts.iter().cloned());
    let ps = PanelState {
        throttle: Arc::new(LoginThrottle::new(cfg.panel_login_max_attempts, cfg.panel_lockout_seconds)),
        user_digest: digest(&cfg.panel_username),
        pass_digest: digest(password),
        allowed_hosts: Arc::new(hosts),
        sessions: Arc::new(Mutex::new(HashMap::new())),
        routes,
        cfg,
        dbs,
        rt,
    };
    Router::new()
        .route("/", get(index))
        .route("/app.js", get(js))
        .route("/app.css", get(css))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/state", get(state))
        .route("/api/routes", get(routes_doc))
        .route("/api/shutdown", post(shutdown))
        .route("/api/sessions/revoke", post(session_revoke))
        .route("/api/users/create", post(user_create))
        .route("/api/users/role", post(user_role))
        .route("/api/users/logout", post(user_logout))
        .route("/api/users/delete", post(user_delete))
        .route("/api/keys/create", post(key_create))
        .route("/api/keys/revoke", post(key_revoke))
        .route("/api/ips/ban", post(ip_ban))
        .route("/api/ips/unban", post(ip_unban))
        .layer(middleware::from_fn_with_state(ps.clone(), guard))
        .with_state(ps)
}

pub async fn serve(cfg: Arc<Config>, app: Router, handle: axum_server::Handle) -> anyhow::Result<()> {
    let ip: IpAddr = cfg.panel_host.parse()?;
    let addr = SocketAddr::new(ip, cfg.panel_port);
    axum_server::bind(addr)
        .handle(handle)
        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
        .await?;
    Ok(())
}

/// Garde-fous : origine locale, en-tête Host (anti DNS-rebinding), CSRF, session, en-têtes de sécurité.
async fn guard(
    State(ps): State<PanelState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    if !ps.cfg.panel_allow_non_local && !peer.ip().is_loopback() {
        return deny(StatusCode::FORBIDDEN, "Local access only");
    }
    let host_ok = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map_or(false, |h| ps.allowed_hosts.iter().any(|a| a.eq_ignore_ascii_case(h)));
    if !host_ok {
        return deny(StatusCode::FORBIDDEN, "Invalid Host header");
    }
    if req.method() != Method::GET && !req.headers().contains_key("x-panel-request") {
        return deny(StatusCode::BAD_REQUEST, "Missing X-Panel-Request header");
    }
    if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let allowed = ps
            .allowed_hosts
            .iter()
            .any(|a| origin.eq_ignore_ascii_case(&format!("http://{a}")));
        if !allowed {
            return deny(StatusCode::FORBIDDEN, "Invalid Origin");
        }
    }
    let path = req.uri().path();
    if path.starts_with("/api/") && path != "/api/login" && !ps.session_valid(req.headers()) {
        return deny(StatusCode::UNAUTHORIZED, "Authentication required");
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; \
             base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        ),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

// ---------- pages ----------

async fn index() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], INDEX_HTML)
}

async fn js() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], APP_JS)
}

async fn css() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], APP_CSS)
}

// ---------- session ----------

#[derive(Deserialize)]
struct LoginBody {
    username: String,
    password: String,
}

async fn login(
    State(ps): State<PanelState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(b): Json<LoginBody>,
) -> Response {
    let key = peer.ip().to_string();
    if let Err(secs) = ps.throttle.check(&key) {
        tracing::warn!("Panel: connexion bloquée (trop d'échecs) ip={key}");
        return deny(StatusCode::TOO_MANY_REQUESTS, &format!("Too many attempts, retry in {secs} seconds"));
    }
    let user_ok = ct_eq(&digest(&b.username), &ps.user_digest);
    let pass_ok = ct_eq(&digest(&b.password), &ps.pass_digest);
    if !(user_ok & pass_ok) {
        ps.throttle.failure(&key);
        tracing::warn!("Panel: connexion refusée ip={key}");
        tokio::time::sleep(Duration::from_millis(400)).await;
        return deny(StatusCode::UNAUTHORIZED, "Invalid credentials");
    }
    ps.throttle.success(&key);
    let (token, hash) = auth::new_token();
    let secs = ps.cfg.panel_session_minutes * 60;
    ps.sessions.lock().unwrap().insert(hash, Instant::now() + Duration::from_secs(secs));
    tracing::info!("Panel: connexion réussie ip={key}");
    let cookie = format!("{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={secs}");
    let mut res = Json(json!({ "ok": true })).into_response();
    res.headers_mut().append(header::SET_COOKIE, HeaderValue::from_str(&cookie).unwrap());
    res
}

async fn logout(State(ps): State<PanelState>, headers: HeaderMap) -> Response {
    if let Some(tok) = cookie_token(&headers) {
        ps.sessions.lock().unwrap().remove(&auth::hash_token(&tok));
    }
    let mut res = Json(json!({ "ok": true })).into_response();
    res.headers_mut().append(
        header::SET_COOKIE,
        HeaderValue::from_str(&format!("{COOKIE}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0")).unwrap(),
    );
    res
}

// ---------- état en direct ----------

async fn state(State(ps): State<PanelState>) -> Res {
    let cfg = &ps.cfg;
    let now = auth::now();
    let sessions = repo::list_sessions(&ps.dbs.auth, now).await.map_err(internal)?;
    let users = repo::list_users(&ps.dbs.auth, 1000, 0).await.map_err(internal)?;
    let keys = repo::list_api_keys(&ps.dbs.auth).await.map_err(internal)?;
    let m = ps.rt.metrics.read().unwrap().clone();

    let (sess_json, ip_json, req_json) = {
        let act = ps.rt.activity.lock().unwrap();
        let sess_json: Vec<Value> = sessions
            .iter()
            .map(|s| {
                let st = act.by_token.get(&s.token_hash);
                json!({
                    "id": s.token_hash, "user_id": s.user_id, "username": s.username, "role": s.role,
                    "created_at": s.created_at, "expires_at": s.expires_at,
                    "ip": st.map(|x| x.ip.clone()), "last_seen": st.map(|x| x.last_seen),
                    "requests": st.map(|x| x.count).unwrap_or(0),
                })
            })
            .collect();
        let mut ips: Vec<_> = act.by_ip.iter().collect();
        ips.sort_by(|a, b| b.1.last_seen.cmp(&a.1.last_seen));
        let ip_json: Vec<Value> = ips
            .into_iter()
            .take(100)
            .map(|(ip, s)| {
                json!({
                    "ip": ip, "requests": s.count, "last_seen": s.last_seen,
                    "user": s.last_user, "banned": ps.rt.is_banned(ip),
                })
            })
            .collect();
        let log = ps.rt.log.lock().unwrap();
        let req_json: Vec<Value> = log
            .iter()
            .rev()
            .take(300)
            .map(|e| {
                json!({
                    "ts": e.ts, "ip": e.ip, "user": e.user, "role": e.role, "auth": e.auth,
                    "op": e.op, "ok": e.ok, "error": e.error, "ms": e.duration_ms,
                })
            })
            .collect();
        (sess_json, ip_json, req_json)
    };

    let users_json: Vec<Value> = users
        .iter()
        .map(|u| {
            json!({
                "id": u.id, "username": u.username, "name": u.name, "email": u.email,
                "role": u.role, "created_at": u.created_at,
                "sessions": sessions.iter().filter(|s| s.user_id == u.id).count(),
                "keys": keys.iter().filter(|k| k.user_id == u.id).count(),
            })
        })
        .collect();
    let keys_json: Vec<Value> = keys
        .iter()
        .map(|k| {
            json!({
                "id": k.id, "name": k.name, "user_id": k.user_id, "username": k.username,
                "created_at": k.created_at, "last_used_at": k.last_used_at,
            })
        })
        .collect();
    let bans_json: Vec<Value> = ps
        .rt
        .bans_snapshot()
        .into_iter()
        .map(|(ip, b)| json!({ "ip": ip, "reason": b.reason, "created_at": b.created_at, "expires_at": b.expires_at }))
        .collect();
    let roles_json: Vec<Value> = RoleFactory::all()
        .iter()
        .map(|r| {
            json!({
                "name": r.name, "label": r.label, "description": r.description,
                "permissions": r.permissions.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
            })
        })
        .collect();

    ok(json!({
        "now": now,
        "server": {
            "version": env!("CARGO_PKG_VERSION"),
            "latest": cfg.latest_version,
            "api_addr": format!("{}:{}", cfg.host, cfg.port),
            "tls": cfg.tls_enabled,
            "graphql_path": cfg.graphql_path,
            "db_auth": format!("{:?}", ps.dbs.auth.kind),
            "db_data": format!("{:?}", ps.dbs.data.kind),
            "panel_addr": format!("{}:{}", cfg.panel_host, cfg.panel_port),
            "started_at": ps.rt.started_unix,
        },
        "process": {
            "ram_bytes": m.proc_mem, "cpu_percent": m.proc_cpu,
            "sys_total_bytes": m.sys_total_mem, "sys_used_bytes": m.sys_used_mem,
            "sys_cpu_percent": m.sys_cpu, "cpu_count": m.cpu_count,
            "uptime_seconds": ps.rt.started.elapsed().as_secs(),
            "db_auth_connections": ps.dbs.auth.pool.size(),
            "db_auth_idle": ps.dbs.auth.pool.num_idle(),
        },
        "totals": {
            "requests": ps.rt.requests_total.load(std::sync::atomic::Ordering::Relaxed),
            "errors": ps.rt.errors_total.load(std::sync::atomic::Ordering::Relaxed),
        },
        "sessions": sess_json,
        "users": users_json,
        "keys": keys_json,
        "requests": req_json,
        "ips": ip_json,
        "bans": bans_json,
        "roles": roles_json,
    }))
}

/// Documentation des routes (statique : calculée au démarrage).
async fn routes_doc(State(ps): State<PanelState>) -> Res {
    ok(ps.routes.as_ref().clone())
}

// ---------- actions ----------

async fn admin_count(ps: &PanelState) -> Result<usize, (StatusCode, Json<Value>)> {
    let users = repo::list_users(&ps.dbs.auth, 10_000, 0).await.map_err(internal)?;
    Ok(users.iter().filter(|u| u.role == ROLE_ADMIN).count())
}

async fn shutdown(State(ps): State<PanelState>) -> Res {
    tracing::warn!("Panel: arrêt de l'API demandé");
    let rt = ps.rt.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        rt.shutdown.notify_one();
    });
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct IdBody {
    id: String,
}

async fn session_revoke(State(ps): State<PanelState>, Json(b): Json<IdBody>) -> Res {
    repo::delete_token(&ps.dbs.auth, &b.id).await.map_err(internal)?;
    ps.rt.activity.lock().unwrap().by_token.remove(&b.id);
    tracing::info!("Panel: session révoquée");
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct NewUser {
    username: String,
    password: String,
    name: String,
    email: String,
    role: String,
}

async fn user_create(State(ps): State<PanelState>, Json(b): Json<NewUser>) -> Res {
    match accounts::create(&ps.cfg, &ps.dbs.auth, &b.username, &b.password, &b.name, &b.email, &b.role).await {
        Ok(u) => {
            tracing::info!("Panel: compte créé user={} role={}", u.username, u.role);
            ok(json!({ "ok": true, "id": u.id }))
        }
        Err(AccountError::Invalid(m)) => Err(fail(StatusCode::BAD_REQUEST, m)),
        Err(AccountError::Taken) => Err(fail(StatusCode::CONFLICT, "Username already taken")),
        Err(AccountError::Internal(m)) => Err(internal(m)),
    }
}

#[derive(Deserialize)]
struct RoleBody {
    user_id: String,
    role: String,
}

async fn user_role(State(ps): State<PanelState>, Json(b): Json<RoleBody>) -> Res {
    if RoleFactory::get(&b.role).is_none() {
        return Err(fail(StatusCode::BAD_REQUEST, "Unknown role"));
    }
    let u = repo::user_by_id(&ps.dbs.auth, &b.user_id)
        .await
        .map_err(internal)?
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "User not found"))?;
    if u.role == ROLE_ADMIN && b.role != ROLE_ADMIN && admin_count(&ps).await? <= 1 {
        return Err(fail(StatusCode::CONFLICT, "Cannot remove the last administrator"));
    }
    repo::set_role(&ps.dbs.auth, &u.id, &b.role).await.map_err(internal)?;
    tracing::info!("Panel: rôle de {} changé {} -> {}", u.username, u.role, b.role);
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct UserIdBody {
    user_id: String,
}

async fn user_logout(State(ps): State<PanelState>, Json(b): Json<UserIdBody>) -> Res {
    repo::delete_user_tokens(&ps.dbs.auth, &b.user_id, None).await.map_err(internal)?;
    tracing::info!("Panel: toutes les sessions de l'utilisateur {} ont été révoquées", b.user_id);
    ok(json!({ "ok": true }))
}

async fn user_delete(State(ps): State<PanelState>, Json(b): Json<UserIdBody>) -> Res {
    let u = repo::user_by_id(&ps.dbs.auth, &b.user_id)
        .await
        .map_err(internal)?
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "User not found"))?;
    if u.role == ROLE_ADMIN && admin_count(&ps).await? <= 1 {
        return Err(fail(StatusCode::CONFLICT, "Cannot delete the last administrator"));
    }
    accounts::delete_user(&ps.dbs, &u.id).await.map_err(internal)?;
    tracing::info!("Panel: compte supprimé user={}", u.username);
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct KeyBody {
    user_id: String,
    name: String,
}

async fn key_create(State(ps): State<PanelState>, Json(b): Json<KeyBody>) -> Res {
    let name = accounts::check_text(&b.name, "Name", 100).map_err(|m| fail(StatusCode::BAD_REQUEST, m))?;
    let u = repo::user_by_id(&ps.dbs.auth, &b.user_id)
        .await
        .map_err(internal)?
        .ok_or_else(|| fail(StatusCode::NOT_FOUND, "User not found"))?;
    let (key, hash) = auth::new_api_key();
    let id = uuid::Uuid::now_v7().to_string();
    repo::insert_api_key(&ps.dbs.auth, &id, &name, &hash, &u.id, auth::now())
        .await
        .map_err(internal)?;
    tracing::info!("Panel: clé API créée name={} compte={}", name, u.username);
    ok(json!({ "ok": true, "id": id, "key": key, "name": name, "username": u.username }))
}

async fn key_revoke(State(ps): State<PanelState>, Json(b): Json<IdBody>) -> Res {
    repo::delete_api_key(&ps.dbs.auth, &b.id).await.map_err(internal)?;
    ps.rt.activity.lock().unwrap().by_token.remove(&format!("key:{}", b.id));
    tracing::info!("Panel: clé API révoquée");
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct BanBody {
    ip: String,
    minutes: Option<u64>,
    reason: Option<String>,
}

async fn ip_ban(State(ps): State<PanelState>, Json(b): Json<BanBody>) -> Res {
    let ip: IpAddr = b
        .ip
        .trim()
        .parse()
        .map_err(|_| fail(StatusCode::BAD_REQUEST, "Invalid IP address"))?;
    let ip = crate::runtime::normalize_ip(ip).to_string();
    let now = auth::now();
    let expires_at = b.minutes.filter(|m| *m > 0).map(|m| now + (m as i64) * 60);
    let reason: String = b.reason.unwrap_or_default().trim().chars().take(200).collect();
    let reason = if reason.is_empty() { "Panel".to_string() } else { reason };
    repo::insert_ban(
        &ps.dbs.auth,
        &BanRow { ip: ip.clone(), reason: reason.clone(), created_at: now, expires_at },
    )
    .await
    .map_err(internal)?;
    ps.rt.set_ban(ip.clone(), Ban { reason, created_at: now, expires_at });
    tracing::warn!("Panel: IP bloquée {ip}");
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct IpBody {
    ip: String,
}

async fn ip_unban(State(ps): State<PanelState>, Json(b): Json<IpBody>) -> Res {
    repo::delete_ban(&ps.dbs.auth, &b.ip).await.map_err(internal)?;
    ps.rt.remove_ban(&b.ip);
    tracing::info!("Panel: IP débloquée {}", b.ip);
    ok(json!({ "ok": true }))
}
