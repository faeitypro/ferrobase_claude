//! API GraphQL : MySQL/SQLite, HTTPS, rôles et permissions, panel d'administration local.
//! Configuration via le fichier .env.

mod accounts;
mod apidoc;
mod auth;
mod config;
mod data;
mod db;
mod factory;
mod logging;
mod panel;
mod repo;
mod roles;
mod runtime;
mod schema;
mod server_status;
mod tls;

use anyhow::{Context, Result};
use async_graphql::http::GraphiQLSource;
use async_graphql_axum::{GraphQLRequest, GraphQLResponse};
use axum::{
    extract::{ConnectInfo, Json, Request, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, patch, post, put},
    Router,
};
use axum_server::tls_rustls::RustlsConfig;
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
    DigitallySignedStruct, SignatureScheme,
};
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    limit::RequestBodyLimitLayer,
    set_header::SetResponseHeaderLayer,
    timeout::TimeoutLayer,
};

use config::Config;
use runtime::{Ban, RequestEntry, Runtime};

#[derive(Clone)]
struct AppState {
    schema: schema::AppSchema,
    auth_db: db::Db,
    data_db: db::Db,
    cfg: Arc<Config>,
    rt: Arc<Runtime>,
    limiter: Arc<runtime::RateLimiter>,
    server_status: Arc<server_status::ServerStatus>,
    status_limiter: Arc<runtime::RateLimiter>,
    entities: Arc<Vec<factory::EntityDef>>,
}

/// IP du client. Avec TRUST_PROXY_HEADERS, on lit la DERNIÈRE entrée de X-Forwarded-For :
/// un reverse proxy de confiance y ajoute l'IP réelle, alors que les entrées de gauche
/// peuvent être forgées par le client. Une valeur invalide est ignorée.
fn client_ip(trust_proxy: bool, headers: &HeaderMap, peer: SocketAddr) -> String {
    if trust_proxy {
        if let Some(ip) = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse::<IpAddr>().ok())
        {
            return runtime::normalize_ip(ip).to_string();
        }
    }
    runtime::normalize_ip(peer.ip()).to_string()
}

/// Résume une requête GraphQL pour le panel : type d'opération et champs racine, jamais les arguments.
fn describe(req: &async_graphql::Request) -> String {
    use async_graphql::parser::types::{DocumentOperations, OperationDefinition, OperationType, Selection};
    let doc = match async_graphql::parser::parse_query(&req.query) {
        Ok(d) => d,
        Err(_) => return "requête invalide".into(),
    };
    let mut ops: Vec<&OperationDefinition> = Vec::new();
    match &doc.operations {
        DocumentOperations::Single(op) => ops.push(&op.node),
        DocumentOperations::Multiple(map) => match &req.operation_name {
            Some(n) => {
                if let Some(op) = map.get(n.as_str()) {
                    ops.push(&op.node);
                }
            }
            None => ops.extend(map.values().map(|op| &op.node)),
        },
    }
    let mut parts = Vec::new();
    for op in ops {
        let kind = match op.ty {
            OperationType::Query => "query",
            OperationType::Mutation => "mutation",
            OperationType::Subscription => "subscription",
        };
        let mut fields: Vec<String> = Vec::new();
        for sel in &op.selection_set.node.items {
            if let Selection::Field(f) = &sel.node {
                let name = f.node.name.node.as_str();
                let label = if name.starts_with("__") { "introspection" } else { name };
                if !fields.iter().any(|x| x == label) {
                    fields.push(label.to_string());
                }
            }
        }
        parts.push(format!("{kind} {}", fields.join(", ")));
    }
    let s = parts.join(" + ");
    if s.is_empty() {
        "—".into()
    } else {
        s.chars().take(160).collect()
    }
}

async fn graphql_handler(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    req: GraphQLRequest,
) -> GraphQLResponse {
    let start = Instant::now();
    let ip = client_ip(st.cfg.trust_proxy_headers, &headers, peer);
    let user = auth::authenticate(&st.auth_db, &headers).await;
    let gql_req = req.into_inner();
    let op = describe(&gql_req);
    let (uname, role, kind, session) = match &user {
        Some(u) => (Some(u.username.clone()), Some(u.role.clone()), u.kind(), Some(u.activity_id())),
        None => (None, None, "none", None),
    };
    let resp = st
        .schema
        .execute(gql_req.data(auth::Viewer(user)).data(auth::ClientIp(ip.clone())))
        .await;
    let error = resp.errors.first().map(|e| {
        let code = e
            .extensions
            .as_ref()
            .and_then(|x| x.get("code"))
            .and_then(|v| match v {
                async_graphql::Value::String(s) => Some(s.clone()),
                _ => None,
            });
        code.unwrap_or_else(|| e.message.chars().take(80).collect())
    });
    st.rt.record(
        RequestEntry {
            ts: auth::now(),
            ip,
            user: uname,
            role,
            auth: kind,
            op,
            ok: resp.errors.is_empty(),
            error,
            duration_ms: start.elapsed().as_millis() as u64,
        },
        session,
    );
    resp.into()
}

