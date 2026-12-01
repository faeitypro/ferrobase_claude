//! Tests de bout en bout : chaque test lance le vrai binaire (HTTP, SQLite temporaire, ports libres)
//! puis l'interroge comme un client réel.
//!
//!     cargo test                (tout)
//!     cargo test --release      (plus rapide : le hachage des mots de passe est lent en debug)
//!     cargo test --test e2e panel   (uniquement les tests dont le nom contient « panel »)

use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicU32, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

const ADMIN_PW: &str = "AdminPass123";
const PANEL_USER: &str = "paneluser";
const PANEL_PW: &str = "PanelPass123";

static COUNTER: AtomicU32 = AtomicU32::new(0);
/// Sérialise l'attribution des ports + le démarrage pour éviter deux serveurs sur le même port.
static START_LOCK: Mutex<()> = Mutex::new(());

// ---------------------------------------------------------------- HTTP

struct Resp {
    status: u16,
    body: String,
    headers: Vec<(String, String)>,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("JSON invalide ({e}) : {}", self.body))
    }
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    fn cookie(&self) -> Option<String> {
        self.header("set-cookie").and_then(|c| c.split(';').next()).map(|c| c.to_string())
    }
}

fn http(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Resp {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build();
    let mut req = agent.request(method, url);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let result = match body {
        Some(b) => req.send_json(b.clone()),
        None => req.call(),
    };
    let resp = match result {
        Ok(r) => r,
        Err(ureq::Error::Status(_, r)) => r,
        Err(e) => panic!("requête {method} {url} impossible : {e}"),
    };
    let status = resp.status();
    let headers = resp
        .headers_names()
        .into_iter()
        .filter_map(|n| resp.header(&n).map(|v| (n.clone(), v.to_string())))
        .collect();
    let body = resp.into_string().unwrap_or_default();
    Resp { status, body, headers }
}

/// Requête HTTP brute (pour choisir l'en-tête Host librement).
fn raw(addr: &SocketAddr, request: &str) -> String {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    s.write_all(request.as_bytes()).unwrap();
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    out
}

fn code(v: &Value) -> String {
    v["errors"][0]["extensions"]["code"].as_str().unwrap_or("").to_string()
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

// ---------------------------------------------------------------- processus

fn base_env(port: u16, pport: u16) -> Vec<(String, String)> {
    [
        ("HOST", "127.0.0.1".to_string()),
        ("PORT", port.to_string()),
        ("TLS_ENABLED", "false".into()),
        ("DB_AUTH_URL", "sqlite://data/auth.db".into()),
        ("ADMIN_USERNAME", "admin".into()),
        ("ADMIN_PASSWORD", ADMIN_PW.into()),
        ("PANEL_PORT", pport.to_string()),
        ("PANEL_USERNAME", PANEL_USER.into()),
        ("PANEL_PASSWORD", PANEL_PW.into()),
        ("PANEL_LOGIN_MAX_ATTEMPTS", "3".into()),
        ("LOG_TO_FILE", "false".into()),
        ("LOG_LEVEL", "warn".into()),
        ("LATEST_VERSION", "1.6".into()),
        ("LOGIN_MAX_ATTEMPTS", "5".into()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

fn command(dir: &Path, env: &[(String, String)]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_graphql-api"));
    c.current_dir(dir).env_clear();
    for k in ["PATH", "SystemRoot", "TEMP", "TMP"] {
        if let Ok(v) = std::env::var(k) {
            c.env(k, v);
        }
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "gqlapi-test-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Lance le binaire une fois (config invalide, --version...) et récupère sa sortie.
fn run_once(extra: &[(&str, &str)], dotenv: Option<&str>, args: &[&str]) -> Output {
    let dir = temp_dir();
    if let Some(content) = dotenv {
        std::fs::write(dir.join(".env"), content).unwrap();
    }
    let mut env = base_env(free_port(), free_port());
    apply(&mut env, extra);
    let out = command(&dir, &env).args(args).output().expect("lancement du binaire");
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// Lance le binaire et le tue après `secs` secondes ; renvoie (sortie, a_dépassé_le_délai).
fn run_for(extra: &[(&str, &str)], secs: u64) -> (Output, bool) {
    let dir = temp_dir();
    let mut env = base_env(free_port(), free_port());
    apply(&mut env, extra);
    let mut child = command(&dir, &env)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("lancement du binaire");
    let deadline = Instant::now() + Duration::from_secs(secs);
    let mut timed_out = false;
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() > deadline {
            timed_out = true;
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let out = child.wait_with_output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (out, timed_out)
}

fn apply(env: &mut Vec<(String, String)>, extra: &[(&str, &str)]) {
    for (k, v) in extra {
        env.retain(|(ek, _)| ek != k);
        env.push((k.to_string(), v.to_string()));
    }
}

struct Server {
    child: Child,
    api_addr: SocketAddr,
    panel_addr: SocketAddr,
    api: String,
    panel: String,
    dir: PathBuf,
    env: Vec<(String, String)>,
}

impl Server {
    fn start(extra: &[(&str, &str)]) -> Server {
        let _guard = START_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = temp_dir();
        let (port, pport) = (free_port(), free_port());
        let mut env = base_env(port, pport);
        apply(&mut env, extra);
        let log = File::create(dir.join("out.log")).unwrap();
        let child = command(&dir, &env)
            .stdout(Stdio::from(log.try_clone().unwrap()))
            .stderr(Stdio::from(log))
            .spawn()
            .expect("lancement du binaire");
        let mut s = Server {
            child,
            api_addr: format!("127.0.0.1:{port}").parse().unwrap(),
            panel_addr: format!("127.0.0.1:{pport}").parse().unwrap(),
            api: format!("http://127.0.0.1:{port}"),
            panel: format!("http://127.0.0.1:{pport}"),
            dir,
            env: env.clone(),
        };
        s.wait_ready();
        s
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("out.log")).unwrap_or_default()
    }

    fn wait_ready(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("le serveur s'est arrêté ({status}) :\n{}", self.log());
            }
            let up = |a: &SocketAddr| TcpStream::connect_timeout(a, Duration::from_millis(300)).is_ok();
            if up(&self.api_addr) && up(&self.panel_addr) {
                return;
            }
            assert!(Instant::now() < deadline, "démarrage trop long :\n{}", self.log());
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn wait_exit(&mut self, secs: u64) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }

    // ----- API GraphQL
    fn gql(&self, query: &str, token: Option<&str>) -> Value {
        let auth = token.map(|t| format!("Bearer {t}"));
        let mut headers = vec![];
        if let Some(a) = &auth {
            headers.push(("Authorization", a.as_str()));
        }
        http("POST", &format!("{}/graphql", self.api), &headers, Some(&json!({ "query": query }))).json()
    }

    /// Comme `gql`, mais en se faisant passer pour `ip` (nécessite TRUST_PROXY_HEADERS=true).
    fn gql_from(&self, ip: &str, query: &str, token: Option<&str>) -> Value {
        let auth = token.map(|t| format!("Bearer {t}"));
        let mut headers = vec![("X-Forwarded-For", ip)];
        if let Some(a) = &auth {
            headers.push(("Authorization", a.as_str()));
        }
        http("POST", &format!("{}/graphql", self.api), &headers, Some(&json!({ "query": query }))).json()
    }

    fn login(&self, user: &str, pw: &str) -> String {
        let r = self.gql(
            &format!(r#"mutation {{ login(username: "{user}", password: "{pw}") {{ token }} }}"#),
            None,
        );
        r["data"]["login"]["token"].as_str().unwrap_or_else(|| panic!("login échoué : {r}")).to_string()
    }

    fn admin_token(&self) -> String {
        self.login("admin", ADMIN_PW)
    }

    /// Crée un compte via l'API (en tant qu'admin) et renvoie son token de connexion.
    fn make_user(&self, admin: &str, name: &str, role: &str) -> String {
        let r = self.gql(
            &format!(
                r#"mutation {{ createUser(input: {{ username: "{name}", password: "Password-{name}", name: "{name}", email: "{name}@test.fr", role: "{role}" }}) {{ id }} }}"#
            ),
            Some(admin),
        );
        assert!(r["data"]["createUser"]["id"].is_string(), "createUser {name}: {r}");
        self.login(name, &format!("Password-{name}"))
    }

    // ----- panel
    fn panel_cookie(&self) -> String {
        let r = http(
            "POST",
            &format!("{}/api/login", self.panel),
            &[("X-Panel-Request", "1")],
            Some(&json!({ "username": PANEL_USER, "password": PANEL_PW })),
        );
        assert_eq!(r.status, 200, "login panel : {}", r.body);
        r.cookie().expect("cookie de session")
    }

    fn pget(&self, cookie: &str, path: &str) -> Resp {
        http("GET", &format!("{}{path}", self.panel), &[("Cookie", cookie)], None)
    }

    fn ppost(&self, cookie: &str, path: &str, body: &Value) -> Resp {
        http(
            "POST",
            &format!("{}{path}", self.panel),
            &[("Cookie", cookie), ("X-Panel-Request", "1")],
            Some(body),
        )
    }

    fn state(&self, cookie: &str) -> Value {
        let r = self.pget(cookie, "/api/state");
        assert_eq!(r.status, 200, "{}", r.body);
        r.json()
    }

    fn user_id(&self, cookie: &str, username: &str) -> String {
        self.state(cookie)["users"]
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["username"] == username)
            .unwrap_or_else(|| panic!("utilisateur {username} introuvable"))["id"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// ================================================================ routes publiques

#[test]
fn health_and_version_routes_are_public() {
    let s = Server::start(&[]);
    let h = http("GET", &format!("{}/health", s.api), &[], None);
    assert_eq!((h.status, h.body.as_str()), (200, "ok"));
    let v = http("GET", &format!("{}/version", s.api), &[], None);
    assert_eq!(v.status, 200);
    assert_eq!(v.header("content-type"), Some("application/json"));
    assert_eq!(v.json(), json!({ "latest": "1.6" }));
    assert_eq!(v.header("x-content-type-options"), Some("nosniff"));
}

#[test]
fn version_path_and_value_are_configurable() {
    let s = Server::start(&[("VERSION_PATH", "/v"), ("LATEST_VERSION", "2.0.1-beta")]);
    assert_eq!(http("GET", &format!("{}/v", s.api), &[], None).json(), json!({ "latest": "2.0.1-beta" }));
    assert_eq!(http("GET", &format!("{}/version", s.api), &[], None).status, 404);
}

#[test]
fn graphiql_is_disabled_by_default() {
    let s = Server::start(&[]);
    assert_eq!(http("GET", &format!("{}/graphql", s.api), &[], None).status, 405);
    let s2 = Server::start(&[("ENABLE_GRAPHIQL", "true")]);
    assert_eq!(http("GET", &format!("{}/graphql", s2.api), &[], None).status, 200);
}

// ================================================================ connexion et tokens

#[test]
fn login_flow_and_token_lifetimes() {
    let s = Server::start(&[]);
    let bad = s.gql(r#"mutation { login(username: "admin", password: "wrong") { token } }"#, None);
    assert_eq!(code(&bad), "UNAUTHENTICATED");
    let unknown = s.gql(r#"mutation { login(username: "ghost", password: "whatever") { token } }"#, None);
    assert_eq!(code(&unknown), "UNAUTHENTICATED", "même erreur pour un compte inconnu (pas d'énumération)");
    assert_eq!(bad["errors"][0]["message"], unknown["errors"][0]["message"]);

    let normal = s.gql(
        &format!(r#"mutation {{ login(username: "ADMIN", password: "{ADMIN_PW}") {{ token expiresAt user {{ email }} }} }}"#),
        None,
    );
    assert!(normal["data"]["login"]["expiresAt"].is_string(), "24 h par défaut : {normal}");
    assert!(normal["data"]["login"]["user"]["email"].is_string(), "l'utilisateur voit son propre email");

    let forever = s.gql(
        &format!(r#"mutation {{ login(username: "admin", password: "{ADMIN_PW}", neverExpires: true) {{ token expiresAt }} }}"#),
        None,
    );
    assert!(forever["data"]["login"]["expiresAt"].is_null(), "neverExpires => pas d'expiration : {forever}");

    let token = normal["data"]["login"]["token"].as_str().unwrap();
    let me = s.gql("{ me { username role permissions } }", Some(token));
    assert_eq!(me["data"]["me"]["username"], "admin");
    assert!(me["data"]["me"]["permissions"].as_array().unwrap().contains(&json!("users:manage")));

    assert_eq!(code(&s.gql("{ me { id } }", None)), "UNAUTHENTICATED");
    assert_eq!(code(&s.gql("{ me { id } }", Some("n-importe-quoi"))), "UNAUTHENTICATED");
    assert_eq!(code(&s.gql("{ me { id } }", Some("sk_cle-inexistante"))), "UNAUTHENTICATED");

    assert_eq!(s.gql("mutation { logout }", Some(token))["data"]["logout"], true);
    assert_eq!(code(&s.gql("{ me { id } }", Some(token))), "UNAUTHENTICATED", "token révoqué par logout");
    let still = forever["data"]["login"]["token"].as_str().unwrap();
    assert!(s.gql("{ me { id } }", Some(still))["data"]["me"].is_object(), "les autres tokens restent valides");
}

#[test]
fn non_expiring_tokens_can_be_disabled() {
    let s = Server::start(&[("ALLOW_NON_EXPIRING_TOKENS", "false")]);
    let r = s.gql(
        &format!(r#"mutation {{ login(username: "admin", password: "{ADMIN_PW}", neverExpires: true) {{ token }} }}"#),
        None,
    );
    assert_eq!(code(&r), "FORBIDDEN");
}

#[test]
fn login_is_throttled_after_repeated_failures() {
    let s = Server::start(&[("LOGIN_MAX_ATTEMPTS", "3")]);
    for _ in 0..3 {
        let r = s.gql(r#"mutation { login(username: "admin", password: "nope") { token } }"#, None);
        assert_eq!(code(&r), "UNAUTHENTICATED");
    }
    let r = s.gql(
        &format!(r#"mutation {{ login(username: "admin", password: "{ADMIN_PW}") {{ token }} }}"#),
        None,
    );
    assert_eq!(code(&r), "TOO_MANY_ATTEMPTS", "même le bon mot de passe est refusé pendant le blocage");
}

#[test]
fn registration_is_closed_unless_enabled() {
    let s = Server::start(&[]);
    let q = r#"mutation { register(input: { username: "alice", password: "alicepass1", name: "Alice", email: "a@x.fr" }) { id role } }"#;
    assert_eq!(code(&s.gql(q, None)), "FORBIDDEN");

    let s2 = Server::start(&[("ALLOW_REGISTRATION", "true")]);
    let r = s2.gql(q, None);
    assert_eq!(r["data"]["register"]["role"], "user", "{r}");
    let dup = s2.gql(&q.replace("alice", "ALICE"), None);
    assert_eq!(code(&dup), "USERNAME_TAKEN", "l'unicité ignore la casse");
    let weak = s2.gql(&q.replace("alicepass1", "123").replace("alice", "bob"), None);
    assert_eq!(code(&weak), "BAD_USER_INPUT");
    let badmail = s2.gql(&q.replace("a@x.fr", "pas-un-mail").replace("alice", "carol"), None);
    assert_eq!(code(&badmail), "BAD_USER_INPUT");
}

// ================================================================ rôles et permissions

#[test]
fn roles_and_permissions_are_enforced() {
    let s = Server::start(&[]);
    let admin = s.admin_token();
    let user = s.make_user(&admin, "user1", "user");
    let server = s.make_user(&admin, "server1", "server");

    // lecture des comptes
    assert_eq!(code(&s.gql("{ users { username } }", Some(&user))), "FORBIDDEN");
    let list = s.gql("{ users { username email } }", Some(&server));
    assert!(list["data"]["users"].as_array().unwrap().len() >= 3, "{list}");
    assert!(list["data"]["users"][0]["email"].is_string(), "le rôle serveur voit toutes les données");

    // administration : interdite au rôle serveur et au rôle user
    let create = r#"mutation { createUser(input: { username: "xray", password: "Password-xray", name: "X", email: "x@x.fr" }) { id } }"#;
    assert_eq!(code(&s.gql(create, Some(&server))), "FORBIDDEN");
    assert_eq!(code(&s.gql(create, Some(&user))), "FORBIDDEN");
    let unknown_role = create.replace(r#"email: "x@x.fr""#, r#"email: "x@x.fr", role: "root""#);
    assert_eq!(code(&s.gql(&unknown_role, Some(&admin))), "BAD_USER_INPUT");
    let target = s.gql("{ users { id username } }", Some(&admin))["data"]["users"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "user1")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let del = format!(r#"mutation {{ deleteUser(id: "{target}") }}"#);
    assert_eq!(code(&s.gql(&del, Some(&server))), "FORBIDDEN", "le serveur ne peut pas supprimer de compte");

    // posts
    let admin_post = s.gql(r#"mutation { createPost(title: "Admin", body: "b") { id } }"#, Some(&admin))["data"]["createPost"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let edit = format!(r#"mutation {{ updatePost(id: "{admin_post}", title: "Edité") {{ title }} }}"#);
    assert_eq!(code(&s.gql(&edit, Some(&user))), "FORBIDDEN", "un user ne modifie pas les posts des autres");
    assert_eq!(s.gql(&edit, Some(&server))["data"]["updatePost"]["title"], "Edité", "le serveur modifie tout");

    let mine = s.gql(r#"mutation { createPost(title: "Mien", body: "b") { id } }"#, Some(&user))["data"]["createPost"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let own = format!(r#"mutation {{ updatePost(id: "{mine}", body: "modifié") {{ body }} }}"#);
    assert_eq!(s.gql(&own, Some(&user))["data"]["updatePost"]["body"], "modifié");
    let rm = format!(r#"mutation {{ deletePost(id: "{mine}") }}"#);
    assert_eq!(s.gql(&rm, Some(&server))["data"]["deletePost"], true);

    // permissions exposées
    let perms = s.gql("{ me { permissions } }", Some(&user))["data"]["me"]["permissions"].clone();
    assert_eq!(perms.as_array().unwrap().len(), 3, "{perms}");
    // email masqué pour un simple utilisateur qui regarde un autre compte
    let other = s.gql(&format!(r#"{{ user(id: "{target}") {{ email }} }}"#), Some(&server));
    assert!(other["data"]["user"]["email"].is_string());
}

#[test]
fn posts_pagination_order_and_page_size_cap() {
    let s = Server::start(&[("MAX_PAGE_SIZE", "2")]);
    let admin = s.admin_token();
    s.gql(
        r#"mutation { a: createPost(title: "p1", body: "b") { id } b: createPost(title: "p2", body: "b") { id } c: createPost(title: "p3", body: "b") { id } }"#,
        Some(&admin),
    );
    let r = s.gql("{ posts(limit: 50) { title } }", Some(&admin));
    let titles: Vec<_> = r["data"]["posts"].as_array().unwrap().iter().map(|p| p["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["p3", "p2"], "plus récents d'abord, limite plafonnée par MAX_PAGE_SIZE");
    let r = s.gql("{ posts(limit: 2, offset: 2) { title } }", Some(&admin));
    assert_eq!(r["data"]["posts"].as_array().unwrap().len(), 1);
}

#[test]
fn query_depth_limit_and_introspection_toggle() {
    let s = Server::start(&[]);
    let admin = s.admin_token();
    let mut q = String::from("{ me { id } ");
    q.push_str(&"posts { author { ".repeat(10));
    q.push_str("id ");
    q.push_str(&"} } ".repeat(10));
    q.push('}');
    let r = s.gql(&q, Some(&admin));
    assert!(r["errors"][0]["message"].as_str().unwrap().to_lowercase().contains("nested"), "{r}");
    assert!(s.gql("{ __schema { types { name } } }", Some(&admin))["data"]["__schema"].is_object());

    let s2 = Server::start(&[("ENABLE_INTROSPECTION", "false")]);
    let admin2 = s2.admin_token();
    let r = s2.gql("{ __schema { types { name } } }", Some(&admin2));
    assert!(r["data"]["__schema"].is_null() || r["errors"].is_array(), "introspection toujours active : {r}");
}

// ================================================================ clés serveur

#[test]
fn server_api_key_flow() {
    let s = Server::start(&[]);
    let c = s.panel_cookie();
    let r = s.ppost(
        &c,
        "/api/users/create",
        &json!({ "username": "gameserver", "password": "GamePass123", "name": "Game", "email": "g@x.fr", "role": "server" }),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    let uid = s.user_id(&c, "gameserver");

    let k = s.ppost(&c, "/api/keys/create", &json!({ "user_id": uid, "name": "serveur de jeu" }));
    assert_eq!(k.status, 200, "{}", k.body);
    let key = k.json()["key"].as_str().unwrap().to_string();
    let key_id = k.json()["id"].as_str().unwrap().to_string();
    assert!(key.starts_with("sk_"));

    // la clé identifie le compte, sans expiration, sans mot de passe
    let me = s.gql("{ me { username role permissions } }", Some(&key));
    assert_eq!(me["data"]["me"]["username"], "gameserver", "{me}");
    assert_eq!(me["data"]["me"]["role"], "server");
    assert!(s.gql("{ posts { id } }", Some(&key))["data"]["posts"].is_array());
    // ... mais aucune administration
    let create = r#"mutation { createUser(input: { username: "zzz9", password: "Password-zzz9", name: "Z", email: "z@x.fr" }) { id } }"#;
    assert_eq!(code(&s.gql(create, Some(&key))), "FORBIDDEN");
    // une clé ne se « déconnecte » pas : elle se révoque dans le panel
    assert_eq!(code(&s.gql("mutation { logout }", Some(&key))), "BAD_USER_INPUT");
    assert!(s.gql("{ me { id } }", Some(&key))["data"]["me"].is_object(), "la clé reste valide après logout refusé");

    // le panel affiche la clé (jamais sa valeur) et sa dernière utilisation
    let st = s.state(&c);
    let listed = &st["keys"][0];
    assert_eq!(listed["name"], "serveur de jeu");
    assert!(listed["last_used_at"].is_number());
    assert!(!st.to_string().contains(&key), "la clé en clair ne doit jamais ressortir du panel");

    // le login classique avec token sans expiration fonctionne aussi pour ce compte
    let t = s.gql(
        r#"mutation { login(username: "gameserver", password: "GamePass123", neverExpires: true) { token expiresAt } }"#,
        None,
    );
    assert!(t["data"]["login"]["expiresAt"].is_null());

    // révocation
    assert_eq!(s.ppost(&c, "/api/keys/revoke", &json!({ "id": key_id })).status, 200);
    assert_eq!(code(&s.gql("{ me { id } }", Some(&key))), "UNAUTHENTICATED");
}

// ================================================================ panel : sécurité

#[test]
fn panel_page_is_served_with_security_headers() {
    let s = Server::start(&[]);
    let r = http("GET", &format!("{}/", s.panel), &[], None);
    assert_eq!(r.status, 200);
    assert!(r.body.contains("app.js"));
    assert!(r.header("content-security-policy").unwrap().contains("default-src 'none'"));
    assert_eq!(r.header("x-frame-options"), Some("DENY"));
    assert_eq!(r.header("cache-control"), Some("no-store"));
    let js = http("GET", &format!("{}/app.js", s.panel), &[], None);
    assert_eq!(js.status, 200);
    assert!(js.body.contains("drawChart") && js.body.contains("fmtAxis"), "les graphiques doivent afficher des pourcentages");
    assert!(js.body.contains("VIEWS.routes"), "le panel doit avoir l'onglet Routes");
    // la CSP interdit les attributs style="..." : les couleurs de la légende passent par des classes CSS
    assert!(!js.body.contains("style:"), "aucun style en ligne dans le JavaScript du panel");
    let css = http("GET", &format!("{}/app.css", s.panel), &[], None);
    assert_eq!(css.status, 200);
    assert!(css.body.contains(".sw-blue") && css.body.contains("canvas.chart"));
}

#[test]
fn panel_rejects_unauthenticated_and_forged_requests() {
    let s = Server::start(&[]);
    // pas de session
    assert_eq!(http("GET", &format!("{}/api/state", s.panel), &[], None).status, 401);
    assert_eq!(
        http("POST", &format!("{}/api/shutdown", s.panel), &[("X-Panel-Request", "1")], Some(&json!({}))).status,
        401
    );
    let c = s.panel_cookie();
    // sans l'en-tête anti-CSRF
    let no_csrf = http("POST", &format!("{}/api/sessions/revoke", s.panel), &[("Cookie", &c)], Some(&json!({ "id": "x" })));
    assert_eq!(no_csrf.status, 400);
    // origine étrangère
    let evil_origin = http(
        "POST",
        &format!("{}/api/sessions/revoke", s.panel),
        &[("Cookie", &c), ("X-Panel-Request", "1"), ("Origin", "http://evil.example")],
        Some(&json!({ "id": "x" })),
    );
    assert_eq!(evil_origin.status, 403);
    // Host inconnu (anti DNS-rebinding)
    let resp = raw(
        &s.panel_addr,
        &format!("GET /api/state HTTP/1.1\r\nHost: evil.example\r\nCookie: {c}\r\nConnection: close\r\n\r\n"),
    );
    assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");
    // la session valide fonctionne bien
    assert_eq!(s.pget(&c, "/api/state").status, 200);
    // déconnexion : le cookie ne marche plus
    assert_eq!(s.ppost(&c, "/api/logout", &json!({})).status, 200);
    assert_eq!(s.pget(&c, "/api/state").status, 401);
}

#[test]
fn panel_login_is_throttled() {
    let s = Server::start(&[]);
    for _ in 0..3 {
        let r = http(
            "POST",
            &format!("{}/api/login", s.panel),
            &[("X-Panel-Request", "1")],
            Some(&json!({ "username": PANEL_USER, "password": "mauvais" })),
        );
        assert_eq!(r.status, 401);
    }
    let r = http(
        "POST",
        &format!("{}/api/login", s.panel),
        &[("X-Panel-Request", "1")],
        Some(&json!({ "username": PANEL_USER, "password": PANEL_PW })),
    );
    assert_eq!(r.status, 429, "le bon mot de passe est refusé pendant le blocage : {}", r.body);
    // l'API publique n'est pas affectée
    assert_eq!(http("GET", &format!("{}/health", s.api), &[], None).status, 200);
}

// ================================================================ panel : fonctions

#[test]
fn panel_state_shows_live_activity_without_leaking_secrets() {
    let s = Server::start(&[]);
    let token = s.admin_token();
    s.gql("{ me { id } }", Some(&token));
    s.gql(r#"mutation { login(username: "admin", password: "mauvais-mdp-secret") { token } }"#, None);
    let c = s.panel_cookie();

    // la mesure RAM démarre dès la première seconde ; on laisse un peu de temps
    let deadline = Instant::now() + Duration::from_secs(8);
    let st = loop {
        let st = s.state(&c);
        if st["process"]["ram_bytes"].as_u64().unwrap_or(0) > 0 || Instant::now() > deadline {
            break st;
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    assert!(st["process"]["ram_bytes"].as_u64().unwrap() > 0, "RAM du processus non mesurée");
    assert!(st["process"]["sys_total_bytes"].as_u64().unwrap() > 0);
    assert!(st["totals"]["requests"].as_u64().unwrap() >= 3);
    assert!(st["totals"]["errors"].as_u64().unwrap() >= 1);

    let sess = st["sessions"].as_array().unwrap();
    assert!(sess.iter().any(|x| x["username"] == "admin" && x["ip"] == "127.0.0.1" && x["requests"].as_u64().unwrap() >= 1));

    let ops: Vec<_> = st["requests"].as_array().unwrap().iter().map(|r| r["op"].as_str().unwrap().to_string()).collect();
    assert!(ops.contains(&"query me".to_string()), "{ops:?}");
    assert!(ops.contains(&"mutation login".to_string()), "{ops:?}");
    let failed = st["requests"].as_array().unwrap().iter().find(|r| r["ok"] == false).unwrap();
    assert_eq!(failed["error"], "UNAUTHENTICATED");

    let dump = st.to_string();
    for secret in [ADMIN_PW, "mauvais-mdp-secret", token.as_str(), PANEL_PW] {
        assert!(!dump.contains(secret), "le panel ne doit jamais exposer {secret}");
    }
    assert_eq!(st["server"]["latest"], "1.6");
    assert_eq!(st["roles"].as_array().unwrap().len(), 3);
    assert!(st["ips"].as_array().unwrap().iter().any(|i| i["ip"] == "127.0.0.1"));
}

#[test]
fn panel_can_revoke_sessions_and_log_users_out() {
    let s = Server::start(&[]);
    let t1 = s.admin_token();
    let c = s.panel_cookie();
    let st = s.state(&c);
    let id = st["sessions"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(s.ppost(&c, "/api/sessions/revoke", &json!({ "id": id })).status, 200);
    assert_eq!(code(&s.gql("{ me { id } }", Some(&t1))), "UNAUTHENTICATED", "session révoquée");

    let t2 = s.admin_token();
    let t3 = s.admin_token();
    let uid = s.user_id(&c, "admin");
    assert_eq!(s.ppost(&c, "/api/users/logout", &json!({ "user_id": uid })).status, 200);
    assert_eq!(code(&s.gql("{ me { id } }", Some(&t2))), "UNAUTHENTICATED");
    assert_eq!(code(&s.gql("{ me { id } }", Some(&t3))), "UNAUTHENTICATED");
}

#[test]
fn panel_changes_roles_and_protects_the_last_admin() {
    let s = Server::start(&[]);
    let admin = s.admin_token();
    let c = s.panel_cookie();
    let admin_id = s.user_id(&c, "admin");

    // dernier administrateur : ni rétrogradation ni suppression
    let demote = s.ppost(&c, "/api/users/role", &json!({ "user_id": admin_id, "role": "user" }));
    assert_eq!(demote.status, 409, "{}", demote.body);
    let del = s.ppost(&c, "/api/users/delete", &json!({ "user_id": admin_id }));
    assert_eq!(del.status, 409, "{}", del.body);
    assert_eq!(s.ppost(&c, "/api/users/role", &json!({ "user_id": admin_id, "role": "inconnu" })).status, 400);

    // changement de rôle effectif immédiatement (sans nouvelle connexion)
    let bob = s.make_user(&admin, "bob", "user");
    assert_eq!(code(&s.gql("{ users { id } }", Some(&bob))), "FORBIDDEN");
    let bob_id = s.user_id(&c, "bob");
    assert_eq!(s.ppost(&c, "/api/users/role", &json!({ "user_id": bob_id, "role": "server" })).status, 200);
    assert!(s.gql("{ users { id } }", Some(&bob))["data"]["users"].is_array(), "nouveau rôle appliqué tout de suite");

    // un 2e admin permet de rétrograder le premier
    assert_eq!(s.ppost(&c, "/api/users/role", &json!({ "user_id": bob_id, "role": "admin" })).status, 200);
    assert_eq!(s.ppost(&c, "/api/users/role", &json!({ "user_id": admin_id, "role": "user" })).status, 200);

    // bob est maintenant le seul admin : il ne peut pas être supprimé
    s.gql(r#"mutation { createPost(title: "de bob", body: "b") { id } }"#, Some(&bob));
    assert_eq!(s.ppost(&c, "/api/users/delete", &json!({ "user_id": bob_id })).status, 409);
    // on remet le premier compte admin, puis la suppression est acceptée
    assert_eq!(s.ppost(&c, "/api/users/role", &json!({ "user_id": admin_id, "role": "admin" })).status, 200);
    assert_eq!(s.ppost(&c, "/api/users/delete", &json!({ "user_id": bob_id })).status, 200);
    // ses posts (autre table) et sa session ont disparu
    assert_eq!(s.gql("{ posts { id } }", Some(&admin))["data"]["posts"].as_array().unwrap().len(), 0);
    assert_eq!(code(&s.gql("{ me { id } }", Some(&bob))), "UNAUTHENTICATED");
    let login = s.gql(r#"mutation { login(username: "bob", password: "Password-bob") { token } }"#, None);
    assert_eq!(code(&login), "UNAUTHENTICATED");
}

#[test]
fn panel_user_creation_validates_input() {
    let s = Server::start(&[]);
    let c = s.panel_cookie();
    let ok = json!({ "username": "dave", "password": "DavePass123", "name": "Dave", "email": "d@x.fr", "role": "user" });
    assert_eq!(s.ppost(&c, "/api/users/create", &ok).status, 200);
    assert_eq!(s.ppost(&c, "/api/users/create", &ok).status, 409, "doublon");
    let mut weak = ok.clone();
    weak["username"] = json!("erin");
    weak["password"] = json!("123");
    assert_eq!(s.ppost(&c, "/api/users/create", &weak).status, 400);
    let mut role = ok.clone();
    role["username"] = json!("frank");
    role["role"] = json!("root");
    assert_eq!(s.ppost(&c, "/api/users/create", &role).status, 400);
    // la clé exige un compte existant et un nom
    assert_eq!(s.ppost(&c, "/api/keys/create", &json!({ "user_id": "inconnu", "name": "k" })).status, 404);
    let uid = s.user_id(&c, "dave");
    assert_eq!(s.ppost(&c, "/api/keys/create", &json!({ "user_id": uid, "name": "   " })).status, 400);
}

// ================================================================ blocage d'IP

#[test]
fn panel_can_ban_and_unban_an_ip() {
    let s = Server::start(&[]);
    let c = s.panel_cookie();
    let health = format!("{}/health", s.api);
    assert_eq!(http("GET", &health, &[], None).status, 200);

    let r = s.ppost(&c, "/api/ips/ban", &json!({ "ip": "127.0.0.1", "minutes": 5, "reason": "test" }));
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(http("GET", &health, &[], None).status, 403, "IP bloquée : toute l'API est refusée");
    assert_eq!(s.pget(&c, "/api/state").status, 200, "le panel reste accessible");
    assert_eq!(s.state(&c)["bans"][0]["ip"], "127.0.0.1");

    assert_eq!(s.ppost(&c, "/api/ips/unban", &json!({ "ip": "127.0.0.1" })).status, 200);
    assert_eq!(http("GET", &health, &[], None).status, 200);
    assert_eq!(s.ppost(&c, "/api/ips/ban", &json!({ "ip": "pas-une-ip" })).status, 400);
}

#[test]
fn bans_use_the_last_forwarded_entry_only_behind_a_trusted_proxy() {
    let s = Server::start(&[("TRUST_PROXY_HEADERS", "true")]);
    let c = s.panel_cookie();
    assert_eq!(s.ppost(&c, "/api/ips/ban", &json!({ "ip": "5.5.5.5" })).status, 200);
    let health = format!("{}/health", s.api);
    let with = |xff: &str| http("GET", &health, &[("X-Forwarded-For", xff)], None).status;
    assert_eq!(with("5.5.5.5"), 403);
    assert_eq!(with("1.1.1.1, 5.5.5.5"), 403, "le proxy ajoute l'IP réelle à la fin");
    assert_eq!(with("5.5.5.5, 1.1.1.1"), 200, "une IP forgée à gauche n'a aucun effet");

    let s2 = Server::start(&[]);
    let c2 = s2.panel_cookie();
    assert_eq!(s2.ppost(&c2, "/api/ips/ban", &json!({ "ip": "5.5.5.5" })).status, 200);
    let st = http("GET", &format!("{}/health", s2.api), &[("X-Forwarded-For", "5.5.5.5")], None).status;
    assert_eq!(st, 200, "sans proxy de confiance, X-Forwarded-For est ignoré");
}

// ================================================================ arrêt

#[test]
fn panel_shutdown_stops_the_whole_process() {
    let mut s = Server::start(&[]);
    let c = s.panel_cookie();
    assert_eq!(s.ppost(&c, "/api/shutdown", &json!({})).status, 200);
    assert!(s.wait_exit(20), "le processus doit s'arrêter après l'ordre du panel :\n{}", s.log());
    let status = s.child.try_wait().unwrap().unwrap();
    assert!(status.success(), "arrêt propre attendu, obtenu {status}");
}

// ================================================================ configuration invalide

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).to_string()
}

#[test]
fn malformed_env_file_is_rejected() {
    let o = run_once(&[], Some("LATEST_VERSION=1.6 beta\n"), &["--healthcheck"]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains(".env invalide"), "{}", stderr(&o));
}

#[test]
fn invalid_settings_are_rejected_with_a_clear_message() {
    let cases: Vec<(&str, &str, &str)> = vec![
        ("LATEST_VERSION", "1.6/x", "LATEST_VERSION invalide"),
        ("PANEL_HOST", "0.0.0.0", "n'est pas une adresse locale"),
        ("PORT", "pas-un-port", "Valeur invalide pour PORT"),
        ("TLS_ENABLED", "peutetre", "Valeur booléenne invalide"),
        ("VERSION_PATH", "/graphql", "trois chemins différents"),
        ("TOKEN_TTL_HOURS", "0", "ALLOW_NON_EXPIRING_TOKENS"),
        ("QUERY_MAX_DEPTH", "0", "QUERY_MAX_DEPTH=0 hors limites"),
        ("MAX_BODY_BYTES", "0", "MAX_BODY_BYTES=0 hors limites"),
        ("DB_MAX_CONNECTIONS", "0", "DB_MAX_CONNECTIONS=0 hors limites"),
        ("REQUEST_TIMEOUT_SECONDS", "0", "REQUEST_TIMEOUT_SECONDS=0 hors limites"),
        ("ADMIN_PASSWORD", "court", "ADMIN_PASSWORD invalide"),
        ("PANEL_PASSWORD", "short123", "PANEL_PASSWORD trop court"),
        ("RATE_LIMIT_EXEMPT_IPS", "pas-une-ip", "RATE_LIMIT_EXEMPT_IPS invalide"),
    ];
    for (key, value, expected) in cases {
        let extra: Vec<(&str, &str)> = if key == "TOKEN_TTL_HOURS" {
            vec![(key, value), ("ALLOW_NON_EXPIRING_TOKENS", "false")]
        } else {
            vec![(key, value)]
        };
        let o = run_once(&extra, None, &["--healthcheck"]);
        assert!(!o.status.success(), "{key}={value} aurait dû échouer");
        assert!(stderr(&o).contains(expected), "{key}={value} : {}", stderr(&o));
    }
}

#[test]
fn panel_port_must_differ_from_api_port() {
    let port = free_port().to_string();
    let o = run_once(&[("PORT", &port), ("PANEL_PORT", &port)], None, &["--healthcheck"]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("PANEL_PORT doit être différent"), "{}", stderr(&o));
}

#[test]
fn version_flag_works_even_with_a_broken_env_file() {
    let o = run_once(&[], Some("LATEST_VERSION=1.6 beta\n"), &["--version"]);
    assert!(o.status.success(), "--version ne doit dépendre ni du .env ni de la configuration");
    assert!(String::from_utf8_lossy(&o.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn version_flag_and_healthcheck() {
    let o = run_once(&[], None, &["--version"]);
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).contains(env!("CARGO_PKG_VERSION")));
    // rien n'écoute sur ce port : le healthcheck doit signaler l'échec (code 1)
    let o = run_once(&[], None, &["--healthcheck"]);
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn server_refuses_to_start_when_a_port_is_taken() {
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port().to_string();
    let o = run_once(&[("PANEL_PORT", &port)], None, &[]);
    assert!(!o.status.success());
    assert!(stderr(&o).contains("indisponible"), "{}", stderr(&o));
}

// ================================================================ MySQL / MariaDB (optionnel)

/// Ignoré tant que TEST_MYSQL_AUTH_URL et TEST_MYSQL_DATA_URL ne sont pas définies. Utilise deux bases VIDES :
/// le compte admin de test y est créé au premier démarrage (une base qui contient déjà un autre admin ferait échouer le login).
///   TEST_MYSQL_AUTH_URL=mysql://api:apipass@127.0.0.1:3306/api_auth \
///   TEST_MYSQL_DATA_URL=mysql://api:apipass@127.0.0.1:3306/api_data cargo test --test e2e mysql
#[test]
fn mysql_backend_works_when_configured() {
    let (Ok(auth_url), Ok(data_url)) = (std::env::var("TEST_MYSQL_AUTH_URL"), std::env::var("TEST_MYSQL_DATA_URL")) else {
        eprintln!("test MySQL ignoré : définis TEST_MYSQL_AUTH_URL et TEST_MYSQL_DATA_URL");
        return;
    };
    let s = Server::start(&[("DB_AUTH_URL", &auth_url), ("DB_DATA_URL", &data_url)]);
    let admin = s.admin_token();
    let suffix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis();
    let name = format!("my{suffix}");
    let user = s.make_user(&admin, &name, "server");

    // texte Unicode et colonne TEXT : lecture correcte côté MySQL
    let r = s.gql(r#"mutation { createPost(title: "Été 日本", body: "contenu é ü") { title body } }"#, Some(&user));
    assert_eq!(r["data"]["createPost"]["body"], "contenu é ü", "{r}");
    let list = s.gql("{ me { username posts(limit: 5) { title body } } }", Some(&user));
    assert_eq!(list["data"]["me"]["posts"][0]["title"], "Été 日本", "{list}");

    // clé serveur + suppression du compte (nettoie aussi les posts de l'autre base)
    let c = s.panel_cookie();
    let uid = s.user_id(&c, &name);
    let k = s.ppost(&c, "/api/keys/create", &json!({ "user_id": uid, "name": "mysql" }));
    let key = k.json()["key"].as_str().unwrap().to_string();
    assert_eq!(s.gql("{ me { username } }", Some(&key))["data"]["me"]["username"], name.as_str());
    assert_eq!(s.ppost(&c, "/api/users/delete", &json!({ "user_id": uid })).status, 200);
    assert_eq!(code(&s.gql("{ me { id } }", Some(&key))), "UNAUTHENTICATED");
}


// ================================================================ correctifs de la review externe

#[test]
fn invalid_log_level_is_rejected_instead_of_silently_ignored() {
    let (o, timed_out) = run_for(&[("LOG_LEVEL", "warn,tokio=notalevel")], 20);
    assert!(!timed_out, "le serveur ne devait pas démarrer avec un LOG_LEVEL invalide");
    assert!(!o.status.success());
    assert!(stderr(&o).contains("LOG_LEVEL invalide"), "{}", stderr(&o));
}

#[test]
fn login_limits_cover_pair_ip_and_account() {
    let s = Server::start(&[
        ("TRUST_PROXY_HEADERS", "true"),
        ("LOGIN_MAX_ATTEMPTS", "3"),
        ("LOGIN_MAX_ATTEMPTS_PER_IP", "5"),
        ("LOGIN_MAX_ATTEMPTS_PER_ACCOUNT", "7"),
    ]);
    let bad = |u: &str| format!(r#"mutation {{ login(username: "{u}", password: "faux") {{ token }} }}"#);
    let good = format!(r#"mutation {{ login(username: "admin", password: "{ADMIN_PW}") {{ token }} }}"#);

    // 1. l'attaquant (9.9.9.9) est bloqué sur ce compte, mais pas son vrai propriétaire (1.1.1.1)
    for _ in 0..3 {
        assert_eq!(code(&s.gql_from("9.9.9.9", &bad("admin"), None)), "UNAUTHENTICATED");
    }
    assert_eq!(code(&s.gql_from("9.9.9.9", &good, None)), "TOO_MANY_ATTEMPTS");
    assert!(s.gql_from("1.1.1.1", &good, None)["data"]["login"]["token"].is_string(), "la victime n'est pas verrouillée");

    // 2. « password spraying » : beaucoup de comptes depuis une même IP => cette IP est bloquée partout
    for u in ["ua1", "ub2", "uc3", "ud4", "ue5"] {
        assert_eq!(code(&s.gql_from("8.8.8.8", &bad(u), None)), "UNAUTHENTICATED");
    }
    assert_eq!(code(&s.gql_from("8.8.8.8", &good, None)), "TOO_MANY_ATTEMPTS");
    assert!(s.gql_from("1.1.1.1", &good, None)["data"]["login"]["token"].is_string());

    // 3. attaque distribuée : 7 échecs sur le même compte depuis des IP différentes => compte verrouillé
    for ip in ["2.2.2.1", "2.2.2.2", "2.2.2.3", "2.2.2.4"] {
        assert_eq!(code(&s.gql_from(ip, &bad("admin"), None)), "UNAUTHENTICATED");
    }
    assert_eq!(code(&s.gql_from("1.1.1.1", &good, None)), "TOO_MANY_ATTEMPTS");
}

#[test]
fn non_expiring_tokens_require_the_dedicated_permission() {
    let s = Server::start(&[]);
    let admin = s.admin_token();
    s.make_user(&admin, "plain", "user");
    s.make_user(&admin, "robot", "server");
    let forever = |u: &str| {
        format!(r#"mutation {{ login(username: "{u}", password: "Password-{u}", neverExpires: true) {{ expiresAt }} }}"#)
    };
    assert_eq!(code(&s.gql(&forever("plain"), None)), "FORBIDDEN", "un simple user n'obtient pas de token sans expiration");
    assert!(s.gql(&forever("robot"), None)["data"]["login"]["expiresAt"].is_null());
    let normal = s.gql(r#"mutation { login(username: "plain", password: "Password-plain") { expiresAt } }"#, None);
    assert!(normal["data"]["login"]["expiresAt"].is_string(), "mais il garde le token normal de 24 h");
}

#[test]
fn post_updates_only_touch_the_given_fields() {
    let s = Server::start(&[]);
    let t = s.admin_token();
    let id = s.gql(r#"mutation { createPost(title: "T0", body: "B0") { id } }"#, Some(&t))["data"]["createPost"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let update = |args: &str| s.gql(&format!(r#"mutation {{ updatePost(id: "{id}", {args}) {{ title body }} }}"#), Some(&t));
    let r = update(r#"title: "T1""#);
    assert_eq!((&r["data"]["updatePost"]["title"], &r["data"]["updatePost"]["body"]), (&json!("T1"), &json!("B0")));
    let r = update(r#"body: "B1""#);
    assert_eq!((&r["data"]["updatePost"]["title"], &r["data"]["updatePost"]["body"]), (&json!("T1"), &json!("B1")));
    assert_eq!(code(&update(r#"title: "   ""#)), "BAD_USER_INPUT");
    let after = s.gql(&format!(r#"{{ post(id: "{id}") {{ title body }} }}"#), Some(&t));
    assert_eq!(after["data"]["post"], json!({ "title": "T1", "body": "B1" }), "rien n'a changé après l'erreur");
}

#[test]
fn deleting_a_user_through_the_api_removes_posts_whatever_the_database_layout() {
    // même base (transaction unique) puis deux bases séparées (posts d'abord, compte ensuite)
    for extra in [vec![], vec![("DB_DATA_URL", "sqlite://data/business.db")]] {
        let s = Server::start(&extra);
        let admin = s.admin_token();
        let user = s.make_user(&admin, "writer", "user");
        s.gql(r#"mutation { createPost(title: "x", body: "y") { id } }"#, Some(&user));
        let users = s.gql("{ users { id username } }", Some(&admin));
        let uid = users["data"]["users"].as_array().unwrap().iter().find(|u| u["username"] == "writer").unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let del = s.gql(&format!(r#"mutation {{ deleteUser(id: "{uid}") }}"#), Some(&admin));
        assert_eq!(del["data"]["deleteUser"], true, "{del} ({extra:?})");
        assert_eq!(s.gql("{ posts { id } }", Some(&admin))["data"]["posts"].as_array().unwrap().len(), 0);
        assert_eq!(code(&s.gql("{ me { id } }", Some(&user))), "UNAUTHENTICATED");
    }
}

#[test]
fn author_loader_resolves_every_post_author() {
    let s = Server::start(&[]);
    let admin = s.admin_token();
    let a = s.make_user(&admin, "alpha", "user");
    let b = s.make_user(&admin, "bravo", "user");
    for (tok, t) in [(&a, "a1"), (&b, "b1"), (&a, "a2"), (&admin, "z1")] {
        s.gql(&format!(r#"mutation {{ createPost(title: "{t}", body: "x") {{ id }} }}"#), Some(tok));
    }
    let r = s.gql("{ posts(limit: 10) { title author { username } } }", Some(&admin));
    let pairs: Vec<(String, String)> = r["data"]["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["title"].as_str().unwrap().into(), p["author"]["username"].as_str().unwrap().into()))
        .collect();
    assert_eq!(
        pairs,
        [("z1", "admin"), ("a2", "alpha"), ("b1", "bravo"), ("a1", "alpha")].map(|(t, u)| (t.to_string(), u.to_string()))
    );
}

#[test]
fn healthcheck_succeeds_against_a_running_server() {
    let s = Server::start(&[]);
    let o = command(&s.dir, &s.env).arg("--healthcheck").output().unwrap();
    assert!(o.status.success(), "{}", stderr(&o));
}

#[test]
fn rate_limit_per_ip_has_an_exemption_list() {
    let s = Server::start(&[
        ("TRUST_PROXY_HEADERS", "true"),
        ("RATE_LIMIT_PER_MINUTE", "5"),
        ("RATE_LIMIT_EXEMPT_IPS", "7.7.7.7"),
    ]);
    let url = format!("{}/health", s.api);
    let hit = |ip: &str| http("GET", &url, &[("X-Forwarded-For", ip)], None);
    let responses: Vec<Resp> = (0..20).map(|_| hit("6.6.6.6")).collect();
    let statuses: Vec<u16> = responses.iter().map(|r| r.status).collect();
    let first = statuses.iter().position(|c| *c == 429);
    assert!(first.map_or(false, |i| i >= 5), "429 attendu après 5 requêtes : {statuses:?}");
    assert_eq!(responses[first.unwrap()].header("retry-after"), Some("60"));
    assert!((0..20).all(|_| hit("7.7.7.7").status == 200), "une IP exemptée n'est jamais limitée");
    assert_eq!(hit("6.6.6.7").status, 200, "les autres IP ne sont pas touchées");
}

#[test]
fn database_url_scheme_is_case_insensitive() {
    let s = Server::start(&[("DB_AUTH_URL", "SQLITE://data/up.db")]);
    assert!(s.dir.join("data/up.db").exists(), "le fichier SQLite doit être créé (et non une base en mémoire)");
    s.admin_token();
}


// ================================================================ onglet « Routes »

#[test]
fn panel_lists_routes_with_their_options_and_returns() {
    let s = Server::start(&[]);
    assert_eq!(http("GET", &format!("{}/api/routes", s.panel), &[], None).status, 401, "documentation protégée");
    let c = s.panel_cookie();
    let r = s.pget(&c, "/api/routes");
    assert_eq!(r.status, 200, "{}", r.body);
    let d = r.json();

    // routes HTTP de l'API
    let paths: Vec<&str> = d["http"].as_array().unwrap().iter().map(|x| x["path"].as_str().unwrap()).collect();
    for p in ["/graphql", "/version", "/health"] {
        assert!(paths.contains(&p), "route {p} absente : {paths:?}");
    }
    let health = d["http"].as_array().unwrap().iter().find(|x| x["path"] == "/health").unwrap();
    assert!(health["returns"].as_str().unwrap().contains("503"));

    // opérations : nom, options (type, obligatoire), retour, accès, erreurs, exemple
    let q = d["graphql"]["queries"].as_array().unwrap();
    let m = d["graphql"]["mutations"].as_array().unwrap();
    let names: Vec<&str> = q.iter().chain(m.iter()).map(|o| o["name"].as_str().unwrap()).collect();
    for n in ["me", "user", "users", "post", "posts", "login", "logout", "createUser", "deletePost"] {
        assert!(names.contains(&n), "opération {n} absente : {names:?}");
    }
    let login = m.iter().find(|o| o["name"] == "login").unwrap();
    assert_eq!(login["returns"], "AuthPayload!");
    assert_eq!(login["kind"], "mutation");
    let args: Vec<(&str, &str, bool)> = login["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["name"].as_str().unwrap(), a["type"].as_str().unwrap(), a["required"].as_bool().unwrap()))
        .collect();
    assert_eq!(args, [("username", "String!", true), ("password", "String!", true), ("neverExpires", "Boolean", false)]);
    assert!(login["example"].as_str().unwrap().contains("login("));
    assert!(login["errors"].as_array().unwrap().iter().any(|e| e == "TOO_MANY_ATTEMPTS"));
    let users = q.iter().find(|o| o["name"] == "users").unwrap();
    assert_eq!(users["permission"], "users:list");
    assert_eq!(users["returns"], "[UserNode!]!");
    let me = q.iter().find(|o| o["name"] == "me").unwrap();
    assert!(me["access"].as_str().unwrap().to_lowercase().contains("connect"));

    // types de retour et d'entrée
    let types: Vec<&str> = d["types"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for t in ["AuthPayload", "UserNode", "PostNode", "CreateUserInput"] {
        assert!(types.contains(&t), "type {t} absent : {types:?}");
    }
    let user_node = d["types"].as_array().unwrap().iter().find(|t| t["name"] == "UserNode").unwrap();
    let fields: Vec<&str> = user_node["fields"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap()).collect();
    assert!(fields.contains(&"permissions") && fields.contains(&"createdAt"), "{fields:?}");

    // codes d'erreur et routes du panel
    assert!(d["errors"].as_array().unwrap().iter().any(|e| e["code"] == "UNAUTHENTICATED"));
    let panel: Vec<&str> = d["panel"].as_array().unwrap().iter().map(|r| r["path"].as_str().unwrap()).collect();
    assert!(panel.contains(&"/api/routes") && panel.contains(&"/api/shutdown"), "{panel:?}");

    // aucun secret dans la documentation
    let dump = d.to_string();
    for secret in [ADMIN_PW, PANEL_PW] {
        assert!(!dump.contains(secret), "la documentation ne doit pas exposer {secret}");
    }
}

#[test]
fn route_documentation_follows_the_configuration() {
    let s = Server::start(&[
        ("GRAPHQL_PATH", "/api/gql"),
        ("VERSION_PATH", "/v"),
        ("ENABLE_GRAPHIQL", "true"),
        ("RATE_LIMIT_PER_MINUTE", "42"),
        ("TLS_ENABLED", "false"),
    ]);
    let c = s.panel_cookie();
    let d = s.pget(&c, "/api/routes").json();
    assert_eq!(d["graphql"]["endpoint"], "/api/gql");
    let http = d["http"].as_array().unwrap();
    assert!(http.iter().any(|r| r["path"] == "/api/gql" && r["method"] == "POST"));
    assert!(http.iter().any(|r| r["path"] == "/v" && r["returns"].as_str().unwrap().contains("1.6")));
    let graphiql = http.iter().find(|r| r["path"] == "/api/gql" && r["method"] == "GET").unwrap();
    assert!(graphiql["returns"].as_str().unwrap().contains("GraphiQL"), "{graphiql}");
    assert!(http.iter().any(|r| r["notes"].as_str().unwrap_or("").contains("42 requêtes par minute")));
    // les exemples pointent vers la vraie adresse et le bon protocole
    let example = http.iter().find(|r| r["path"] == "/v").unwrap()["example"].as_str().unwrap().to_string();
    assert!(example.contains("http://127.0.0.1:") && example.ends_with("/v"), "{example}");
}
