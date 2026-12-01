use crate::factory::def::{EntityDef, PermRules};
use crate::roles::Permission;

pub fn definition() -> EntityDef {
    EntityDef::new("client")
        // `id` (IntPk) est ajouté automatiquement
        .varchar("nom", 255).required()
        .enum_field("grade", &["classique", "pro", "max"]).required()
        .datetime("creation")
        .perms(PermRules {
            read:   Some(Permission::PostsRead),
            write:  Some(Permission::UsersManage),
            delete: Some(Permission::UsersManage),
        })
}