async fn graphiql_handler(State(st): State<AppState>) -> impl IntoResponse {
    Html(GraphiQLSource::build().endpoint(&st.cfg.graphql_path).finish())
}

/// Route publique : indique la dernière version sortie (valeur LATEST_VERSION du .env).
async fn version_handler(State(st): State<AppState>) -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/json")],
        format!(r#"{{"latest":"{}"}}"#, st.cfg.latest_version),
    )
}

/// Refuse les IP bloquées depuis le panel, puis applique la limite de requêtes par IP (si activée).
async fn guard(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let ip = client_ip(st.cfg.trust_proxy_headers, req.headers(), peer);
    if st.rt.is_banned(&ip) {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    if st.cfg.rate_limit_per_minute > 0 {
        let exempt = ip.parse::<IpAddr>().map_or(false, |a| st.cfg.rate_limit_exempt_ips.contains(&a));
        if !exempt && !st.limiter.allow(&ip) {
            let mut res = (StatusCode::TOO_MANY_REQUESTS, "Too many requests").into_response();
            res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
            return res;
        }
    }
    next.run(req).await
}

/// Journal d'accès : une ligne par requête (méthode, chemin, statut, durée, IP).
async fn access_log(
    State(cfg): State<Arc<Config>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let ip = client_ip(cfg.trust_proxy_headers, req.headers(), peer);
    let start = Instant::now();
    let res = next.run(req).await;
    tracing::info!(
        "{} {} -> {} ({} ms) ip={}",
        method,
        path,
        res.status().as_u16(),
        start.elapsed().as_millis(),
        ip
    );
    res
}

async fn db_ok(db: &db::Db) -> bool {
    matches!(tokio::time::timeout(Duration::from_secs(3), repo::ping(db)).await, Ok(Ok(())))
}

/// Santé réelle : 200 si les bases répondent, 503 sinon.
async fn health(State(st): State<AppState>) -> Response {
    let mut ok = db_ok(&st.auth_db).await;
    if ok && st.cfg.db_data_url != st.cfg.db_auth_url {
        ok = db_ok(&st.data_db).await;
    }
    if ok {
        "ok".into_response()
    } else {
        tracing::error!("/health : base de données injoignable");
        (StatusCode::SERVICE_UNAVAILABLE, "database unavailable").into_response()
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

// ── Routes factory REST ──────────────────────────────────────────────────────

/// GET /<entity> → liste tous les enregistrements de la table factory en JSON.
async fn factory_list_handler(
    State(st): State<AppState>,
    axum::extract::Path(entity_name): axum::extract::Path<String>,
) -> Response {
    // Vérifie que l'entité existe
    if !st.entities.iter().any(|e| e.name == entity_name) {
        return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "entity not found"}))).into_response();
    }
    let table = format!("factory_{entity_name}");
    let rows = factory::fetch_all_rows(&table, &st.data_db).await;
    match rows {
        Ok(list) => (
            [(header::CONTENT_TYPE, "application/json")],
            serde_json::to_string(&list).unwrap_or_else(|_| "[]".into()),
        ).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({"error": e.to_string()})),
        ).into_response(),
    }
}

/// PATCH /<entity>/<id> → met à jour les champs fournis. Nécessite perm write.
async fn factory_update_handler(
    State(st): State<AppState>,
    axum::extract::Path((entity_name, id)): axum::extract::Path<(String, i64)>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Map<String, serde_json::Value>>,
) -> Response {
    let Some(entity) = st.entities.iter().find(|e| e.name == entity_name).cloned() else {
        return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "entity not found"}))).into_response();
    };
    if let Some(perm) = &entity.perms.write {
        match auth::authenticate(&st.auth_db, &headers).await {
            None => return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error": "authentication required"}))).into_response(),
            Some(u) if !u.can(*perm) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error": format!("missing permission: {}", perm.as_str())}))).into_response(),
            _ => {}
        }
    }
    match factory::update_row_rest(&entity, &st.data_db, id, body).await {
        Ok(Some(row)) => ([(header::CONTENT_TYPE, "application/json")], serde_json::to_string(&row).unwrap()).into_response(),
        Ok(None) => (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "not found or no valid fields"}))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": e.to_string()}))).into_response(),
    }
}

