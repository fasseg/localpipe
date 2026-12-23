use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("project folder not found: no catalog.toml in {0} or its parents")]
    ProjectNotFound(PathBuf),
    #[error("no folder for models and pictures: neither HOME nor LOCALPIPE_DATA is set")]
    NoHome,
    #[error("LOCALPIPE_DATA has to be a complete path that begins with /, but it is \"{0}\"")]
    DataNotAbsolute(PathBuf),
    #[error("cannot read {path}: {source}")]
    Read { path: PathBuf, source: std::io::Error },
    #[error("invalid model catalogue: {0}")]
    Catalog(String),
    #[error("invalid presets: {0}")]
    Presets(String),
    #[error("job {0} does not exist")]
    UnknownJob(i64),
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("stored data is invalid: {0}")]
    Data(#[from] serde_json::Error),
    #[error(
        "database was written by a newer version of localpipe (schema {found}, supported {supported})"
    )]
    NewerSchema { found: i64, supported: i64 },
}
