# Changelog

Format basé sur [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/) ; versionnage [SemVer](https://semver.org/lang/fr/).

## [0.6.0] - 2026-12-01

### Ajouté
- **Système factory REST** : chaque entité déclarée dans `src/data.rs` expose automatiquement trois routes HTTP en plus du GraphQL :
  - `GET /{entity}` → retourne tous les enregistrements (tableau JSON) ; public si `perms.read` est `None`.
  - `PATCH /{entity}/{id}` → met à jour les champs fournis ; nécessite `perms.write` si définie.
  - `DELETE /{entity}/{id}` → supprime l'enregistrement ; nécessite `perms.delete` si définie.
  - Réponses d'erreur standard : `401` (token absent), `403` (permission insuffisante), `404` (entité ou id inconnu).
- **Route `PUT /server`** : met à jour le statut du serveur (`running`, `restarting`, `stopping`, `maintenance`). Retourne `{"status":"...","changed":true/false}`. Le statut `stopping` est immédiatement converti en `stopped`. Le statut expire automatiquement vers `stopped` après 10 secondes sans mise à jour.
- **Route `GET /server-status`** : retourne le statut courant ; limitée à 10 requêtes par minute par IP (`429` si dépassé).
- Log au démarrage de chaque entité factory enregistrée (nom, queries et mutations générés).

## [0.5.0] - 2026-12-01

### Ajouté
- Panel : nouvel onglet « Routes ». Il liste les routes HTTP (méthode, chemin, accès, en-têtes, corps, réponse, exemple pour le terminal), toutes les opérations GraphQL avec leurs options (nom, type, obligatoire ou non, valeur par défaut), leur retour, la permission exigée, les codes d'erreur possibles et un exemple de requête, puis les types de retour et d'entrée, les codes d'erreur et les routes du panel. Un champ de recherche filtre l'ensemble.
- La liste est produite à partir du schéma GraphQL réellement servi : elle ne peut pas se désynchroniser du code. Un test vérifie que chaque opération du schéma est documentée, et réciproquement.
- Route `GET /api/routes` du panel (session requise), nouveau module `src/apidoc.rs`.

## [0.4.1] - 2026-11-06

### Modifié
- Panel : les graphiques affichent maintenant des pourcentages. Trois graphiques sur 3 minutes d'historique : RAM du programme (en % de la RAM de la machine), RAM utilisée sur la machine, CPU (programme et machine). Chacun a un axe vertical en %, une grille, un axe du temps, une légende avec la valeur actuelle et, au survol, les valeurs exactes de chaque instant. Les cartes du haut indiquent aussi les pourcentages.

### Corrigé
- Panel : le petit décalage des boutons « Déconnecter » / « Supprimer » (un attribut `style` bloqué par la politique de sécurité du panel) passe par une classe CSS.

## [0.4.0] - 2026-11-06

Corrections issues d'une review externe, vérifiées une par une (voir `REVIEW.md`).

### Sécurité
- Anti brute-force à trois niveaux : par couple (IP, compte), par IP et par compte. Le vrai propriétaire d'un compte n'est plus verrouillé par un attaquant situé ailleurs, et le « password spraying » depuis une IP est stoppé. Nouvelles variables `LOGIN_MAX_ATTEMPTS_PER_IP` et `LOGIN_MAX_ATTEMPTS_PER_ACCOUNT`.
- Mémoire bornée sous attaque : compteurs plafonnés à 20 000 entrées, clés tronquées à 64 caractères, purge horaire.
- Nombre de hachages Argon2 simultanés plafonné (protège le CPU et la RAM d'une petite machine).
- Permission dédiée `tokens:never_expire` (rôles `server` et `admin`) : un simple utilisateur ne peut plus demander de token sans expiration.
- `ADMIN_PASSWORD`, `ADMIN_USERNAME` et `PANEL_PASSWORD` (10 caractères minimum) sont validés au démarrage.
- Limite de requêtes par IP (`RATE_LIMIT_PER_MINUTE`, désactivée par défaut, `RATE_LIMIT_EXEMPT_IPS`) et durée maximale d'une requête (`REQUEST_TIMEOUT_SECONDS`).

### Corrigé
- Suppression d'un compte : une seule transaction quand les données sont dans la même base ; avec deux bases, les posts sont supprimés d'abord (une erreur laisse un compte intact et l'opération peut être relancée, sans posts orphelins).
- Mise à jour d'un post : seuls les champs fournis sont modifiés (deux modifications simultanées ne s'écrasent plus).
- `posts { author }` ne fait plus une requête SQL par post (DataLoader).
- Les bornes de tous les réglages numériques sont vérifiées (profondeur, complexité, taille de requête, connexions, durées...).
- `LOG_LEVEL` invalide : erreur claire au lieu d'un retour silencieux à `info`.
- `--version` ne dépend plus du `.env`. `--healthcheck` envoie une vraie requête sur `/health` (HTTPS compris) ; `/health` vérifie les bases (503 sinon).
- Démarrage simultané de deux instances : plus d'erreur à la création du compte administrateur.
- Le schéma d'URL de base est insensible à la casse (`SQLITE://` créait une base en mémoire).
- Écriture atomique du certificat auto-signé (pas de fichier tronqué en cas d'interruption).
- Clés étrangères réelles (`tokens` et `api_keys` vers `users`, suppression en cascade) pour les nouvelles bases.
- `HSTS_MAX_AGE_SECONDS` réglable (0 = désactivé).
- Docker : le MySQL fourni a un contrôle de santé et l'API l'attend, identifiants lus dans l'environnement, conteneur en lecture seule sans privilèges.

### Ajouté
- 74 tests (37 unitaires, 37 de bout en bout), section « Sauvegardes » du README.

## [0.3.0] - 2026-11-06

### Ajouté
- Rôles et permissions : fabrique de rôles dans `src/roles.rs` (`user`, `server`, `admin`), permissions vérifiées sur chaque requête et mutation, champ GraphQL `permissions`.
- Rôle `server` : accès à toutes les données, aucune action d'administration via l'API.
- Clés serveur (`sk_...`) créées depuis le panel : sans mot de passe, sans expiration, révocables, rattachées à un compte. Le login avec `neverExpires` reste disponible.
- Panel d'administration web local (127.0.0.1, port `PANEL_PORT`) protégé par identifiant et mot de passe : RAM/CPU, sessions et IP en direct, utilisateurs et rôles, clés serveur, requêtes récentes, blocage d'IP, révocation de sessions, arrêt de l'API.
- Blocage d'IP persistant (table `ip_bans`), appliqué à toute l'API.
- Tests : 30 tests unitaires, 27 tests de bout en bout (dont MySQL en option), `tests/smoke.sh` (HTTPS), CI GitHub.
- `REVIEW.md` : relecture globale, correctifs et risques restants.

### Corrigé
- `X-Forwarded-For` : l'IP est maintenant la dernière entrée valide (celle ajoutée par le proxy) ; la première pouvait être forgée par le client pour contourner un blocage d'IP.
- Les IPv4 reçues sur une socket IPv6 (`::ffff:a.b.c.d`) sont normalisées : blocages et statistiques fonctionnent avec `HOST=::`.
- Le Dockerfile ne copiait pas le dossier du panel (compilation impossible) ; les volumes Docker sont nommés pour éviter les erreurs de droits d'écriture.
- Collision de chemins `GRAPHQL_PATH` / `VERSION_PATH` / `/health` détectée au démarrage au lieu d'un plantage ; `TOKEN_TTL_HOURS` borné (débordement).

 - 2026-11-06

### Ajouté
- Route publique `GET /version` (chemin réglable avec `VERSION_PATH`) qui renvoie la dernière version sortie, lue dans `LATEST_VERSION` du `.env` : `{"latest":"1.6"}`.
- `LATEST_VERSION` apparaît aussi dans les logs au démarrage.

### Corrigé
- Un fichier `.env` mal formé était ignoré en silence ; l'API refuse maintenant de démarrer et indique la ligne en cause.

## [0.1.0] - 2026-11-05

### Ajouté
- API GraphQL en Rust (axum + async-graphql) sur un point d'entrée unique (`/graphql` par défaut).
- Bases de données MySQL/MariaDB ou SQLite, choisies par l'URL dans le `.env` ; deux bases distinctes possibles (authentification / données).
- Authentification : login par nom d'utilisateur et mot de passe (argon2id), tokens opaques stockés hachés (SHA-256), expiration par défaut de 24 h, option `neverExpires` pour un token sans expiration.
- Rôles `user` et `admin`, création de comptes par un administrateur, inscription publique optionnelle.
- Protection anti brute-force sur le login, limites de profondeur et de complexité des requêtes, taille maximale des requêtes et des listes.
- HTTPS intégré (rustls) avec génération automatique d'un certificat auto-signé si aucun certificat n'est fourni.
- Configuration complète via le fichier `.env` (réseau, TLS, bases, tokens, logs, limites).
- Logs console et fichiers journaliers rotatifs (dossier `logs/`), journal des connexions et actions sensibles.
- Dockerfile multi-architecture, `docker-compose.yml` (avec profil MySQL optionnel), healthcheck intégré.
- Scripts et workflow de compilation pour Linux (x86_64, i686, aarch64, armv7, armv6 / Raspberry Pi) et Windows.
- Documents : README, CHANGELOG, EULA.
