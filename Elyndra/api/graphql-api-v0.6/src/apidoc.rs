//! Documentation des routes, affichée dans l'onglet « Routes » du panel.
//!
//! La liste des opérations GraphQL, de leurs options et de leurs retours est lue dans le schéma
//! réel (SDL) : elle ne peut pas se désynchroniser du code. Seuls les compléments que le schéma
//! ne contient pas (permission exigée, codes d'erreur, exemple) sont décrits dans `OPERATIONS`
//! ci-dessous ; un test vérifie que cette table couvre exactement les opérations du schéma.

use crate::{config::Config, roles::Permission};
use async_graphql::parser::types::{ServiceDocument, TypeKind, TypeSystemDefinition};
use serde_json::{json, Value};

/// Qui peut appeler l'opération.
pub enum Access {
    /// Sans token.
    Public,
    /// N'importe quel compte connecté (token de session ou clé serveur).
    Authenticated,
    /// Rôle disposant de cette permission.
    Needs(Permission),
    /// Règle particulière, expliquée en toutes lettres.
    Special(&'static str),
}

pub struct OperationDoc {
    /// Nom tel qu'il apparaît dans le schéma GraphQL (camelCase).
    pub name: &'static str,
    pub access: Access,
    /// Codes d'erreur possibles, en plus de ceux communs à toutes les opérations.
    pub errors: &'static [&'static str],
    pub example: &'static str,
}

const C: &str = "INTERNAL";

/// Compléments de documentation, une entrée par opération du schéma.
pub static OPERATIONS: &[OperationDoc] = &[
    // ---- requêtes ----
    OperationDoc {
        name: "me",
        access: Access::Authenticated,
        errors: &[C],
        example: "{ me { id username role permissions } }",
    },
    OperationDoc {
        name: "user",
        access: Access::Needs(Permission::ProfileRead),
        errors: &[C],
        example: "{ user(id: \"ID_UTILISATEUR\") { name email posts(limit: 2) { title createdAt } } }",
    },
    OperationDoc {
        name: "users",
        access: Access::Needs(Permission::UsersList),
        errors: &[C],
        example: "{ users(limit: 20, offset: 0) { id username role } }",
    },
    OperationDoc {
        name: "post",
        access: Access::Needs(Permission::PostsRead),
        errors: &[C],
        example: "{ post(id: \"ID_POST\") { title body author { username } } }",
    },
    OperationDoc {
        name: "posts",
        access: Access::Needs(Permission::PostsRead),
        errors: &[C],
        example: "{ posts(limit: 10) { id title createdAt author { username } } }",
    },
    // ---- mutations ----
    OperationDoc {
        name: "register",
        access: Access::Special("Public, mais seulement si ALLOW_REGISTRATION=true. Le compte créé reçoit le rôle user."),
        errors: &["FORBIDDEN", "BAD_USER_INPUT", "USERNAME_TAKEN", C],
        example: "mutation { register(input: { username: \"alice\", password: \"motdepasse1\", name: \"Alice\", email: \"alice@exemple.fr\" }) { id username role } }",
    },
    OperationDoc {
        name: "login",
        access: Access::Public,
        errors: &["UNAUTHENTICATED", "TOO_MANY_ATTEMPTS", "FORBIDDEN", C],
        example: "mutation { login(username: \"admin\", password: \"MOT_DE_PASSE\") { token expiresAt user { username role } } }",
    },
    OperationDoc {
        name: "logout",
        access: Access::Authenticated,
        errors: &["BAD_USER_INPUT", C],
        example: "mutation { logout }",
    },
    OperationDoc {
        name: "logoutAll",
        access: Access::Authenticated,
        errors: &[C],
        example: "mutation { logoutAll }",
    },
    OperationDoc {
        name: "changePassword",
        access: Access::Authenticated,
        errors: &["UNAUTHENTICATED", "BAD_USER_INPUT", C],
        example: "mutation { changePassword(oldPassword: \"ancien\", newPassword: \"nouveau-mot-de-passe\") }",
    },
    OperationDoc {
        name: "createUser",
        access: Access::Needs(Permission::UsersManage),
        errors: &["BAD_USER_INPUT", "USERNAME_TAKEN", C],
        example: "mutation { createUser(input: { username: \"serveur1\", password: \"motdepasse1\", name: \"Serveur\", email: \"s@exemple.fr\", role: \"server\" }) { id role } }",
    },
    OperationDoc {
        name: "deleteUser",
        access: Access::Needs(Permission::UsersManage),
        errors: &["NOT_FOUND", "BAD_USER_INPUT", C],
        example: "mutation { deleteUser(id: \"ID_UTILISATEUR\") }",
    },
    OperationDoc {
        name: "createPost",
        access: Access::Needs(Permission::PostsWriteOwn),
        errors: &["BAD_USER_INPUT", C],
        example: "mutation { createPost(title: \"Titre\", body: \"Contenu\") { id createdAt } }",
    },
    OperationDoc {
        name: "updatePost",
        access: Access::Special(
            "Son auteur (permission posts:write_own) ou n'importe quel compte ayant posts:write_any. Seuls les champs fournis sont modifiés.",
        ),
        errors: &["NOT_FOUND", "FORBIDDEN", "BAD_USER_INPUT", C],
        example: "mutation { updatePost(id: \"ID_POST\", title: \"Nouveau titre\") { title body } }",
    },
    OperationDoc {
        name: "deletePost",
        access: Access::Special("Son auteur (posts:write_own) ou n'importe quel compte ayant posts:write_any."),
        errors: &["NOT_FOUND", "FORBIDDEN", C],
        example: "mutation { deletePost(id: \"ID_POST\") }",
    },
];

