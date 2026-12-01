use super::def::{EntityDef, FieldDef, FieldKind};
use crate::db::{Db, Kind};
use anyhow::{Context, Result};

/// Génère et exécute `CREATE TABLE IF NOT EXISTS` pour chaque entité.
pub async fn run_migrations(db: &Db, entities: &[EntityDef]) -> Result<()> {
    for entity in entities {
        let sql = ddl(entity, db.kind);
        sqlx::query(&sql)
            .execute(&db.pool)
            .await
            .with_context(|| format!("Migration factory table '{}'", entity.table_name()))?;
        tracing::info!("Table '{}' prête", entity.table_name());
    }
    Ok(())
}

fn ddl(entity: &EntityDef, kind: Kind) -> String {
    let table = entity.table_name();
    let mut col_defs: Vec<String> = entity.fields.iter().map(|f| col_def(f, kind)).collect();
    // Colonnes automatiques
    col_defs.push(match kind {
        Kind::MySql => "`created_at` BIGINT NOT NULL DEFAULT 0".into(),
        Kind::Sqlite => "\"created_at\" INTEGER NOT NULL DEFAULT 0".into(),
    });
    col_defs.push(match kind {
        Kind::MySql => "`updated_at` BIGINT NOT NULL DEFAULT 0".into(),
        Kind::Sqlite => "\"updated_at\" INTEGER NOT NULL DEFAULT 0".into(),
    });

    match kind {
        Kind::MySql => format!(
            "CREATE TABLE IF NOT EXISTS `{}` (\n  {}\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4",
            table,
            col_defs.join(",\n  ")
        ),
        Kind::Sqlite => format!(
            "CREATE TABLE IF NOT EXISTS \"{}\" (\n  {}\n)",
            table,
            col_defs.join(",\n  ")
        ),
    }
}

fn col_def(f: &FieldDef, kind: Kind) -> String {
    let n = &f.name;
    let nn = if f.required { " NOT NULL" } else { "" };

    // Délimiteurs selon le moteur
    let (q, pq) = match kind {
        Kind::MySql => ("`", "`"),
        Kind::Sqlite => ("\"", "\""),
    };

    match &f.kind {
        FieldKind::IntPk => match kind {
            Kind::MySql => format!("{q}{n}{pq} INT NOT NULL AUTO_INCREMENT PRIMARY KEY"),
            Kind::Sqlite => format!("{q}{n}{pq} INTEGER PRIMARY KEY AUTOINCREMENT"),
        },
        FieldKind::Int => format!("{q}{n}{pq} INT{nn}"),
        FieldKind::BigInt => format!("{q}{n}{pq} BIGINT{nn}"),
        FieldKind::Varchar(len) => match kind {
            Kind::MySql => format!("{q}{n}{pq} VARCHAR({len}){nn}"),
            Kind::Sqlite => format!("{q}{n}{pq} TEXT{nn}"),
        },
        FieldKind::Text => format!("{q}{n}{pq} TEXT{nn}"),
        FieldKind::Enum(variants) => {
            let vs: String = variants.iter().map(|v| format!("'{v}'")).collect::<Vec<_>>().join(", ");
            match kind {
                Kind::MySql => format!("{q}{n}{pq} ENUM({vs}){nn}"),
                Kind::Sqlite => format!("{q}{n}{pq} TEXT CHECK({q}{n}{pq} IN ({vs})){nn}"),
            }
        }
        FieldKind::Datetime => match kind {
            Kind::MySql => format!("{q}{n}{pq} BIGINT{nn}"),
            Kind::Sqlite => format!("{q}{n}{pq} INTEGER{nn}"),
        },
        FieldKind::Boolean => match kind {
            Kind::MySql => format!("{q}{n}{pq} TINYINT(1){nn}"),
            Kind::Sqlite => format!("{q}{n}{pq} INTEGER{nn}"),
        },
        FieldKind::Float => match kind {
            Kind::MySql => format!("{q}{n}{pq} DOUBLE{nn}"),
            Kind::Sqlite => format!("{q}{n}{pq} REAL{nn}"),
        },
    }
}
