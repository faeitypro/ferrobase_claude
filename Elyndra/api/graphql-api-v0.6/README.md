# graphql-api

API GraphQL en Rust, avec MySQL ou SQLite, HTTPS intégré, connexion par nom d'utilisateur / mot de passe et tokens. Un seul binaire, configuré par un fichier `.env`.

Fonctionne sur Linux (x86_64, 32 bits, ARM), Raspberry Pi (toutes versions), Windows et Docker.

## Démarrage rapide

```bash
cp .env.example .env        # adapte les valeurs si besoin
cargo run --release         # ou lance le binaire compilé
```

Au premier démarrage :
- les dossiers `data/`, `logs/` et `certs/` sont créés ;
- les tables sont créées automatiquement ;
- un certificat HTTPS auto-signé est généré si tu n'en fournis pas ;
- le compte `admin` est créé. Si `ADMIN_PASSWORD` est vide, un mot de passe aléatoire s'affiche une seule fois dans la console : note-le.

L'API écoute sur `https://localhost:8443/graphql`.

## Utilisation

Se connecter (token valable 24 h par défaut) :

```bash
curl -k https://localhost:8443/graphql -H 'Content-Type: application/json' \
  -d '{"query":"mutation { login(username:\"admin\", password:\"MOT_DE_PASSE\") { token expiresAt user { username role } } }"}'
```

Token qui n'expire jamais :

```graphql
mutation { login(username: "admin", password: "...", neverExpires: true) { token expiresAt } }
```

`expiresAt` vaut `null` pour un token sans expiration. Ce mode se désactive avec `ALLOW_NON_EXPIRING_TOKENS=false`.

Utiliser le token :

```bash
curl -k https://localhost:8443/graphql -H 'Content-Type: application/json' \
  -H 'Authorization: Bearer LE_TOKEN' \
  -d '{"query":"{ me { id username posts(limit: 2) { title createdAt } } }"}'
```

(`-k` accepte le certificat auto-signé ; retire-le avec un vrai certificat.)

### Version

Route publique (sans token) qui annonce la dernière version sortie :

```bash
curl -k https://localhost:8443/version
# {"latest":"1.6"}
```

La valeur vient de `LATEST_VERSION` dans le `.env` : change-la à chaque nouvelle version, puis redémarre l'API. Le chemin se règle avec `VERSION_PATH`. Le numéro du binaire lui-même s'affiche avec `graphql-api --version`.

### Schéma

Requêtes : `me`, `user(id)`, `users(limit, offset)` (permission `users:list`), `post(id)`, `posts(authorId, limit, offset)`.

Mutations : `login`, `logout`, `logoutAll`, `register` (si activée), `changePassword`, `createUser` (permission `users:manage`), `deleteUser` (`users:manage`), `createPost`, `updatePost`, `deletePost`.

Exemple de requête qui demande exactement les champs voulus :

```graphql
query {
  user(id: "ID_UTILISATEUR") {
    name
    email
    posts(limit: 2) { title createdAt }
  }
}
```

L'introspection est active par défaut : les outils comme Postman, Insomnia ou GraphiQL découvrent le schéma tout seuls. Mets `ENABLE_GRAPHIQL=true` pour avoir une page de test sur `/graphql` dans le navigateur (à éviter en production).

Les erreurs ont un code stable dans `extensions.code` : `UNAUTHENTICATED`, `FORBIDDEN`, `BAD_USER_INPUT`, `NOT_FOUND`, `USERNAME_TAKEN`, `TOO_MANY_ATTEMPTS`, `INTERNAL`.

## Système Factory

Le système factory permet de déclarer des entités métier (tables SQL) dans le code, sans écrire de SQL ni de resolver GraphQL à la main. Chaque entité déclarée dans `src/data.rs` est automatiquement :