/// Codes d'erreur renvoyés dans `errors[].extensions.code`.
pub static ERROR_CODES: &[(&str, &str)] = &[
    ("UNAUTHENTICATED", "Token absent, invalide, expiré ou révoqué ; identifiants refusés."),
    ("FORBIDDEN", "Authentifié, mais le rôle n'a pas la permission (ou l'option est désactivée dans le .env)."),
    ("BAD_USER_INPUT", "Valeur refusée : nom, mot de passe, email, rôle ou texte hors limites."),
    ("NOT_FOUND", "L'élément demandé n'existe pas (ou plus)."),
    ("USERNAME_TAKEN", "Cet identifiant est déjà pris (la casse est ignorée)."),
    ("TOO_MANY_ATTEMPTS", "Trop d'échecs de connexion : réessayer après le délai indiqué dans le message."),
    ("INTERNAL", "Erreur du serveur : le détail est seulement dans les logs, jamais renvoyé au client."),
];

impl Access {
    fn label(&self) -> String {
        match self {
            Access::Public => "Public (sans token)".into(),
            Access::Authenticated => "Tout compte connecté".into(),
            Access::Needs(p) => format!("Permission {}", p.as_str()),
            Access::Special(s) => (*s).to_string(),
        }
    }

    fn permission(&self) -> Option<&'static str> {
        match self {
            Access::Needs(p) => Some(p.as_str()),
            _ => None,
        }
    }
}

fn doc_for(name: &str) -> Option<&'static OperationDoc> {
    OPERATIONS.iter().find(|o| o.name == name)
}

/// Décrit un type GraphQL tel qu'il s'écrit dans une requête (`String!`, `[PostNode!]!`...).
fn type_name(ty: &async_graphql::parser::types::Type) -> String {
    ty.to_string()
}

struct Parsed {
    queries: Vec<Value>,
    mutations: Vec<Value>,
    types: Vec<Value>,
}

