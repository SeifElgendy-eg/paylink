use paylink::app::{AppState, build_router};
use paylink::shared::config::Config;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let config = Config::from_env();
    let state = AppState::new(&config).expect("invalid DATABASE_URL");

    // Bring the schema up to date before serving. If the database is
    // unreachable or a migration fails, exit: the deploy health check then
    // fails and CD rolls back to the last good image.
    let mut migrator = sqlx::migrate!("./migrations");
    // A rolled-back (older) release must still start on a database that a
    // newer release already migrated, so tolerate migrations it doesn't know.
    migrator.set_ignore_missing(true);
    migrator
        .run(&state.db)
        .await
        .expect("database migrations failed");

    let app = build_router(state);

    let addr = format!("0.0.0.0:{}", config.port);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("could not bind {addr}: {e}"));
    tracing::info!("PayLink listening on {addr}");
    axum::serve(listener, app).await.expect("server error");
}
