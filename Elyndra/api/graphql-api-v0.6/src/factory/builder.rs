//! Construit les types et resolvers GraphQL dynamiques pour chaque EntityDef.

use super::def::{EntityDef, FieldDef, FieldKind, PermRules};
use crate::{
    auth::{self, Viewer},
    db::Db,
    roles::Permission,
    schema::Dbs,
};
use async_graphql::{
    dynamic::{
        self, Field, FieldFuture, FieldValue, InputObject, InputValue, Object, SchemaBuilder,
        TypeRef,
    },
    ErrorExtensions, Value,
};
use serde_json::{Map, Value as JVal};
use std::sync::Arc;

type Row = Map<String, JVal>;

// ── helpers de permission ────────────────────────────────────────────────────

fn check_perm(ctx: &dynamic::ResolverContext<'_>, perm: &Option<Permission>) -> async_graphql::Result<()> {
    let Some(p) = perm else { return Ok(()) };
    let viewer = ctx.data_unchecked::<Viewer>();
    match &viewer.0 {
        None => Err(async_graphql::Error::new("Authentication required")
            .extend_with(|_, e| e.set("code", "UNAUTHENTICATED"))),
        Some(u) if u.can(*p) => Ok(()),
        _ => Err(async_graphql::Error::new(format!("Missing permission: {}", p.as_str()))
            .extend_with(|_, e| e.set("code", "FORBIDDEN"))),
    }
}


fn is_admin(ctx: &dynamic::ResolverContext<'_>) -> bool {
    ctx.data_unchecked::<Viewer>()
        .0
        .as_ref()
        .map_or(false, |u| u.can(Permission::UsersManage))
}

fn iso(ts: i64) -> String {
    crate::schema::iso(ts)
}

// ── helpers SQL ──────────────────────────────────────────────────────────────

async fn row_to_map(table: &str, db: &Db, id: i64) -> anyhow::Result<Option<Row>> {
    let sql = match db.kind {
        crate::db::Kind::MySql => format!("SELECT * FROM `{}` WHERE `id` = ?", table),
        crate::db::Kind::Sqlite => format!("SELECT * FROM \"{}\" WHERE \"id\" = ?", table),
    };
    let row = sqlx::query(&sql)
        .bind(id)
        .fetch_optional(&db.pool)
        .await?;
    Ok(row.map(|r| any_row_to_map(&r)))
}

async fn rows_to_map(table: &str, db: &Db, limit: i64, offset: i64) -> anyhow::Result<Vec<Row>> {
    let sql = match db.kind {
        crate::db::Kind::MySql => format!(
            "SELECT * FROM `{}` ORDER BY `id` DESC LIMIT ? OFFSET ?",
            table
        ),
        crate::db::Kind::Sqlite => format!(
            "SELECT * FROM \"{}\" ORDER BY \"id\" DESC LIMIT ? OFFSET ?",
            table
        ),
    };
    let rows = sqlx::query(&sql)
        .bind(limit)
        .bind(offset)
        .fetch_all(&db.pool)
        .await?;
    Ok(rows.iter().map(any_row_to_map).collect())
}

fn any_row_to_map(row: &sqlx::any::AnyRow) -> Row {
    use sqlx::{Column, Row as _, TypeInfo};
    let mut map = Map::new();
    for col in row.columns() {
        let name = col.name().to_string();
        let type_name = col.type_info().name().to_lowercase();
        let val: JVal = if type_name.contains("int") || type_name == "integer" {
            match row.try_get::<i64, _>(col.ordinal()) {
                Ok(v) => JVal::from(v),
                Err(_) => JVal::Null,
            }
        } else if type_name.contains("real") || type_name.contains("double") || type_name.contains("float") {
            match row.try_get::<f64, _>(col.ordinal()) {
                Ok(v) => JVal::from(v),
                Err(_) => JVal::Null,
            }
        } else if type_name.contains("bool") || type_name.contains("tinyint") {
            match row.try_get::<bool, _>(col.ordinal()) {
                Ok(v) => JVal::from(v),
                Err(_) => match row.try_get::<i64, _>(col.ordinal()) {
                    Ok(v) => JVal::from(v != 0),
                    Err(_) => JVal::Null,
                },
            }
        } else {
            match row.try_get::<Option<String>, _>(col.ordinal()) {
                Ok(Some(v)) => JVal::String(v),
                _ => JVal::Null,
            }
        };
        map.insert(name, val);
    }
    map
}