/// Lit le schéma réel (SDL) : opérations, arguments et types de retour.
fn parse(sdl: &str) -> Parsed {
    let mut out = Parsed { queries: vec![], mutations: vec![], types: vec![] };
    let doc: ServiceDocument = match async_graphql::parser::parse_schema(sdl) {
        Ok(d) => d,
        Err(e) => {
            tracing::error!("Documentation : schéma illisible ({e})");
            return out;
        }
    };
    for def in &doc.definitions {
        let TypeSystemDefinition::Type(t) = def else { continue };
        let t = &t.node;
        let type_name_str = t.name.node.to_string();
        let description = t.description.as_ref().map(|d| d.node.clone());
        match &t.kind {
            TypeKind::Object(obj) => {
                let is_root = type_name_str == "QueryRoot" || type_name_str == "MutationRoot";
                let fields: Vec<Value> = obj
                    .fields
                    .iter()
                    .map(|f| {
                        let f = &f.node;
                        let name = f.name.node.to_string();
                        let args: Vec<Value> = f
                            .arguments
                            .iter()
                            .map(|a| {
                                let a = &a.node;
                                json!({
                                    "name": a.name.node.to_string(),
                                    "type": type_name(&a.ty.node),
                                    "required": !a.ty.node.nullable,
                                    "default": a.default_value.as_ref().map(|d| d.node.to_string()),
                                    "description": a.description.as_ref().map(|d| d.node.clone()),
                                })
                            })
                            .collect();
                        let mut v = json!({
                            "name": name,
                            "args": args,
                            "returns": type_name(&f.ty.node),
                            "description": f.description.as_ref().map(|d| d.node.clone()),
                        });
                        if is_root {
                            let d = doc_for(&name);
                            v["kind"] = json!(if type_name_str == "QueryRoot" { "query" } else { "mutation" });
                            v["access"] = json!(d.map(|d| d.access.label()));
                            v["permission"] = json!(d.and_then(|d| d.access.permission()));
                            v["errors"] = json!(d.map(|d| d.errors).unwrap_or(&[]));
                            v["example"] = json!(d.map(|d| d.example));
                        }
                        v
                    })
                    .collect();
                match type_name_str.as_str() {
                    "QueryRoot" => out.queries = fields,
                    "MutationRoot" => out.mutations = fields,
                    _ => out.types.push(json!({
                        "name": type_name_str, "kind": "objet", "description": description, "fields": fields,
                    })),
                }
            }
            TypeKind::InputObject(obj) => {
                let fields: Vec<Value> = obj
                    .fields
                    .iter()
                    .map(|f| {
                        let f = &f.node;
                        json!({
                            "name": f.name.node.to_string(),
                            "args": [],
                            "returns": type_name(&f.ty.node),
                            "required": !f.ty.node.nullable,
                            "default": f.default_value.as_ref().map(|d| d.node.to_string()),
                            "description": f.description.as_ref().map(|d| d.node.clone()),
                        })
                    })
                    .collect();
                out.types.push(json!({
                    "name": type_name_str, "kind": "entrée", "description": description, "fields": fields,
                }));
            }
            _ => {}
        }
    }
    out.types.sort_by(|a, b| a["name"].as_str().unwrap_or("").cmp(b["name"].as_str().unwrap_or("")));
    out
}

