#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("config error: {0}")]
    Config(String),
    #[error("randomx error: {0}")]
    RandomX(#[from] randomx_rs::RandomXError),
    #[error("stratum error: {0}")]
    Stratum(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(String),
}
