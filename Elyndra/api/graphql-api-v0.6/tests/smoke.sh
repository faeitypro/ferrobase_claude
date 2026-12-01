#!/usr/bin/env bash
# Test rapide d'un binaire déjà compilé : HTTPS (certificat auto-signé), login, panel, arrêt propre.
# Usage : tests/smoke.sh [chemin/du/binaire]    (défaut : target/release puis target/debug)
# Nécessite : bash, curl.
set -u
cd "$(dirname "$0")/.."
BIN="${1:-}"
if [ -z "$BIN" ]; then for c in target/release/graphql-api target/debug/graphql-api; do [ -x "$c" ] && BIN="$c" && break; done; fi
[ -x "$BIN" ] || { echo "Binaire introuvable : compile d'abord avec cargo build"; exit 2; }
BIN="$(cd "$(dirname "$BIN")" && pwd)/$(basename "$BIN")"

PORT=${SMOKE_PORT:-18943}; PPORT=${SMOKE_PANEL_PORT:-39943}
DIR="$(mktemp -d)"; trap 'kill "$PID" 2>/dev/null; rm -rf "$DIR"' EXIT
cd "$DIR"
export PORT PANEL_PORT=$PPORT HOST=127.0.0.1 TLS_ENABLED=true TLS_AUTO_SELF_SIGNED=true
export ADMIN_PASSWORD=SmokeAdmin123 PANEL_USERNAME=smoke PANEL_PASSWORD=SmokePanel123 LATEST_VERSION=9.9 LOG_LEVEL=warn
"$BIN" > out.log 2>&1 & PID=$!

FAIL=0
check() { # description, commande (évaluée), motif attendu dans la sortie
  local out; out="$(eval "$2" 2>&1)"
  if printf '%s' "$out" | grep -q -- "$3"; then echo "  ok   $1"; else echo "  FAIL $1  (obtenu : ${out:0:120})"; FAIL=1; fi
}
for _ in $(seq 1 60); do curl -sk --max-time 1 "https://127.0.0.1:$PORT/health" >/dev/null 2>&1 && break; sleep 0.5; done

API="https://127.0.0.1:$PORT"; PAN="http://127.0.0.1:$PPORT"; H='Content-Type: application/json'
echo "== HTTPS"
check "health en HTTPS"                    "curl -sk $API/health" "^ok$"
check "HTTP simple refusé sur le port TLS" "curl -s --max-time 3 http://127.0.0.1:$PORT/health; echo END" "^END$"
check "certificat auto-signé généré"       "ls certs" "cert.pem"
check "route /version"                     "curl -sk $API/version" '"latest":"9.9"'
check "en-tête HSTS"                       "curl -skI $API/health" "strict-transport-security"
check "healthcheck intégré (vraie requête HTTPS)" "\"$BIN\" --healthcheck; echo exit=\$?" "exit=0"
check "/health vérifie les bases"          "curl -sk -o /dev/null -w '%{http_code}' $API/health" "^200$"
echo "== Connexion"
TOKEN="$(curl -sk $API/graphql -H "$H" -d '{"query":"mutation { login(username:\"admin\", password:\"SmokeAdmin123\") { token } }"}' | sed -n 's/.*"token":"\([^"]*\)".*/\1/p')"
check "login renvoie un token"             "echo $TOKEN" "^[0-9a-f]\{64\}$"
check "requête authentifiée"               "curl -sk $API/graphql -H '$H' -H 'Authorization: Bearer $TOKEN' -d '{\"query\":\"{ me { username role } }\"}'" '"username":"admin"'
check "requête sans token refusée"         "curl -sk $API/graphql -H '$H' -d '{\"query\":\"{ me { id } }\"}'" "UNAUTHENTICATED"
echo "== Panel"
check "panel : état refusé sans session"   "curl -s -o /dev/null -w '%{http_code}' $PAN/api/state" "^401$"
curl -s -c jar -H "$H" -H 'X-Panel-Request: 1' -d '{"username":"smoke","password":"SmokePanel123"}' $PAN/api/login >/dev/null
check "panel : état avec session"          "curl -s -b jar $PAN/api/state" '"ram_bytes"'
check "panel : Host étranger refusé"       "curl -s -o /dev/null -w '%{http_code}' -H 'Host: evil.example' -b jar $PAN/api/state" "^403$"
echo "== Arrêt"
curl -s -b jar -H "$H" -H 'X-Panel-Request: 1' -d '{}' $PAN/api/shutdown >/dev/null
for _ in $(seq 1 40); do kill -0 "$PID" 2>/dev/null || break; sleep 0.5; done
if kill -0 "$PID" 2>/dev/null; then echo "  FAIL le processus tourne encore après l'arrêt"; FAIL=1; else echo "  ok   arrêt propre depuis le panel"; fi
[ $FAIL -eq 0 ] && echo "TOUS LES TESTS RAPIDES PASSENT" || { echo "ÉCHEC (voir $DIR/out.log)"; trap - EXIT; }
exit $FAIL
