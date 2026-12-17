//! Settings read from the environment (`.env` in docker-compose).

#[derive(Debug, Clone)]
pub struct Config {
    pub port: u16,
    pub database_url: String,
    pub db_max_connections: u32,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            port: std::env::var("APP_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(8080),
            // No silent fallback: on a machine with its own Postgres on 5432 a
            // default would quietly connect to the wrong database.
            database_url: std::env::var("DATABASE_URL")
                .expect("DATABASE_URL must be set (see .env; `cargo run` doesn't read .env)"),
            db_max_connections: std::env::var("DB_MAX_CONNECTIONS")
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(20),
        }
    }
}
