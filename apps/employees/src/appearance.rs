use gennie_core::Result;
use gennie_db::Database;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assistant {
    pub id: String,
    pub name: String,
    pub updated_at: String,
    pub avatar_revision: Option<i64>,
}

pub fn load(db: &Database, id: &str) -> Result<Assistant> {
    db.with_connection(|c| {
        Ok(c.query_row(
            "SELECT id,name,updated_at,CASE WHEN avatar_png IS NULL THEN NULL ELSE avatar_revision END FROM employees WHERE id=?1",
            [id],
            |row| {
                Ok(Assistant {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    updated_at: row.get(2)?,
                    avatar_revision: row.get(3)?,
                })
            },
        )?)
    })
}

pub(crate) fn validate_name(name: &str) -> Result<&str> {
    if name.contains(['\n', '\r']) {
        return Err("El nombre del asistente debe ocupar una sola línea".into());
    }
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err("Escribe un nombre de entre 1 y 200 caracteres".into());
    }
    Ok(name)
}
