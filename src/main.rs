use paylink::app::{AppState, build_router};
use paylink::notifications::{
    HttpSmsClient, NOTIFICATION_QUEUE, NotificationSubscriber, spawn_workers,
};
use paylink::shared::clock::SystemClock;
use paylink::shared::config::Config;
use paylink::shared::events::{EventPublisher, InMemoryPublisher, RETRY_BASE, RabbitMqPublisher};
use std::sync::Arc;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let config = Config::from_env();
    let amqp_url = std::env::var("AMQP_URL").ok();
    let events: Arc<dyn EventPublisher> = match &amqp_url {
        Some(url) => Arc::new(RabbitMqPublisher::new(url.clone())),
        // shortcut: keeps every event in memory and nobody reads them; fine for
        // plain `cargo run` in development, never deploy without AMQP_URL.
        None => Arc::new(InMemoryPublisher::default()),
    };
    let state = AppState::new(&config, events).expect("invalid DATABASE_URL");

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

    // Track 2: demo billers, services and fees (docker-compose sets this).
    if std::env::var("SEED_DEMO_DATA").is_ok_and(|v| v == "true") {
        paylink::biller_catalog::seed_demo(&state.db)
            .await
            .expect("demo catalog seed failed");
    }

    // Track 4: notification workers (RabbitMQ consumer + retry loop).
    // Without AMQP_URL (plain `cargo run`) the API still starts, just without them.
    match amqp_url {
        Some(url) => {
            let notifier = NotificationSubscriber::new(
                state.db.clone(),
                Arc::new(HttpSmsClient::from_env()),
                Arc::new(SystemClock),
            );
            spawn_workers(
                Arc::new(notifier),
                url,
                NOTIFICATION_QUEUE,
                false,
                RETRY_BASE,
            );
        }
        None => tracing::warn!("AMQP_URL not set: notification workers not started"),
    }

    // Track 3: re-query billers about Unknown payments every 30 s (FR-13).
    tokio::spawn(paylink::payment_processing::jobs::requery_loop(
        state.db.clone(),
        state.events.clone(),
    ));

    let app = build_router(state);

    let addr = format!("0.0.0.0:{}", config.port);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("could not bind {addr}: {e}"));
    tracing::info!("PayLink listening on {addr}");
    axum::serve(listener, app).await.expect("server error");
}
