//! Rôles et permissions.
//!
//! FABRIQUE DE RÔLES : pour créer un rôle, ajoute une entrée dans `ROLES` ci-dessous
//! avec son nom, son libellé et la liste de ses permissions. C'est le seul endroit à modifier.
//! Pour créer une nouvelle permission, ajoute-la dans l'enum `Permission` (et dans `as_str`),
//! puis vérifie-la dans le code avec `need(ctx, Permission::MaPermission)` (src/schema.rs).
//! Le changement de rôle d'un compte se fait depuis le panel d'administration.

use Permission::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    /// Voir son profil et celui des autres utilisateurs (me, user).
    ProfileRead,
    /// Lire les posts.
    PostsRead,
    /// Créer, modifier et supprimer ses propres posts.
    PostsWriteOwn,
    /// Modifier et supprimer les posts de tout le monde.
    PostsWriteAny,
    /// Lister tous les utilisateurs (et voir leurs emails).
    UsersList,
    /// Administration via l'API : créer et supprimer des comptes.
    UsersManage,
    /// Obtenir un token qui n'expire pas (login avec neverExpires: true).
    TokenNeverExpires,
}

impl Permission {
    pub fn as_str(self) -> &'static str {
        match self {
            ProfileRead => "profile:read",
            PostsRead => "posts:read",
            PostsWriteOwn => "posts:write_own",
            PostsWriteAny => "posts:write_any",
            UsersList => "users:list",
            UsersManage => "users:manage",
            TokenNeverExpires => "tokens:never_expire",
        }
    }
}

pub const ROLE_USER: &str = "user";
pub const ROLE_SERVER: &str = "server";
pub const ROLE_ADMIN: &str = "admin";

pub struct Role {
    pub name: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub permissions: &'static [Permission],
}

pub const ALL_PERMISSIONS: &[Permission] =
    &[ProfileRead, PostsRead, PostsWriteOwn, PostsWriteAny, UsersList, UsersManage, TokenNeverExpires];

/// ======== FABRIQUE DE RÔLES : ajoute tes rôles ici ========
pub static ROLES: &[Role] = &[
    Role {
        name: ROLE_USER,
        label: "Utilisateur",
        description: "Client standard : lit les données et gère ses propres posts.",
        permissions: &[ProfileRead, PostsRead, PostsWriteOwn],
    },
    Role {
        name: ROLE_SERVER,
        label: "Serveur",
        description: "Compte de service : accède à toutes les données, sans aucune action d'administration.",
        permissions: &[ProfileRead, PostsRead, PostsWriteOwn, PostsWriteAny, UsersList, TokenNeverExpires],
    },
    Role {
        name: ROLE_ADMIN,
        label: "Administrateur",
        description: "Toutes les permissions, y compris la gestion des comptes via l'API.",
        permissions: ALL_PERMISSIONS,
    },
];

pub struct RoleFactory;

impl RoleFactory {
    pub fn all() -> &'static [Role] {
        ROLES
    }

    pub fn get(name: &str) -> Option<&'static Role> {
        ROLES.iter().find(|r| r.name == name)
    }

    pub fn names() -> Vec<&'static str> {
        ROLES.iter().map(|r| r.name).collect()
    }

    pub fn has(role: &str, permission: Permission) -> bool {
        Self::get(role).map_or(false, |r| r.permissions.contains(&permission))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_role_is_limited_to_own_data() {
        assert!(RoleFactory::has(ROLE_USER, PostsRead));
        assert!(RoleFactory::has(ROLE_USER, PostsWriteOwn));
        assert!(!RoleFactory::has(ROLE_USER, PostsWriteAny));
        assert!(!RoleFactory::has(ROLE_USER, UsersList));
        assert!(!RoleFactory::has(ROLE_USER, UsersManage));
        assert!(!RoleFactory::has(ROLE_USER, TokenNeverExpires), "un simple user n'a pas de token sans expiration");
    }

    #[test]
    fn server_role_reads_everything_but_cannot_administrate() {
        assert!(RoleFactory::has(ROLE_SERVER, PostsWriteAny));
        assert!(RoleFactory::has(ROLE_SERVER, UsersList));
        assert!(!RoleFactory::has(ROLE_SERVER, UsersManage));
        assert!(RoleFactory::has(ROLE_SERVER, TokenNeverExpires));
    }

    #[test]
    fn admin_role_has_every_permission() {
        for p in ALL_PERMISSIONS {
            assert!(RoleFactory::has(ROLE_ADMIN, *p), "admin devrait avoir {p:?}");
        }
    }

    #[test]
    fn unknown_role_has_no_permission() {
        assert!(RoleFactory::get("ghost").is_none());
        for p in ALL_PERMISSIONS {
            assert!(!RoleFactory::has("ghost", *p));
        }
    }

    #[test]
    fn role_names_are_unique_and_permissions_are_declared() {
        let names = RoleFactory::names();
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(names.len(), sorted.len(), "noms de rôles en double");
        for r in RoleFactory::all() {
            for p in r.permissions {
                assert!(ALL_PERMISSIONS.contains(p), "{} utilise une permission absente de ALL_PERMISSIONS", r.name);
            }
        }
        // les noms de permissions exposés aux clients sont uniques
        let mut strs: Vec<_> = ALL_PERMISSIONS.iter().map(|p| p.as_str()).collect();
        strs.sort();
        strs.dedup();
        assert_eq!(strs.len(), ALL_PERMISSIONS.len());
    }
}
