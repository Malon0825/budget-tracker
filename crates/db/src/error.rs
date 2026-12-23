use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("the database key is malformed")]
    BadKey,
    #[error("the database can't be opened with this key")]
    WrongKey,
    #[error("database schema is newer ({found}) than this app ({supported})")]
    TooNew { found: i64, supported: i64 },
    #[error("not found: {0}")]
    NotFound(&'static str),
    #[error("invalid input: {0}")]
    Invalid(String),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, DbError>;