- migrée (table `factory_<nom>` créée si elle n'existe pas) ;
- exposée en GraphQL (queries, mutations, types) ;
- exposée en REST (routes HTTP listées ci-dessous).

### Routes REST factory

Toutes les routes REST de factory suivent le schéma `/{entity}` ou `/{entity}/{id}`, où `{entity}` est le nom déclaré (ex. `client`). Un nom inconnu retourne `404`.

| Méthode | Route | Accès | Description |
|---|---|---|---|
| `GET` | `/{entity}` | selon `perms.read` | Retourne tous les enregistrements (tableau JSON) |
| `PATCH` | `/{entity}/{id}` | selon `perms.write` | Met à jour les champs fournis dans le corps JSON |
| `DELETE` | `/{entity}/{id}` | selon `perms.delete` | Supprime l'enregistrement |

Les permissions (`perms.read`, `perms.write`, `perms.delete`) sont définies sur chaque `EntityDef` dans `src/data.rs`. Si une permission est `None` (défaut), la route est publique. Si une permission est requise, l'en-tête `Authorization: Bearer <token>` est attendu ; en son absence : `401`, et en cas de permission insuffisante : `403`.

Exemple — lire tous les clients (public) :

```bash
curl -k https://localhost:8443/client
# [{"id":1,"nom":"Dupont","grade":"pro",...}, ...]
```

Exemple — mettre à jour un client (perm write requise) :

```bash
curl -k -X PATCH https://localhost:8443/client/1 \
  -H 'Content-Type: application/json' \
  -H 'Authorization: Bearer LE_TOKEN' \
  -d '{"nom": "Durand"}'
# {"id":1,"nom":"Durand","grade":"pro",...}
```

Exemple — supprimer un client (perm delete requise) :

```bash
curl -k -X DELETE https://localhost:8443/client/1 \
  -H 'Authorization: Bearer LE_TOKEN'
# {"deleted":true,"id":1}
```

### Routes de statut serveur

| Méthode | Route | Description |
|---|---|---|
| `PUT` | `/server` | Met à jour le statut. Corps : `{"status":"running"/"restarting"/"stopping"/"maintenance"}`. Retourne `{"status":"...","changed":true/false}`. |
| `GET` | `/server-status` | Retourne le statut courant. Limité à 10 req/min par IP. |

Le statut est gardé en mémoire. Si aucune mise à jour n'est reçue pendant **10 secondes**, il repasse automatiquement à `"stopped"`. Envoyer `"stopping"` passe immédiatement à `"stopped"` dans la réponse.

```bash
curl -k -X PUT https://localhost:8443/server \
  -H 'Content-Type: application/json' \
  -d '{"status":"running"}'
# {"status":"running","changed":true}

curl -k https://localhost:8443/server-status
# {"status":"running"}
```

## Rôles et permissions

Trois rôles sont fournis. Les rôles et leurs permissions sont définis dans **un seul fichier : `src/roles.rs`** (fabrique de rôles) : pour créer un rôle, ajoute une entrée dans `ROLES` avec son nom et la liste de ses permissions.

| Rôle | Permissions |
|---|---|
| `user` | voir les profils, lire les posts, gérer ses propres posts |
| `server` | tout ce que fait `user`, plus : modifier tous les posts, lister tous les comptes, obtenir un token sans expiration. **Aucune action d'administration** (créer ou supprimer des comptes) |
| `admin` | toutes les permissions |

Seuls les rôles `server` et `admin` peuvent demander un token sans expiration (permission `tokens:never_expire`). Le rôle d'un compte se change depuis le panel (effet immédiat, sans reconnexion). La requête `me { permissions }` liste les permissions de l'utilisateur connecté. Une permission manquante renvoie l'erreur `FORBIDDEN`.

## Clés serveur (pour ton serveur)

Deux façons d'identifier un compte de rôle `server`, sans expiration :

1. **Clé API** (recommandée) : dans le panel, onglet « Clés serveur », choisis le compte et crée la clé. Elle s'affiche une seule fois ; copie-la dans la configuration de ton serveur et envoie-la dans chaque requête : `Authorization: Bearer sk_...`. Aucun mot de passe ne circule, la clé se révoque en un clic.
2. **Login classique** : `login(username, password, neverExpires: true)` renvoie un token qui n'expire pas.

Crée d'abord le compte (onglet « Utilisateurs », rôle « Serveur »).

## Panel d'administration

Serveur web séparé de l'API, **accessible uniquement en local** : `http://127.0.0.1:39517` (port réglable avec `PANEL_PORT`). Connexion avec `PANEL_USERNAME` et `PANEL_PASSWORD` du `.env` (si le mot de passe est vide, un mot de passe aléatoire est affiché dans la console à chaque démarrage).

Onglets : vue d'ensemble, sessions, utilisateurs, clés serveur, requêtes, IP, routes, système.

Il affiche en direct (rafraîchi toutes les 2 secondes) : RAM et CPU du programme et de la machine (graphiques en pourcentage sur 3 minutes, valeurs exactes au survol), durée de fonctionnement, sessions ouvertes avec leur IP et leur dernière activité, utilisateurs, clés serveur, requêtes récentes (opération et champs demandés, jamais les mots de passe ni les tokens) et IP actives. Il permet de : créer des comptes, changer un rôle, déconnecter un utilisateur, révoquer une session, créer et révoquer des clés serveur, bloquer et débloquer des IP, **éteindre l'API**.

L'onglet « Routes » documente l'API : routes HTTP, opérations GraphQL avec leurs options (type, obligatoire, valeur par défaut), leur retour, la permission exigée, les codes d'erreur et un exemple à copier, puis les types, les codes d'erreur et les routes du panel. Cette liste est produite à partir du schéma réellement servi : elle suit automatiquement le code.

Protections : écoute sur 127.0.0.1 uniquement (une autre adresse est refusée au démarrage), mot de passe avec blocage après échecs, cookie de session `HttpOnly` et `SameSite=Strict`, protection contre le CSRF et le DNS-rebinding (en-têtes `X-Panel-Request` et `Host` vérifiés), en-têtes de sécurité (CSP stricte), aucune ressource externe chargée.

Accès depuis un autre poste : tunnel SSH (`ssh -L 39517:127.0.0.1:39517 utilisateur@serveur`) puis `http://127.0.0.1:39517` sur ton PC. Sous Docker, le port n'est publié que sur 127.0.0.1 de la machine hôte.

## Tests

```bash
cargo test            # 43 tests unitaires + 39 tests de bout en bout (lancent le vrai binaire)
bash tests/smoke.sh   # test rapide HTTPS + panel sur le binaire compilé
```

Voir `REVIEW.md` pour la relecture globale : bugs corrigés, risques restants et ce qui n'a pas pu être vérifié.

## Configuration (.env)

Tout se règle dans `.env` (modèle commenté : `.env.example`). Les variables d'environnement du système ont priorité sur le fichier.

| Groupe | Variables principales |
|---|---|
| Version | `LATEST_VERSION`, `VERSION_PATH` |
| Protections | `LOGIN_MAX_ATTEMPTS_PER_IP`, `LOGIN_MAX_ATTEMPTS_PER_ACCOUNT`, `RATE_LIMIT_PER_MINUTE`, `RATE_LIMIT_EXEMPT_IPS`, `REQUEST_TIMEOUT_SECONDS`, `HSTS_MAX_AGE_SECONDS` |
| Panel | `PANEL_ENABLED`, `PANEL_HOST`, `PANEL_PORT`, `PANEL_USERNAME`, `PANEL_PASSWORD`, `PANEL_SESSION_MINUTES`, `PANEL_LOGIN_MAX_ATTEMPTS`, `PANEL_LOCKOUT_SECONDS`, `PANEL_ALLOW_NON_LOCAL`, `PANEL_ALLOWED_HOSTS`, `REQUEST_LOG_SIZE` |
| Réseau | `HOST`, `PORT`, `TRUST_PROXY_HEADERS`, `CORS_ORIGINS`, `MAX_BODY_BYTES` |
| GraphQL | `GRAPHQL_PATH`, `ENABLE_GRAPHIQL`, `ENABLE_INTROSPECTION`, `QUERY_MAX_DEPTH`, `QUERY_MAX_COMPLEXITY`, `MAX_PAGE_SIZE` |
| HTTPS | `TLS_ENABLED`, `TLS_CERT_PATH`, `TLS_KEY_PATH`, `TLS_AUTO_SELF_SIGNED`, `TLS_SELF_SIGNED_NAMES` |
| Bases | `DB_AUTH_URL`, `DB_DATA_URL`, `DB_MAX_CONNECTIONS` |
| Comptes | `TOKEN_TTL_HOURS`, `ALLOW_NON_EXPIRING_TOKENS`, `ALLOW_REGISTRATION`, `PASSWORD_MIN_LENGTH`, `ADMIN_USERNAME`, `ADMIN_PASSWORD`, `LOGIN_MAX_ATTEMPTS`, `LOGIN_LOCKOUT_SECONDS` |
| Logs | `LOG_LEVEL`, `LOG_TO_FILE`, `LOG_DIR`, `LOG_MAX_FILES` |

## Bases de données

Le type est choisi par l'URL :

```
SQLite : sqlite://data/auth.db
MySQL  : mysql://utilisateur:motdepasse@127.0.0.1:3306/ma_base      (MariaDB compatible)
```

Deux bases distinctes sont possibles, de types différents si tu veux :

```
DB_AUTH_URL=mysql://api:secret@127.0.0.1:3306/api_auth     # utilisateurs et tokens
DB_DATA_URL=mysql://api:secret@127.0.0.1:3306/api_data     # données métier (posts)
```

Si `DB_DATA_URL` est vide, la base d'authentification sert pour tout. Les bases MySQL doivent exister (`CREATE DATABASE api_auth CHARACTER SET utf8mb4;`) ; les tables sont créées automatiquement. Pour ajouter tes propres tables, modifie `src/db.rs` (création) et `src/repo.rs` (requêtes), puis expose-les dans `src/schema.rs`.

Si un mot de passe MySQL contient des caractères spéciaux (`@`, `:`, `/`), encode-les en pourcentage (`@` devient `%40`).

## HTTPS

Avec `TLS_ENABLED=true`, l'API sert directement du HTTPS : les mots de passe et tokens ne circulent jamais en clair.

- Sans fichier de certificat et avec `TLS_AUTO_SELF_SIGNED=true`, un certificat auto-signé est généré (`certs/cert.pem`, `certs/key.pem`). Les clients doivent alors lui faire confiance manuellement, ce qui convient aux tests mais pas à de vrais clients.
- Pour un usage public, utilise un vrai certificat (par exemple Let's Encrypt avec un nom de domaine) et indique ses chemins dans `TLS_CERT_PATH` et `TLS_KEY_PATH`. Redémarre l'API après un renouvellement.
- Alternative : `TLS_ENABLED=false` derrière un reverse proxy HTTPS (Caddy, Nginx, Traefik) qui gère le certificat ; mets alors `TRUST_PROXY_HEADERS=true`.

Pense à ouvrir le port (`PORT`) dans le pare-feu et à le rediriger sur ta box pour l'accès depuis Internet.

## Sécurité

- Mots de passe hachés avec argon2id ; jamais stockés ni journalisés en clair.
- Tokens aléatoires de 256 bits, stockés hachés : une fuite de la base ne révèle aucun token utilisable. Révocables (`logout`, `logoutAll`) et supprimés automatiquement à l'expiration.
- Anti brute-force à trois niveaux (mémoire bornée) : par couple IP + compte (bloque l'attaquant sans verrouiller le vrai propriétaire), par IP (contre le « password spraying ») et par compte toutes IP confondues (attaques distribuées). Une connexion réussie ne remet à zéro que le compteur du couple. Le nombre de hachages Argon2 simultanés est plafonné.
- `TRUST_PROXY_HEADERS=true` seulement derrière un reverse proxy de confiance qui ajoute l'IP du client à `X-Forwarded-For` et si l'API n'est joignable que par lui.
- Limite de requêtes par IP (`RATE_LIMIT_PER_MINUTE`, désactivée par défaut, avec liste d'exemptions pour ton serveur) et durée maximale d'une requête (`REQUEST_TIMEOUT_SECONDS`).
- Un token sans expiration est pratique mais risqué s'il fuit : réserve-le aux services de confiance et révoque-le avec `logout`.
- Après le premier démarrage, retire `ADMIN_PASSWORD` du `.env` et ne publie jamais ce fichier.
- Le `.env` contient des secrets : droits restreints (`chmod 600 .env`).

## Logs

Console et fichiers journaliers `logs/graphql-api.AAAA-MM-JJ.log` (conservés `LOG_MAX_FILES` jours). Sont journalisés : démarrage, requêtes HTTP (statut et durée), connexions réussies ou refusées (nom et IP), déconnexions, changements de mot de passe, création et suppression de comptes, erreurs. Niveau réglable avec `LOG_LEVEL` (`debug` pour plus de détails).

## Compiler

Prérequis : Rust récent (https://rustup.rs) et un compilateur C (`build-essential` sous Linux, outils Visual Studio sous Windows).

```bash
cargo build --release
./target/release/graphql-api            # Windows : target\release\graphql-api.exe
```

Le binaire a besoin de son `.env` dans le dossier de lancement.

### Plateformes

| Cible | Cible Rust |
|---|---|
| Linux PC / serveur 64 bits | `x86_64-unknown-linux-musl` |
| Linux 32 bits | `i686-unknown-linux-musl` |
| Raspberry Pi 3/4/5 (OS 64 bits) | `aarch64-unknown-linux-musl` |
| Raspberry Pi 2/3/4/5 (OS 32 bits) | `armv7-unknown-linux-musleabihf` |
| Raspberry Pi Zero / 1 | `arm-unknown-linux-musleabihf` |
| Windows 64 bits | `x86_64-pc-windows-msvc` (ou `-gnu` en cross) |

Les binaires musl sont statiques : ils tournent sur n'importe quelle distribution Linux, sans dépendance. Pour tout compiler depuis Linux (Docker requis) : `cargo install cross --locked` puis `./scripts/build-cross.sh` ; les binaires arrivent dans `dist/`. Le workflow GitHub `.github/workflows/release.yml` fait la même chose automatiquement à chaque tag `vX.Y.Z`.

Sur un Raspberry Pi, tu peux aussi installer Rust et lancer directement `cargo build --release` (compter plusieurs minutes).

## Docker

```bash
cp .env.example .env
docker compose up -d --build
```

L'API est publiée sur le port `PORT` (8443 par défaut). Les dossiers `data/`, `logs/` et `certs/` sont montés en volumes. L'image est multi-architecture (amd64, arm64, armv7, armv6) :

```bash
docker buildx build --platform linux/amd64,linux/arm64,linux/arm/v7 -t graphql-api:latest .
```

MySQL fourni : `docker compose --profile mysql up -d`, avec dans `.env` :

```
DB_AUTH_URL=mysql://api:apipass@mysql:3306/api_auth
DB_DATA_URL=mysql://api:apipass@mysql:3306/api_data
```

Change `MYSQL_ROOT_PASSWORD` et `MYSQL_PASSWORD` (variables d'environnement lues par `docker-compose.yml`) avant toute mise en production. Le contrôle de santé de l'image (`graphql-api --healthcheck`) envoie une vraie requête sur `/health`, qui vérifie aussi les bases. Le conteneur tourne en lecture seule, sans privilèges, et attend que MySQL soit prêt (Docker Compose 2.20 ou plus).

## Sauvegardes

Sauvegarde régulièrement les bases (cron, Planificateur de tâches). Exemples :

```bash
# SQLite (peut se faire pendant que l'API tourne)
sqlite3 data/auth.db ".backup 'sauvegarde-auth.db'"
# MySQL / MariaDB
mysqldump --single-transaction -u utilisateur -p api_auth > sauvegarde-auth.sql
mysqldump --single-transaction -u utilisateur -p api_data > sauvegarde-data.sql
```

Garde aussi une copie du `.env` et du dossier `certs/` dans un endroit sûr.

## Lancer en service

Linux (systemd), exemple `/etc/systemd/system/graphql-api.service` :

```ini
[Unit]
Description=graphql-api
After=network-online.target

[Service]
WorkingDirectory=/opt/graphql-api
ExecStart=/opt/graphql-api/graphql-api
Restart=on-failure
User=api

[Install]
WantedBy=multi-user.target
```

puis `sudo systemctl enable --now graphql-api`. Sous Windows, utilise le Planificateur de tâches ou un outil comme NSSM avec le dossier de travail contenant le `.env`.

Endpoint de santé : `GET /health` (répond `ok`, ou `503` si une base est injoignable). Arrêt propre sur Ctrl+C et SIGTERM.

## Licence

Voir `EULA.md` (modèle à compléter avec le nom du titulaire).