/// DELETE /<entity>/<id> → supprime une ligne. Nécessite perm delete.
async fn factory_delete_handler(
    State(st): State<AppState>,
    axum::extract::Path((entity_name, id)): axum::extract::Path<(String, i64)>,
    headers: HeaderMap,
) -> Response {
    let Some(entity) = st.entities.iter().find(|e| e.name == entity_name).cloned() else {
        return (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "entity not found"}))).into_response();
    };
    if let Some(perm) = &entity.perms.delete {
        match auth::authenticate(&st.auth_db, &headers).await {
            None => return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({"error": "authentication required"}))).into_response(),
            Some(u) if !u.can(*perm) => return (StatusCode::FORBIDDEN, Json(serde_json::json!({"error": format!("missing permission: {}", perm.as_str())}))).into_response(),
            _ => {}
        }
    }
    match factory::delete_row_rest(&entity, &st.data_db, id).await {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({"deleted": true, "id": id}))).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(serde_json::json!({"error": "not found"}))).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"error": e.to_string()}))).into_response(),
    }
}

// ── Routes /server et /server-status ────────────────────────────────────────

#[derive(serde::Deserialize)]
struct SetStatusBody {
    status: String,
}

/// PUT /server → met à jour le statut, retourne {"status":"...","changed":true/false}.
async fn server_put_handler(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(body): Json<SetStatusBody>,
) -> Response {
    let ip = client_ip(st.cfg.trust_proxy_headers, &headers, peer);
    if !server_status::VALID_STATUSES.contains(&body.status.as_str()) {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(serde_json::json!({
                "error": "invalid status",
                "valid": server_status::VALID_STATUSES
            })),
        ).into_response();
    }
    let changed = st.server_status.set(&body.status);
    let effective = st.server_status.get();
    tracing::info!("server_status: set={} effective={} changed={} ip={}", body.status, effective, changed, ip);
    (
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({"status": effective, "changed": changed}).to_string(),
    ).into_response()
}

/// GET /server-status → retourne {"status":"..."}, limité à 10 req/min par IP.
async fn server_status_handler(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let ip = client_ip(st.cfg.trust_proxy_headers, &headers, peer);
    if !st.status_limiter.allow(&ip) {
        let mut res = (StatusCode::TOO_MANY_REQUESTS, Json(serde_json::json!({"error": "rate limit: 10 req/min"}))).into_response();
        res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return res;
    }
    let status = st.server_status.get();
    (
        [(header::CONTENT_TYPE, "application/json")],
        serde_json::json!({"status": status}).to_string(),
    ).into_response()
}

/// Client TLS de test local : accepte le certificat du serveur (auto-signé) mais vérifie la signature
/// de la poignée de main. Utilisé uniquement par `--healthcheck`, toujours vers la machine locale.
#[derive(Debug)]
struct LocalNoVerify(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for LocalNoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn local_tls_client() -> Result<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(LocalNoVerify(provider)))
        .with_no_client_auth())
}

/// `graphql-api --healthcheck` : envoie une vraie requête `GET /health` (en HTTPS si TLS est activé)
/// et sort avec le code 0 seulement si l'API répond 200 (bases de données comprises). Utilisé par Docker.
async fn healthcheck(cfg: &Config) -> Result<()> {
    let ip: IpAddr = match cfg.host.parse::<IpAddr>() {
        Ok(ip) if ip.is_unspecified() => {
            if ip.is_ipv6() {
                IpAddr::from([0, 0, 0, 0, 0, 0, 0, 1])
            } else {
                IpAddr::from([127, 0, 0, 1])
            }
        }
        Ok(ip) => ip,
        Err(_) => IpAddr::from([127, 0, 0, 1]),
    };
    let addr = SocketAddr::new(ip, cfg.port);
    let tls = cfg.tls_enabled;
    let probe = async move {
        let tcp = tokio::net::TcpStream::connect(addr).await?;
        let request = b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
        let mut buf = Vec::new();
        if tls {
            let connector = tokio_rustls::TlsConnector::from(Arc::new(local_tls_client()?));
            let mut stream = connector.connect(ServerName::try_from("localhost")?, tcp).await?;
            stream.write_all(request).await?;
            let _ = stream.read_to_end(&mut buf).await;
        } else {
            let mut stream = tcp;
            stream.write_all(request).await?;
            let _ = stream.read_to_end(&mut buf).await;
        }
        Ok::<bool, anyhow::Error>(buf.starts_with(b"HTTP/1.1 200"))
    };
    match tokio::time::timeout(Duration::from_secs(5), probe).await {
        Ok(Ok(true)) => Ok(()),
        _ => std::process::exit(1),
    }
}

