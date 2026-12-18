//! NetCo mock (internet, batch CSV) — see docs/contracts/mock-billers.md § NetCo.
//! Every account owes 250.00. Fault switches: `?force_fail=true` (HTTP 500),
//! `?delay_ms=N`, account `CLOSED-*` → REJECTED with ACCOUNT_CLOSED.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use serde::Deserialize;

type Results = Arc<Mutex<HashMap<String, String>>>;

const RESULT_HEADER: &str = "reference,status,netco_ref,error_code";

#[derive(Deserialize, Default)]
struct Faults {
    force_fail: Option<bool>,
    delay_ms: Option<u64>,
}

async fn faults(f: &Faults) -> Result<(), (StatusCode, String)> {
    if let Some(ms) = f.delay_ms {
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
    if f.force_fail == Some(true) {
        return Err((StatusCode::INTERNAL_SERVER_ERROR, "forced failure".into()));
    }
    Ok(())
}

async fn account(
    Path(number): Path<String>,
    Query(f): Query<Faults>,
) -> Result<String, (StatusCode, String)> {
    faults(&f).await?;
    Ok(format!(
        "account_number,amount_due,customer_name\n{number},250.00,NetCo Customer\n"
    ))
}

async fn batch(
    State(results): State<Results>,
    Query(f): Query<Faults>,
    body: String,
) -> Result<String, (StatusCode, String)> {
    faults(&f).await?;
    let mut out = format!("{RESULT_HEADER}\n");
    for line in body.lines().skip(1).filter(|l| !l.trim().is_empty()) {
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        let (Some(reference), Some(acc)) = (cols.first(), cols.get(1)) else {
            return Err((StatusCode::BAD_REQUEST, format!("bad line: {line}")));
        };
        let result = if acc.starts_with("CLOSED") {
            format!("{reference},REJECTED,,ACCOUNT_CLOSED")
        } else {
            format!("{reference},ACCEPTED,NC-{reference},")
        };
        // A repeated reference keeps its first answer (no double payment).
        let mut map = results.lock().unwrap();
        let kept = map.entry(reference.to_string()).or_insert(result).clone();
        out.push_str(&kept);
        out.push('\n');
    }
    Ok(out)
}

async fn status(
    State(results): State<Results>,
    Path(reference): Path<String>,
) -> Result<String, StatusCode> {
    let map = results.lock().unwrap();
    map.get(&reference)
        .map(|line| format!("{RESULT_HEADER}\n{line}\n"))
        .ok_or(StatusCode::NOT_FOUND)
}

fn app() -> Router {
    Router::new()
        .route("/accounts/{number}", get(account))
        .route("/batches", post(batch))
        .route("/batches/{reference}", get(status))
        .with_state(Results::default())
}

#[tokio::main]
async fn main() {
    let port = std::env::var("PORT").unwrap_or_else(|_| "9005".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}"))
        .await
        .expect("bind port");
    axum::serve(listener, app()).await.expect("server");
}
