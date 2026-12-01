#!/bin/sh
# Exécuté une seule fois à la création du volume MySQL : crée les deux bases et donne les droits à MYSQL_USER.
set -e
mysql -uroot -p"$MYSQL_ROOT_PASSWORD" <<SQL
CREATE DATABASE IF NOT EXISTS api_auth CHARACTER SET utf8mb4;
CREATE DATABASE IF NOT EXISTS api_data CHARACTER SET utf8mb4;
GRANT ALL PRIVILEGES ON api_auth.* TO '${MYSQL_USER}'@'%';
GRANT ALL PRIVILEGES ON api_data.* TO '${MYSQL_USER}'@'%';
FLUSH PRIVILEGES;
SQL