async fn insert_row(entity: &EntityDef, db: &Db, values: &[(String, JVal)]) -> anyhow::Result<Row> {
    let table = entity.table_name();
    let now = auth::now();
    let mut col_names: Vec<String> = values.iter().map(|(k, _)| k.clone()).collect();
    col_names.push("created_at".into());
    col_names.push("updated_at".into());

    let placeholders: Vec<&str> = col_names.iter().map(|_| "?").collect();

    let (q_cols, q_phs) = match db.kind {
        crate::db::Kind::MySql => (
            col_names.iter().map(|c| format!("`{}`", c)).collect::<Vec<_>>().join(", "),
            placeholders.join(", "),
        ),
        crate::db::Kind::Sqlite => (
            col_names.iter().map(|c| format!("\"{}\"", c)).collect::<Vec<_>>().join(", "),
            placeholders.join(", "),
        ),
    };

    let sql = match db.kind {
        crate::db::Kind::MySql => format!("INSERT INTO `{}` ({}) VALUES ({})", table, q_cols, q_phs),
        crate::db::Kind::Sqlite => format!("INSERT INTO \"{}\" ({}) VALUES ({})", table, q_cols, q_phs),
    };

    let mut q = sqlx::query(&sql);
    for (_, v) in values {
        q = bind_json(q, v);
    }
    q = q.bind(now).bind(now);

    let res = q.execute(&db.pool).await?;
    let new_id = res.last_insert_id().unwrap_or(0);
    row_to_map(&table, db, new_id).await?.ok_or_else(|| anyhow::anyhow!("ligne insérée introuvable"))
}

async fn update_row(entity: &EntityDef, db: &Db, id: i64, values: &[(String, JVal)]) -> anyhow::Result<Row> {
    if values.is_empty() {
        return row_to_map(&entity.table_name(), db, id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("not found"));
    }
    let table = entity.table_name();
    let now = auth::now();

    let set_clauses: Vec<String> = values
        .iter()
        .map(|(k, _)| match db.kind {
            crate::db::Kind::MySql => format!("`{}` = ?", k),
            crate::db::Kind::Sqlite => format!("\"{}\" = ?", k),
        })
        .chain(std::iter::once(match db.kind {
            crate::db::Kind::MySql => "`updated_at` = ?".into(),
            crate::db::Kind::Sqlite => "\"updated_at\" = ?".into(),
        }))
        .collect();

    let sql = match db.kind {
        crate::db::Kind::MySql => format!("UPDATE `{}` SET {} WHERE `id` = ?", table, set_clauses.join(", ")),
        crate::db::Kind::Sqlite => format!("UPDATE \"{}\" SET {} WHERE \"id\" = ?", table, set_clauses.join(", ")),
    };

    let mut q = sqlx::query(&sql);
    for (_, v) in values {
        q = bind_json(q, v);
    }
    q = q.bind(now).bind(id);
    q.execute(&db.pool).await?;
    row_to_map(&table, db, id).await?.ok_or_else(|| anyhow::anyhow!("not found"))
}

async fn delete_row(entity: &EntityDef, db: &Db, id: i64) -> anyhow::Result<bool> {
    let table = entity.table_name();
    let sql = match db.kind {
        crate::db::Kind::MySql => format!("DELETE FROM `{}` WHERE `id` = ?", table),
        crate::db::Kind::Sqlite => format!("DELETE FROM \"{}\" WHERE \"id\" = ?", table),
    };
    let res = sqlx::query(&sql).bind(id).execute(&db.pool).await?;
    Ok(res.rows_affected() > 0)
}