/// Routes HTTP de l'API publique.
fn http_routes(cfg: &Config) -> Vec<Value> {
    let scheme = if cfg.tls_enabled { "https" } else { "http" };
    let base = format!("{scheme}://{}:{}", cfg.host, cfg.port);
    let mut routes = vec![
        json!({
            "method": "POST",
            "path": cfg.graphql_path,
            "access": "Public ; l'opération appelée décide ensuite (voir le tableau GraphQL)",
            "headers": ["Content-Type: application/json", "Authorization: Bearer <token ou clé sk_...> (selon l'opération)"],
            "body": "{\"query\": \"...\", \"variables\": { }, \"operationName\": \"...\"}",
            "returns": "200 {\"data\": ...} ou {\"data\": null, \"errors\": [{\"message\", \"extensions\": {\"code\"}}]}",
            "notes": format!(
                "Point d'entrée unique. Corps limité à {} octets, profondeur {} et complexité {} maximum, \
                 réponse abandonnée après {} s.",
                cfg.max_body_bytes, cfg.max_depth, cfg.max_complexity, cfg.request_timeout_seconds
            ),
            "example": format!(
                "curl {}{} -H 'Content-Type: application/json' -H 'Authorization: Bearer TOKEN' -d '{{\"query\":\"{{ me {{ username }} }}\"}}'",
                base, cfg.graphql_path
            ),
        }),
        json!({
            "method": "GET",
            "path": cfg.graphql_path,
            "access": if cfg.enable_graphiql { "Public (interface de test GraphiQL)" } else { "Désactivé (ENABLE_GRAPHIQL=false)" },
            "headers": [],
            "body": null,
            "returns": if cfg.enable_graphiql { "200 page HTML GraphiQL" } else { "405 Method Not Allowed" },
            "notes": "Interface de test dans le navigateur. À laisser désactivée en production.",
            "example": format!("{}{}", base, cfg.graphql_path),
        }),
        json!({
            "method": "GET",
            "path": cfg.version_path,
            "access": "Public (sans token)",
            "headers": [],
            "body": null,
            "returns": format!("200 {{\"latest\":\"{}\"}}", cfg.latest_version),
            "notes": "Dernière version sortie, valeur LATEST_VERSION du .env.",
            "example": format!("curl {}{}", base, cfg.version_path),
        }),
        json!({
            "method": "GET",
            "path": "/health",
            "access": "Public (sans token)",
            "headers": [],
            "body": null,
            "returns": "200 ok, ou 503 database unavailable",
            "notes": "Vérifie que les bases de données répondent. Utilisé par Docker et la supervision.",
            "example": format!("curl {base}/health"),
        }),
    ];
    if cfg.rate_limit_per_minute > 0 {
        routes.push(json!({
            "method": "*",
            "path": "(toutes)",
            "access": "—",
            "headers": [],
            "body": null,
            "returns": "429 Too many requests (en-tête Retry-After: 60)",
            "notes": format!("Limite de {} requêtes par minute et par IP (RATE_LIMIT_PER_MINUTE).", cfg.rate_limit_per_minute),
            "example": null,
        }));
    }
    routes
}

/// Routes du panel lui-même (accessibles uniquement en local, avec la session du panel).
fn panel_routes() -> Vec<Value> {
    let r = |method: &str, path: &str, body: &str, returns: &str| {
        json!({ "method": method, "path": path, "body": body, "returns": returns })
    };
    vec![
        r("GET", "/", "—", "Page du panel (HTML)"),
        r("POST", "/api/login", "{username, password}", "200 {ok} + cookie de session, 401, ou 429 si trop d'échecs"),
        r("POST", "/api/logout", "{}", "200 {ok}, cookie effacé"),
        r("GET", "/api/state", "—", "État complet : serveur, process, sessions, utilisateurs, clés, requêtes, IP, blocages, rôles"),
        r("GET", "/api/routes", "—", "Cette documentation"),
        r("POST", "/api/sessions/revoke", "{id}", "200 {ok}"),
        r("POST", "/api/users/create", "{username, password, name, email, role}", "200 {ok, id}, 400, ou 409 si l'identifiant est pris"),
        r("POST", "/api/users/role", "{user_id, role}", "200 {ok}, 400, 404, ou 409 (dernier administrateur)"),
        r("POST", "/api/users/logout", "{user_id}", "200 {ok} : toutes ses sessions sont révoquées"),
        r("POST", "/api/users/delete", "{user_id}", "200 {ok}, 404, ou 409 (dernier administrateur)"),
        r("POST", "/api/keys/create", "{user_id, name}", "200 {ok, id, key} : la clé n'est affichée qu'une fois"),
        r("POST", "/api/keys/revoke", "{id}", "200 {ok}"),
        r("POST", "/api/ips/ban", "{ip, minutes, reason}", "200 {ok}, 400 si l'IP est invalide"),
        r("POST", "/api/ips/unban", "{ip}", "200 {ok}"),
        r("POST", "/api/shutdown", "{}", "200 {ok} puis arrêt de l'API et du panel"),
    ]
}

