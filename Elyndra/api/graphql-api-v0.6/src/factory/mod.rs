pub mod builder;
pub mod def;
mod migrate;

pub use def::{EntityDef, FieldDef, FieldKind, PermRules};
pub use migrate::run_migrations;

use crate::db::Db;
use serde_json::{Map, Value as JVal};

pub async fn fetch_all_rows(table: &str, db: &Db) -> anyhow::Result<Vec<Map<String, JVal>>> {
    builder::fetch_all(table, db).await
}

pub async fn update_row_rest(
    entity: &EntityDef,
    db: &Db,
    id: i64,
    body: Map<String, JVal>,
) -> anyhow::Result<Option<Map<String, JVal>>> {
    builder::update_row_rest(entity, db, id, body).await
}

pub async fn delete_row_rest(entity: &EntityDef, db: &Db, id: i64) -> anyhow::Result<bool> {
    builder::delete_row_rest(entity, db, id).await
}