/// Crée le compte administrateur initial si nécessaire.
async fn bootstrap_admin(cfg: &Config, auth_db: &db::Db) -> Result<()> {
    if repo::user_by_username(auth_db, &cfg.admin_username).await?.is_some() {
        return Ok(());
    }
    let first_run = !repo::any_user_exists(auth_db).await?;
    if !first_run && cfg.admin_password.is_empty() {
        return Ok(());
    }
    let (password, generated) = if cfg.admin_password.is_empty() {
        (auth::random_password(), true)
    } else {
        (cfg.admin_password.clone(), false)
    };
    let row = repo::UserRow {
        id: uuid::Uuid::new_v4().to_string(),
        username: cfg.admin_username.clone(),
        password_hash: auth::hash_password(password.clone()).await?,
        name: "Administrator".into(),
        email: format!("{}@localhost.local", cfg.admin_username),
        role: roles::ROLE_ADMIN.into(),
        created_at: auth::now(),
    };
    if let Err(e) = repo::insert_user(auth_db, &row).await {
        // Démarrage simultané de deux instances : l'autre vient de créer le compte, ce n'est pas une erreur.
        if repo::user_by_username(auth_db, &cfg.admin_username).await?.is_some() {
            return Ok(());
        }
        return Err(e.into());
    }
    tracing::info!("Compte administrateur '{}' créé", row.username);
    if generated {
        // Affiché sur la sortie standard uniquement (jamais écrit dans les fichiers de logs).
        println!("==============================================================");
        println!(" Compte administrateur API créé : {} / {}", row.username, password);
        println!(" Note ce mot de passe maintenant, il ne sera plus affiché.");
        println!("==============================================================");
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    // --version ne dépend ni du .env ni de la configuration.
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("graphql-api {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    match dotenvy::dotenv() {
        Ok(_) => {}
        Err(e) if e.not_found() => {}
        Err(e) => {
            eprintln!("Fichier .env invalide : {e}");
            std::process::exit(1);
        }
    }
    let cfg = Arc::new(Config::from_env()?);
    if args.iter().any(|a| a == "--healthcheck") {
        return healthcheck(&cfg).await;
    }
    let _log_guard = logging::init(&cfg)?;
    tracing::info!(
        "graphql-api {} démarre (dernière version annoncée : {})",
        env!("CARGO_PKG_VERSION"),
        cfg.latest_version
    );

    let _ = rustls::crypto::ring::default_provider().install_default();

    // Bases de données (une ou deux, MySQL ou SQLite chacune).
    let auth_db = db::Db::connect(&cfg.db_auth_url, cfg.db_max_connections).await?;
    let shared = cfg.db_data_url == cfg.db_auth_url;
    let data_db = if shared {
        auth_db.clone()
    } else {
        db::Db::connect(&cfg.db_data_url, cfg.db_max_connections).await?
    };
    tracing::info!("Base auth : {:?} ({})", auth_db.kind, db::redact(&cfg.db_auth_url));
    tracing::info!("Base data : {:?} ({})", data_db.kind, db::redact(&cfg.db_data_url));
    auth_db.migrate_auth().await.context("Migration de la base auth")?;
    data_db.migrate_data().await.context("Migration de la base data")?;
    factory::run_migrations(&data_db, &data::all())
        .await
        .context("Migration des tables factory")?;

    bootstrap_admin(&cfg, &auth_db).await?;

    // État partagé : activité, IP bloquées, mesures système, anti brute-force, limite de débit.
    let rt = Arc::new(Runtime::new(cfg.request_log_size));
    for b in repo::list_bans(&auth_db).await? {
        rt.set_ban(b.ip, Ban { reason: b.reason, created_at: b.created_at, expires_at: b.expires_at });
    }
    runtime::spawn_sampler(rt.clone());
    let throttle = Arc::new(auth::LoginGuard::new(
        cfg.login_max_attempts,
        cfg.login_max_attempts_per_ip,
        cfg.login_max_attempts_per_account,
        cfg.login_lockout_seconds,
    ));

    // Nettoyage horaire : tokens, blocages d'IP et compteurs de connexion expirés.
    {
        let db = auth_db.clone();
        let rt = rt.clone();
        let throttle = throttle.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3600));
            loop {
                tick.tick().await;
                let now = auth::now();
                match repo::purge_expired_tokens(&db, now).await {
                    Ok(n) if n > 0 => tracing::info!("{n} token(s) expiré(s) supprimé(s)"),
                    Ok(_) => {}
                    Err(e) => tracing::error!("Nettoyage des tokens: {e}"),
                }
                if let Err(e) = repo::purge_expired_bans(&db, now).await {
                    tracing::error!("Nettoyage des blocages d'IP: {e}");
                }
                rt.purge_expired_bans();
                throttle.purge();
            }
        });
    }

    let dbs = schema::Dbs { auth: auth_db.clone(), data: data_db.clone(), shared };
    let dummy_hash = auth::hash_password("dummy-password-for-timing".into()).await?;
    let entities = Arc::new(data::all());
    let schema = schema::build(cfg.clone(), dbs.clone(), throttle, dummy_hash, (*entities).clone());
    // Documentation des routes pour le panel : calculée une fois, depuis le schéma réel.
    let routes_doc = Arc::new(apidoc::build(&cfg, &schema.sdl()));

    let srv_status = server_status::ServerStatus::new();
    server_status::spawn_watchdog(srv_status.clone());

    let state = AppState {
        schema,
        auth_db,
        data_db,
        cfg: cfg.clone(),
        rt: rt.clone(),
        limiter: Arc::new(runtime::RateLimiter::new(cfg.rate_limit_per_minute)),
        server_status: srv_status,
        status_limiter: Arc::new(runtime::RateLimiter::new(10)),
        entities,
    };

    let api_handle = axum_server::Handle::new();
    let panel_handle = axum_server::Handle::new();

    // Panel d'administration : serveur séparé, local uniquement.
    if cfg.panel_enabled {
        let (password, generated) = if cfg.panel_password.is_empty() {
            (auth::random_password(), true)
        } else {
            (cfg.panel_password.clone(), false)
        };
        let ip: IpAddr = cfg.panel_host.parse().context("PANEL_HOST invalide")?;
        let addr = SocketAddr::new(ip, cfg.panel_port);
        std::net::TcpListener::bind(addr)
            .with_context(|| format!("Le port du panel {addr} est indisponible (change PANEL_PORT)"))?;
        let router = panel::build(cfg.clone(), dbs, rt.clone(), &password, routes_doc);
        let (c, h) = (cfg.clone(), panel_handle.clone());
        tokio::spawn(async move {
            if let Err(e) = panel::serve(c, router, h).await {
                tracing::error!("Panel arrêté : {e}");
            }
        });
        tracing::info!("Panel d'administration : http://{addr} (local uniquement)");
        if generated {
            println!("==============================================================");
            println!(" Panel d'administration : http://{addr}");
            println!(" Identifiant : {} / mot de passe : {}", cfg.panel_username, password);
            println!(" (mot de passe généré, valable jusqu'à l'arrêt : définis PANEL_PASSWORD");
            println!("  dans le .env pour le fixer)");
            println!("==============================================================");
        }
    }

    let mut gql_route = post(graphql_handler);
    if cfg.enable_graphiql {
        gql_route = gql_route.get(graphiql_handler);
    }
    // Routes factory REST : GET /<entity> pour chaque entité enregistrée.
    let mut app = Router::new()
        .route(&cfg.graphql_path, gql_route)
        .route(&cfg.version_path, get(version_handler))
        .route("/health", get(health))
        .route("/server", put(server_put_handler))
        .route("/server-status", get(server_status_handler))
        .route("/{entity}", get(factory_list_handler))
        .route("/{entity}/{id}", patch(factory_update_handler).delete(factory_delete_handler))
        .with_state(state.clone())
        .layer(RequestBodyLimitLayer::new(cfg.max_body_bytes))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(cfg.request_timeout_seconds),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            HeaderName::from_static("x-content-type-options"),
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ));
    if cfg.tls_enabled && cfg.hsts_max_age_seconds > 0 {
        app = app.layer(SetResponseHeaderLayer::if_not_present(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_str(&format!("max-age={}", cfg.hsts_max_age_seconds))?,
        ));
    }
    if !cfg.cors_origins.is_empty() {
        let origin = if cfg.cors_origins.iter().any(|o| o == "*") {
            AllowOrigin::any()
        } else {
            let list: Vec<HeaderValue> = cfg
                .cors_origins
                .iter()
                .filter_map(|o| HeaderValue::from_str(o).ok())
                .collect();
            AllowOrigin::list(list)
        };
        app = app.layer(
            CorsLayer::new()
                .allow_origin(origin)
                .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
                .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]),
        );
    }
    let app = app
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .layer(middleware::from_fn_with_state(cfg.clone(), access_log));

    let ip: IpAddr = cfg
        .host
        .parse()
        .with_context(|| format!("HOST invalide: {:?} (attendu: adresse IP, ex. 0.0.0.0)", cfg.host))?;
    let addr = SocketAddr::new(ip, cfg.port);

    // Arrêt propre : Ctrl+C, SIGTERM ou bouton du panel.
    {
        let (a, p, rt) = (api_handle.clone(), panel_handle.clone(), rt.clone());
        tokio::spawn(async move {
            tokio::select! {
                _ = shutdown_signal() => {},
                _ = rt.shutdown.notified() => {},
            }
            tracing::info!("Arrêt demandé, fermeture en cours...");
            a.graceful_shutdown(Some(Duration::from_secs(10)));
            p.graceful_shutdown(Some(Duration::from_secs(2)));
        });
    }

    let make_svc = app.into_make_service_with_connect_info::<SocketAddr>();
    if cfg.tls_enabled {
        tls::ensure_certificate(&cfg)?;
        let rustls_cfg = RustlsConfig::from_pem_file(&cfg.tls_cert_path, &cfg.tls_key_path)
            .await
            .context("Lecture du certificat TLS impossible")?;
        tracing::info!("Écoute en HTTPS sur https://{addr}{}", cfg.graphql_path);
        axum_server::bind_rustls(addr, rustls_cfg).handle(api_handle).serve(make_svc).await?;
    } else {
        tracing::warn!("TLS désactivé : les mots de passe et tokens circulent en clair. Réservé aux tests ou à un reverse proxy HTTPS.");
        tracing::info!("Écoute en HTTP sur http://{addr}{}", cfg.graphql_path);
        axum_server::bind(addr).handle(api_handle).serve(make_svc).await?;
    }
    tracing::info!("Serveur arrêté");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(xff: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        if let Some(v) = xff {
            h.insert("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    }

    fn peer(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn client_ip_ignores_forwarded_header_when_not_trusted() {
        assert_eq!(client_ip(false, &headers(Some("9.9.9.9")), peer("10.0.0.1:1234")), "10.0.0.1");
    }

    #[test]
    fn client_ip_uses_last_forwarded_entry_when_trusted() {
        // 6.6.6.6 est forgé par le client ; 1.2.3.4 est ajouté par le proxy de confiance.
        assert_eq!(client_ip(true, &headers(Some("6.6.6.6, 1.2.3.4")), peer("10.0.0.1:1")), "1.2.3.4");
    }

    #[test]
    fn client_ip_falls_back_on_garbage_header() {
        assert_eq!(client_ip(true, &headers(Some("pas une ip")), peer("10.0.0.1:1")), "10.0.0.1");
        assert_eq!(client_ip(true, &headers(None), peer("10.0.0.1:1")), "10.0.0.1");
    }

    #[test]
    fn client_ip_normalizes_ipv4_mapped_peer() {
        assert_eq!(client_ip(false, &headers(None), peer("[::ffff:1.2.3.4]:80")), "1.2.3.4");
    }

    #[test]
    fn describe_lists_root_fields_only() {
        let r = async_graphql::Request::new("{ me { id } posts { title } }");
        assert_eq!(describe(&r), "query me, posts");
    }

    #[test]
    fn describe_never_exposes_arguments() {
        let r = async_graphql::Request::new(r#"mutation { login(username: "bob", password: "SECRET-123") { token } }"#);
        let d = describe(&r);
        assert_eq!(d, "mutation login");
        assert!(!d.contains("SECRET"));
    }

    #[test]
    fn describe_labels_introspection_and_handles_named_operations() {
        assert_eq!(describe(&async_graphql::Request::new("{ __schema { types { name } } }")), "query introspection");
        let r = async_graphql::Request::new("query A { me { id } } query B { posts { id } }").operation_name("B");
        assert_eq!(describe(&r), "query posts");
    }

    #[test]
    fn describe_handles_invalid_queries() {
        assert_eq!(describe(&async_graphql::Request::new("{ nope")), "requête invalide");
    }
}