fn bind_json<'q>(
    q: sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>>,
    v: &'q JVal,
) -> sqlx::query::Query<'q, sqlx::Any, sqlx::any::AnyArguments<'q>> {
    match v {
        JVal::Null => q.bind(None::<String>),
        JVal::Bool(b) => q.bind(*b as i64),
        JVal::Number(n) => {
            if let Some(i) = n.as_i64() {
                q.bind(i)
            } else if let Some(f) = n.as_f64() {
                q.bind(f.to_string())
            } else {
                q.bind(None::<String>)
            }
        }
        JVal::String(s) => q.bind(s.clone()),
        _ => q.bind(None::<String>),
    }
}

// ── extraction valeur depuis Map ─────────────────────────────────────────────

fn get_field(row: &Row, field: &FieldDef) -> FieldValue<'static> {
    let v = row.get(&field.name).cloned().unwrap_or(JVal::Null);
    json_to_field_value(&v, field)
}

fn json_to_field_value(v: &JVal, field: &FieldDef) -> FieldValue<'static> {
    match (&field.kind, v) {
        (_, JVal::Null) => FieldValue::NULL,
        (FieldKind::IntPk | FieldKind::Int | FieldKind::BigInt, JVal::Number(n)) => {
            FieldValue::value(Value::from(n.as_i64().unwrap_or(0)))
        }
        (FieldKind::Boolean, _) => {
            let b = match v {
                JVal::Bool(b) => *b,
                JVal::Number(n) => n.as_i64().unwrap_or(0) != 0,
                _ => false,
            };
            FieldValue::value(Value::from(b))
        }
        (FieldKind::Float, JVal::Number(n)) => {
            FieldValue::value(Value::from(n.as_f64().unwrap_or(0.0)))
        }
        (FieldKind::Datetime, JVal::Number(n)) => {
            FieldValue::value(Value::from(iso(n.as_i64().unwrap_or(0))))
        }
        (FieldKind::Datetime, JVal::String(s)) => FieldValue::value(Value::from(s.clone())),
        _ => match v {
            JVal::String(s) => FieldValue::value(Value::from(s.clone())),
            JVal::Number(n) => FieldValue::value(Value::from(n.as_i64().unwrap_or(0))),
            _ => FieldValue::NULL,
        },
    }
}

fn get_ts(row: &Row, col: &str) -> Option<String> {
    match row.get(col) {
        Some(JVal::Number(n)) => Some(iso(n.as_i64().unwrap_or(0))),
        _ => None,
    }
}

// ── extraction valeur depuis InputValue ─────────────────────────────────────

