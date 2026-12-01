# Relecture globale (version 0.4.0)

Méthode : lecture du code, puis 74 tests automatiques (37 unitaires + 37 de bout en bout qui lancent le vrai binaire, dont MySQL réel) et un test rapide HTTPS (`tests/smoke.sh`). Chaque correctif est couvert par un test.

## Analyse de la review externe

La review externe a été faite sans pouvoir compiler et sur une ancienne version du projet : plusieurs de ses constats étaient déjà obsolètes ou inexacts. Chaque point a été vérifié dans le code.

| Constat de la review | Verdict | Suite donnée |
|---|---|---|
| Anti brute-force uniquement par compte (un attaquant peut verrouiller une victime) | Vrai | Corrigé : compteurs par couple IP + compte, par IP et par compte |
| Table des compteurs sans limite de taille | Vrai | Corrigé : plafond de 20 000 entrées, clés tronquées, purge horaire, test de charge |
| Suppression d'un compte sur deux bases sans transaction | Vrai | Corrigé : transaction si même base ; sinon posts d'abord, opération relançable. Pas de transaction distribuée possible entre deux bases |
| `ADMIN_PASSWORD` non validé | Vrai | Corrigé (validation au démarrage, `PANEL_PASSWORD` 10 caractères minimum) |
| Paramètres numériques sans bornes | Vrai | Corrigé : bornes explicites avec message clair |
| `TRUST_PROXY_HEADERS` lit la première entrée de `X-Forwarded-For` | Vrai en 0.2.0 | Corrigé en 0.3.0 : dernière entrée valide |
| Problème N+1 | Partiel | `posts { author }` corrigé (DataLoader). `users { posts }` fait toujours une requête par utilisateur (limite et décalage propres à chaque utilisateur), borné par `MAX_PAGE_SIZE` |
| Pagination par curseur | Amélioration | Non faite (la pagination par décalage reste bornée) |
| Mise à jour concurrente d'un post | Vrai | Corrigé : mise à jour des seuls champs fournis. Pas de versionnement optimiste |
| Gestion des tokens : sessions, révocation | Faux (obsolète) | Existe dans le panel (sessions, IP, dernière activité, révocation). Non fait : identification de l'appareil |
| `ALLOW_NON_EXPIRING_TOKENS=true` trop permissif | Vrai | Corrigé autrement : le défaut reste `true` (ton serveur en a besoin), mais seule la permission `tokens:never_expire` (rôles serveur et admin) permet d'en obtenir |
| Pas de limite de requêtes, de délai, de limite par mutation | Partiel | Ajoutés : limite par IP (désactivée par défaut, exemptions) et délai maximal. Pas de limite propre à chaque mutation |
| Healthcheck Docker = simple port ouvert | Vrai | Corrigé : vraie requête `/health` (HTTPS compris), qui vérifie les bases |
| `--version` dépend du `.env` | Vrai | Corrigé |
| Course à la création de l'admin (plusieurs instances) | Vrai | Corrigé |
| Écriture non atomique du certificat | Vrai | Corrigé (fichier temporaire puis renommage) |
| HSTS gênant avec un certificat auto-signé | Partiel | Les navigateurs ignorent HSTS sur un certificat non fiable ; rendu réglable (`HSTS_MAX_AGE_SECONDS`, 0 = désactivé) |
| Chemins de routes identiques | Déjà corrigé en 0.3.0 | Test présent |
| Schéma d'URL de base insensible à la casse mal géré | Vrai | Corrigé (`SQLITE://` créait une base en mémoire) |
| `PRAGMA foreign_keys` sans aucune clé étrangère | Vrai | Clés étrangères ajoutées (`tokens`, `api_keys`) pour les nouvelles bases |
| `LOG_LEVEL` invalide remplacé silencieusement | Vrai | Corrigé : erreur claire |
| Commentaire `TOKEN_TTL_HOURS=0` trompeur | Vrai | Précisé |
| Docker : attente de MySQL, identifiants codés en dur, lecture seule, ressources | Vrai | Corrigé (contrôle de santé, variables d'environnement, lecture seule, limites en option commentée) |
| « Aucun test » | Faux | 74 tests |
| « Seulement deux rôles » | Faux | Trois rôles avec permissions (`src/roles.rs`) |
| « Il manque une administration » | Faux | Panel web local ; volontairement pas via GraphQL (accès local uniquement) |
| Migrations versionnées, métriques Prometheus, journal d'audit en base, sauvegardes automatiques, permissions éditables dans le panel, réorganisation en dossiers | Fonctionnalités | Non faites (hors correction de bugs). Les sauvegardes sont documentées (README). Les actions sensibles sont déjà dans les fichiers de logs |

## Risques restants

- **Panel en HTTP** : acceptable car limité à 127.0.0.1, mais tout processus local de la machine peut tenter de s'y connecter (mot de passe de 10 caractères minimum, blocage après échecs). Sous Docker, d'autres conteneurs du même réseau peuvent atteindre le port interne : le mot de passe reste la protection.
- **Blocage par compte à seuil élevé** (`LOGIN_MAX_ATTEMPTS_PER_ACCOUNT`, 50 par défaut) : une attaque distribuée de plus de 50 échecs peut encore verrouiller un compte quelques minutes. Le compte serveur n'est pas concerné s'il utilise une clé.
- **Activité en mémoire** : l'historique de requêtes et les IP des sessions sont perdus au redémarrage (les blocages d'IP, eux, sont conservés).
- **Migrations** : les tables sont créées avec `CREATE TABLE IF NOT EXISTS`. Les bases existantes ne reçoivent pas les nouvelles clés étrangères, et ajouter une colonne plus tard demandera de vraies migrations. Avec le pilote générique (`sqlx::Any`), évite les colonnes booléennes, dates ou décimales.
- **Suppression entre deux bases** : sans transaction distribuée, une panne entre les deux étapes laisse un compte sans ses posts (jamais l'inverse) ; l'erreur est journalisée et l'opération se relance.
- **Limite de requêtes par IP désactivée par défaut** : activée sans précaution derrière un proxy (sans `TRUST_PROXY_HEADERS`), elle limiterait tous les clients ensemble.
- **SQLite** : un seul écrivain à la fois. Pour de fortes écritures concurrentes, préfère MySQL.
- **Certificat TLS** : rechargé uniquement au redémarrage.

## Ce qui n'a pas pu être vérifié

- L'**interface du panel dans un navigateur** : le JavaScript est vérifié (syntaxe), la page est rendue dans un DOM simulé (onglets, onglet « Routes », filtre) et toutes ses routes sont testées en HTTP, mais je n'ai pas pu l'ouvrir dans un vrai navigateur : la mise en page (CSS) reste à vérifier à l'œil.
- La **construction de l'image Docker**, le **docker-compose** (lecture seule, dépendance à MySQL) et la **compilation croisée** (Raspberry Pi, Windows) : fichiers fournis mais non exécutés ici.
- La **compilation release** de la 0.4.0 (le workflow GitHub s'en charge) et l'exécution sous **Windows**.

## Lancer les tests

```bash
cargo test                 # 43 unitaires + 39 de bout en bout (le binaire est lancé pour de vrai)
cargo test --release       # idem, plus rapide
bash tests/smoke.sh        # test rapide HTTPS + panel + healthcheck sur le binaire compilé
# test MySQL (deux bases VIDES) :
TEST_MYSQL_AUTH_URL=mysql://api:motdepasse@127.0.0.1:3306/api_auth \
TEST_MYSQL_DATA_URL=mysql://api:motdepasse@127.0.0.1:3306/api_data cargo test --test e2e mysql
```
