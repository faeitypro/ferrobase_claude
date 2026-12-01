use crate::roles::Permission;

/// Définit une entité (table) gérée par le système factory.
/// Le champ `id` (IntPk) est ajouté automatiquement dans `new()`.
#[derive(Clone, Debug)]
pub struct EntityDef {
    pub name: String,
    pub fields: Vec<FieldDef>,
    pub perms: PermRules,
}

#[derive(Clone, Debug)]
pub struct FieldDef {
    pub name: String,
    pub kind: FieldKind,
    pub required: bool,
}

#[derive(Clone, Debug)]
pub enum FieldKind {
    IntPk,
    Int,
    BigInt,
    Varchar(usize),
    Text,
    Enum(Vec<String>),
    Datetime,
    Boolean,
    Float,
}

#[derive(Clone, Debug, Default)]
pub struct PermRules {
    /// None = accès public (sans authentification).
    pub read: Option<Permission>,
    /// None = public. Couvre createX et updateX.
    pub write: Option<Permission>,
    /// None = public.
    pub delete: Option<Permission>,
}

impl EntityDef {
    /// Crée une entité. `id` (IntPk) est ajouté d'office comme première colonne.
    /// Le nom doit correspondre à `^[a-z][a-z0-9_]*$`.
    pub fn new(name: &str) -> Self {
        assert!(
            name.chars().next().map_or(false, |c| c.is_ascii_lowercase())
                && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "EntityDef: nom invalide {:?} (attendu ^[a-z][a-z0-9_]*$)",
            name
        );
        Self {
            name: name.to_string(),
            fields: vec![FieldDef { name: "id".into(), kind: FieldKind::IntPk, required: false }],
            perms: PermRules::default(),
        }
    }

    // ── Méthodes de champ ────────────────────────────────────────────────────

    pub fn int(self, name: &str) -> Self {
        self.push(name, FieldKind::Int)
    }
    pub fn bigint(self, name: &str) -> Self {
        self.push(name, FieldKind::BigInt)
    }
    pub fn varchar(self, name: &str, len: usize) -> Self {
        self.push(name, FieldKind::Varchar(len))
    }
    pub fn text(self, name: &str) -> Self {
        self.push(name, FieldKind::Text)
    }
    pub fn enum_field(self, name: &str, variants: &[&str]) -> Self {
        self.push(name, FieldKind::Enum(variants.iter().map(|s| s.to_string()).collect()))
    }
    pub fn datetime(self, name: &str) -> Self {
        self.push(name, FieldKind::Datetime)
    }
    pub fn boolean(self, name: &str) -> Self {
        self.push(name, FieldKind::Boolean)
    }
    pub fn float(self, name: &str) -> Self {
        self.push(name, FieldKind::Float)
    }

    /// Marque le dernier champ ajouté comme NOT NULL / required dans l'input.
    pub fn required(mut self) -> Self {
        self.fields.last_mut().expect("required() appelé avant tout champ").required = true;
        self
    }

    pub fn perms(mut self, p: PermRules) -> Self {
        self.perms = p;
        self
    }

    // ── Utilitaires ─────────────────────────────────────────────────────────

    /// Nom de la table SQL : `factory_<name>`.
    pub fn table_name(&self) -> String {
        format!("factory_{}", self.name)
    }

    /// Nom du type GraphQL : PascalCase de `name`.
    pub fn type_name(&self) -> String {
        pascal(&self.name)
    }

    /// Nom de la colonne PK (toujours "id").
    pub fn pk_col(&self) -> &str {
        "id"
    }

    /// Champs non-pk (pour les inputs create/update).
    pub fn input_fields(&self) -> Vec<&FieldDef> {
        self.fields.iter().filter(|f| !matches!(f.kind, FieldKind::IntPk)).collect()
    }

    fn push(mut self, name: &str, kind: FieldKind) -> Self {
        assert!(
            name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "FieldDef: nom invalide {:?}",
            name
        );
        self.fields.push(FieldDef { name: name.to_string(), kind, required: false });
        self
    }
}

impl FieldDef {
    /// Nom du type GraphQL scalaire pour ce champ.
    pub fn gql_scalar(&self) -> &'static str {
        match &self.kind {
            FieldKind::IntPk | FieldKind::Int | FieldKind::BigInt => "Int",
            FieldKind::Varchar(_) | FieldKind::Text => "String",
            FieldKind::Enum(_) => "String", // remplacé par l'enum spécifique dans builder
            FieldKind::Datetime => "String",
            FieldKind::Boolean => "Boolean",
            FieldKind::Float => "Float",
        }
    }

    /// Pour un champ Enum, retourne le nom du type GraphQL enum (`ClientGrade`).
    pub fn enum_type_name(&self, entity_name: &str) -> Option<String> {
        if matches!(self.kind, FieldKind::Enum(_)) {
            Some(format!("{}{}", pascal(entity_name), pascal(&self.name)))
        } else {
            None
        }
    }

    /// Nom GraphQL camelCase (snake_case → camelCase).
    pub fn gql_name(&self) -> String {
        to_camel(&self.name)
    }

    pub fn is_pk(&self) -> bool {
        matches!(self.kind, FieldKind::IntPk)
    }
}

fn pascal(s: &str) -> String {
    s.split('_')
        .map(|word| {
            let mut c = word.chars();
            match c.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        })
        .collect()
}

fn to_camel(s: &str) -> String {
    let mut parts = s.split('_');
    let first = parts.next().unwrap_or("").to_string();
    let rest: String = parts
        .map(|word| {
            let mut c = word.chars();
            match c.next() {
                None => String::new(),
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            }
        })
        .collect();
    first + &rest
}