fn input_to_json(v: &Value) -> JVal {
    match v {
        Value::Null => JVal::Null,
        Value::Boolean(b) => JVal::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                JVal::Number(i.into())
            } else {
                JVal::from(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => JVal::String(s.clone()),
        _ => JVal::Null,
    }
}

/// Met à jour une ligne via REST (PATCH). Seuls les champs présents dans `body` sont modifiés.
/// Retourne `None` si la ligne n'existe pas après la mise à jour (id introuvable).
pub async fn update_row_rest(
    entity: &EntityDef,
    db: &Db,
    id: i64,
    body: Map<String, JVal>,
) -> anyhow::Result<Option<Row>> {
    // Filtre : seuls les champs déclarés dans l'entité (hors pk)
    let mut vals: Vec<(String, JVal)> = Vec::new();
    for field in entity.input_fields() {
        if let Some(v) = body.get(&field.name) {
            vals.push((field.name.clone(), v.clone()));
        }
    }
    if vals.is_empty() && body.is_empty() {
        // body vide → renvoie la ligne telle quelle
        return row_to_map(&entity.table_name(), db, id).await;
    }
    if vals.is_empty() {
        // aucun champ reconnu
        return Ok(None);
    }
    let row = update_row(entity, db, id, &vals).await?;
    Ok(Some(row))
}

/// Supprime une ligne via REST (DELETE). Retourne true si la ligne existait.
pub async fn delete_row_rest(entity: &EntityDef, db: &Db, id: i64) -> anyhow::Result<bool> {
    delete_row(entity, db, id).await
}

/// Récupère toutes les lignes d'une table factory (sans pagination). Usage REST.
pub async fn fetch_all(table: &str, db: &Db) -> anyhow::Result<Vec<Row>> {
    let sql = match db.kind {
        crate::db::Kind::MySql => format!("SELECT * FROM `{}` ORDER BY `id` DESC", table),
        crate::db::Kind::Sqlite => format!("SELECT * FROM \"{}\" ORDER BY \"id\" DESC", table),
    };
    let rows = sqlx::query(&sql).fetch_all(&db.pool).await?;
    Ok(rows.iter().map(any_row_to_map).collect())
}

// ── inscription dans le schéma ───────────────────────────────────────────────

/// Enregistre tous les types et resolvers pour une entité dans le schéma.
pub fn register_entity(
    mut sb: SchemaBuilder,
    entity: &EntityDef,
    query: Object,
    mutation: Object,
) -> (SchemaBuilder, Object, Object) {
    let type_name = entity.type_name();

    // 1. Enum types
    for field in &entity.fields {
        if let FieldKind::Enum(variants) = &field.kind {
            let enum_name = field.enum_type_name(&entity.name).unwrap();
            let mut e = dynamic::Enum::new(&enum_name);
            for v in variants {
                e = e.item(dynamic::EnumItem::new(v));
            }
            sb = sb.register(e);
        }
    }

    // 2. Output type
    let entity_arc = Arc::new(entity.clone());
    let ent = entity_arc.clone();
    let mut obj = Object::new(&type_name);
    for field in &entity.fields {
        let fname = field.name.clone();
        let fkind = field.kind.clone();
        let gql_name = field.gql_name();
        let type_ref = if field.is_pk() {
            TypeRef::named_nn(TypeRef::INT)
        } else if let Some(en) = field.enum_type_name(&entity.name) {
            if field.required {
                TypeRef::named_nn(en)
            } else {
                TypeRef::named(en)
            }
        } else {
            let scalar = match &fkind {
                FieldKind::Boolean => TypeRef::BOOLEAN,
                FieldKind::Float => TypeRef::FLOAT,
                FieldKind::Int | FieldKind::BigInt => TypeRef::INT,
                _ => TypeRef::STRING,
            };
            if field.required {
                TypeRef::named_nn(scalar)
            } else {
                TypeRef::named(scalar)
            }
        };
        obj = obj.field(Field::new(gql_name, type_ref, move |ctx| {
            let fname = fname.clone();
            let fkind = fkind.clone();
            FieldFuture::new(async move {
                let row: &Arc<Row> = ctx.parent_value.try_downcast_ref()?;
                let v = row.get(&fname).cloned().unwrap_or(JVal::Null);
                let fdef = FieldDef { name: fname, kind: fkind, required: false };
                Ok(Some(json_to_field_value(&v, &fdef)))
            })
        }));
    }
    // createdAt / updatedAt : visibles admins seulement
    obj = obj.field(Field::new("createdAt", TypeRef::named(TypeRef::STRING), |ctx| {
        FieldFuture::new(async move {
            if !is_admin(&ctx) {
                return Ok(Some(FieldValue::NULL));
            }
            let row: &Arc<Row> = ctx.parent_value.try_downcast_ref()?;
            Ok(Some(match get_ts(row, "created_at") {
                Some(s) => FieldValue::value(Value::from(s)),
                None => FieldValue::NULL,
            }))
        })
    }));
    obj = obj.field(Field::new("updatedAt", TypeRef::named(TypeRef::STRING), |ctx| {
        FieldFuture::new(async move {
            if !is_admin(&ctx) {
                return Ok(Some(FieldValue::NULL));
            }
            let row: &Arc<Row> = ctx.parent_value.try_downcast_ref()?;
            Ok(Some(match get_ts(row, "updated_at") {
                Some(s) => FieldValue::value(Value::from(s)),
                None => FieldValue::NULL,
            }))
        })
    }));
    sb = sb.register(obj);

    // 3. CreateInput
    let create_input_name = format!("Create{}Input", type_name);
    let mut ci = InputObject::new(&create_input_name);
    for field in ent.input_fields() {
        let gql_name = field.gql_name();
        let tr = input_type_ref(field, &ent.name, field.required);
        ci = ci.field(InputValue::new(gql_name, tr));
    }
    sb = sb.register(ci);

    // 4. UpdateInput
    let update_input_name = format!("Update{}Input", type_name);
    let mut ui = InputObject::new(&update_input_name);
    for field in ent.input_fields() {
        let gql_name = field.gql_name();
        let tr = input_type_ref(field, &ent.name, false); // toujours optionnel
        ui = ui.field(InputValue::new(gql_name, tr));
    }
    sb = sb.register(ui);

    // 5. Query fields
    let ent2 = ent.clone();
    let ent3 = ent.clone();
    let type_name2 = type_name.clone();
    let type_name3 = type_name.clone();
    let perms = ent.perms.clone();
    let perms2 = ent.perms.clone();

    let singular = entity.name.clone();
    let plural = format!("{}s", entity.name);

    let query = query
        .field(
            Field::new(&singular, TypeRef::named(&type_name2), move |ctx| {
                let ent = ent2.clone();
                let perm = perms.read.clone();
                FieldFuture::new(async move {
                    check_perm(&ctx, &perm)?;
                    let id = ctx.args.try_get("id")?.i64()?;
                    let dbs = ctx.data_unchecked::<Dbs>();
                    match row_to_map(&ent.table_name(), &dbs.data, id).await
                        .map_err(|e| async_graphql::Error::new(e.to_string()))?
                    {
                        Some(row) => Ok(Some(FieldValue::owned_any(Arc::new(row)))),
                        None => Ok(None),
                    }
                })
            })
            .argument(InputValue::new("id", TypeRef::named_nn(TypeRef::INT))),
        )
        .field(
            Field::new(&plural, TypeRef::named_nn_list_nn(&type_name3), move |ctx| {
                let ent = ent3.clone();
                let perm = perms2.read.clone();
                FieldFuture::new(async move {
                    check_perm(&ctx, &perm)?;
                    let limit = ctx.args.try_get("limit").ok().and_then(|v| v.i64().ok()).unwrap_or(20).clamp(1, 100);
                    let offset = ctx.args.try_get("offset").ok().and_then(|v| v.i64().ok()).unwrap_or(0).max(0);
                    let dbs = ctx.data_unchecked::<Dbs>();
                    let rows = rows_to_map(&ent.table_name(), &dbs.data, limit, offset).await
                        .map_err(|e| async_graphql::Error::new(e.to_string()))?;
                    let list: Vec<FieldValue<'_>> = rows.into_iter().map(|r| FieldValue::owned_any(Arc::new(r))).collect();
                    Ok(Some(FieldValue::list(list)))
                })
            })
            .argument(InputValue::new("limit", TypeRef::named(TypeRef::INT)))
            .argument(InputValue::new("offset", TypeRef::named(TypeRef::INT))),
        );

    // 6. Mutation fields
    let ent4 = ent.clone();
    let ent5 = ent.clone();
    let ent6 = ent.clone();
    let type_name4 = type_name.clone();
    let type_name5 = type_name.clone();
    let perms3 = ent.perms.clone();
    let perms4 = ent.perms.clone();
    let perms5 = ent.perms.clone();
    let ci_name = create_input_name.clone();
    let ui_name = update_input_name.clone();

    let create_name = format!("create{}", type_name);
    let update_name = format!("update{}", type_name);
    let delete_name = format!("delete{}", type_name);

    let mutation = mutation
        .field(
            Field::new(&create_name, TypeRef::named_nn(&type_name4), move |ctx| {
                let ent = ent4.clone();
                let perm = perms3.write.clone();
                FieldFuture::new(async move {
                    check_perm(&ctx, &perm)?;
                    let input = ctx.args.try_get("input")?;
                    let obj = input.object()?;
                    let mut vals: Vec<(String, JVal)> = Vec::new();
                    for field in ent.input_fields() {
                        if let Ok(v) = obj.try_get(&field.gql_name()) {
                            vals.push((field.name.clone(), input_to_json(&v.deserialize::<Value>()?)));
                        }
                    }
                    let dbs = ctx.data_unchecked::<Dbs>();
                    let row = insert_row(&ent, &dbs.data, &vals).await
                        .map_err(|e| async_graphql::Error::new(e.to_string()))?;
                    Ok(Some(FieldValue::owned_any(Arc::new(row))))
                })
            })
            .argument(InputValue::new("input", TypeRef::named_nn(ci_name))),
        )
        .field(
            Field::new(&update_name, TypeRef::named_nn(&type_name5), move |ctx| {
                let ent = ent5.clone();
                let perm = perms4.write.clone();
                FieldFuture::new(async move {
                    check_perm(&ctx, &perm)?;
                    let id = ctx.args.try_get("id")?.i64()?;
                    let input = ctx.args.try_get("input")?;
                    let obj = input.object()?;
                    let mut vals: Vec<(String, JVal)> = Vec::new();
                    for field in ent.input_fields() {
                        if let Ok(v) = obj.try_get(&field.gql_name()) {
                            if !matches!(v.deserialize::<Value>()?, Value::Null) {
                                vals.push((field.name.clone(), input_to_json(&v.deserialize::<Value>()?)));
                            }
                        }
                    }
                    let dbs = ctx.data_unchecked::<Dbs>();
                    let row = update_row(&ent, &dbs.data, id, &vals).await
                        .map_err(|e| async_graphql::Error::new(e.to_string()))?;
                    Ok(Some(FieldValue::owned_any(Arc::new(row))))
                })
            })
            .argument(InputValue::new("id", TypeRef::named_nn(TypeRef::INT)))
            .argument(InputValue::new("input", TypeRef::named_nn(ui_name))),
        )
        .field(
            Field::new(&delete_name, TypeRef::named_nn(TypeRef::BOOLEAN), move |ctx| {
                let ent = ent6.clone();
                let perm = perms5.delete.clone();
                FieldFuture::new(async move {
                    check_perm(&ctx, &perm)?;
                    let id = ctx.args.try_get("id")?.i64()?;
                    let dbs = ctx.data_unchecked::<Dbs>();
                    let ok = delete_row(&ent, &dbs.data, id).await
                        .map_err(|e| async_graphql::Error::new(e.to_string()))?;
                    Ok(Some(FieldValue::value(Value::from(ok))))
                })
            })
            .argument(InputValue::new("id", TypeRef::named_nn(TypeRef::INT))),
        );

    tracing::info!(
        "Factory '{}' → queries: {singular}, {plural}  |  mutations: {create}, {update}, {delete}",
        entity.name,
        singular = entity.name,
        plural = format!("{}s", entity.name),
        create = format!("create{}", type_name),
        update = format!("update{}", type_name),
        delete = format!("delete{}", type_name),
    );

    (sb, query, mutation)
}

fn input_type_ref(field: &FieldDef, entity_name: &str, required: bool) -> TypeRef {
    let base = if let Some(en) = field.enum_type_name(entity_name) {
        en
    } else {
        let scalar = match &field.kind {
            FieldKind::Boolean => TypeRef::BOOLEAN,
            FieldKind::Float => TypeRef::FLOAT,
            FieldKind::Int | FieldKind::BigInt => TypeRef::INT,
            _ => TypeRef::STRING,
        };
        scalar.to_string()
    };
    if required {
        TypeRef::named_nn(base)
    } else {
        TypeRef::named(base)
    }
}
