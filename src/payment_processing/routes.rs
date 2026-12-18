//! HTTP endpoints for Payment Processing — OWNER: Track 3.

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};

use crate::app::AppState;
use crate::payment_processing::service::{self, PaymentDetails};
use crate::shared::error::AppResult;

pub fn router() -> Router<AppState> {
    Router::new().route("/payments/{reference}", get(get_payment))
}

/// FR-20: GET /payments/{reference}
pub async fn get_payment(
    State(state): State<AppState>,
    Path(reference): Path<String>,
) -> AppResult<Json<PaymentDetails>> {
    let details = service::get_payment_by_reference(&state.db, &reference).await?;
    Ok(Json(details))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use sqlx::PgPool;
    use tower::ServiceExt;

    use crate::app::{AppState, build_router};

    #[sqlx::test]
    async fn get_unknown_payment_reference_returns_404(db: PgPool) {
        let app = build_router(AppState::from_pool(db));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/payments/PAY-UNKNOWN-9999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