/// Construit la documentation complète (calculée une fois au démarrage).
pub fn build(cfg: &Config, sdl: &str) -> Value {
    let p = parse(sdl);
    json!({
        "http": http_routes(cfg),
        "graphql": {
            "endpoint": cfg.graphql_path,
            "introspection": cfg.enable_introspection,
            "queries": p.queries,
            "mutations": p.mutations,
        },
        "types": p.types,
        "errors": ERROR_CODES.iter().map(|(c, m)| json!({ "code": c, "meaning": m })).collect::<Vec<_>>(),
        "panel": panel_routes(),
        "notes": [
            "Les opérations et leurs types viennent du schéma réel : ce tableau suit automatiquement le code.",
            "Un argument suivi de ! est obligatoire ; [X!]! est une liste.",
            "Une erreur renvoie toujours un code stable dans errors[0].extensions.code.",
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{roles::RoleFactory, schema};

    fn sdl() -> String {
        schema::sdl_for_docs()
    }

    fn names(v: &[Value]) -> Vec<String> {
        v.iter().map(|f| f["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn every_operation_of_the_schema_is_documented_and_nothing_extra() {
        let p = parse(&sdl());
        let mut from_schema: Vec<String> = names(&p.queries);
        from_schema.extend(names(&p.mutations));
        from_schema.sort();
        let mut documented: Vec<String> = OPERATIONS.iter().map(|o| o.name.to_string()).collect();
        documented.sort();
        assert_eq!(documented, from_schema, "la table OPERATIONS doit lister exactement les opérations du schéma");
    }

    #[test]
    fn operations_carry_their_access_example_and_error_codes() {
        let p = parse(&sdl());
        for op in p.queries.iter().chain(p.mutations.iter()) {
            let name = op["name"].as_str().unwrap();
            let example = op["example"].as_str().unwrap_or("");
            assert!(op["access"].is_string(), "{name} sans règle d'accès");
            assert!(example.contains(name), "exemple de {name} incohérent : {example}");
            for code in op["errors"].as_array().unwrap() {
                let code = code.as_str().unwrap();
                assert!(ERROR_CODES.iter().any(|(c, _)| *c == code), "{name} : code inconnu {code}");
            }
        }
    }

    #[test]
    fn documented_permissions_exist_in_the_role_factory() {
        for op in OPERATIONS {
            if let Some(p) = op.access.permission() {
                assert!(
                    RoleFactory::all().iter().any(|r| r.permissions.iter().any(|x| x.as_str() == p)),
                    "{} exige la permission {p}, qu'aucun rôle ne possède",
                    op.name
                );
            }
        }
    }

    #[test]
    fn arguments_and_return_types_come_from_the_schema() {
        let p = parse(&sdl());
        let login = p.mutations.iter().find(|m| m["name"] == "login").expect("login");
        assert_eq!(login["returns"], "AuthPayload!");
        let args: Vec<(String, String, bool)> = login["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a["name"].as_str().unwrap().into(),
                    a["type"].as_str().unwrap().into(),
                    a["required"].as_bool().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            args,
            [
                ("username".to_string(), "String!".to_string(), true),
                ("password".to_string(), "String!".to_string(), true),
                ("neverExpires".to_string(), "Boolean".to_string(), false),
            ]
        );
        let posts = p.queries.iter().find(|q| q["name"] == "posts").unwrap();
        assert_eq!(posts["returns"], "[PostNode!]!");
    }

    #[test]
    fn types_describe_the_payloads() {
        let p = parse(&sdl());
        let user = p.types.iter().find(|t| t["name"] == "UserNode").expect("UserNode");
        let fields = names(user["fields"].as_array().unwrap());
        for expected in ["id", "username", "email", "role", "permissions", "createdAt", "posts"] {
            assert!(fields.contains(&expected.to_string()), "UserNode sans {expected} : {fields:?}");
        }
        let input = p.types.iter().find(|t| t["name"] == "CreateUserInput").expect("CreateUserInput");
        assert_eq!(input["kind"], "entrée");
    }

    #[test]
    fn unreadable_schema_does_not_panic() {
        let p = parse("ceci n'est pas du SDL {{{");
        assert!(p.queries.is_empty() && p.mutations.is_empty() && p.types.is_empty());
    }
}
