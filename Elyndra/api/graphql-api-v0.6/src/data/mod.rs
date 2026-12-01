pub mod client;
// pub mod produit;  <-- déclarer ici pour ajouter une nouvelle table

use crate::factory::def::EntityDef;

/// Retourne la liste de toutes les entités enregistrées.
/// Pour créer une nouvelle table : ajouter un module ci-dessus et l'appeler ici.
pub fn all() -> Vec<EntityDef> {
    vec![
        client::definition(),
        // produit::definition(),
    ]
}
