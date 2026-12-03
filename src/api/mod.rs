mod auth;
mod routes;
mod ws;

use std::sync::{Arc, Mutex};
use axum::Router;
use axum::routing::{get, post, put, delete};
use axum::extract::State;
use axum::response::{IntoResponse, Html, Response};
use axum::http::StatusCode;
use tower::ServiceBuilder;

use crate::config::Config;
use crate::telemetry::Stats;
use crate::proxy::ProxyState;
use crate::gpu::GpuManager;
use crate::fleet::FleetState;

#[derive(Clone)]
pub struct ApiState {
    pub stats: Arc<Stats>,
    pub config: Arc<Config>,
    pub proxy: Option<Arc<ProxyState>>,
    pub gpu: Option<Arc<Mutex<GpuManager>>>,
    pub shutdown_tx: Option<Arc<tokio::sync::watch::Sender<bool>>>,
    pub profile_tx: Option<Arc<tokio::sync::watch::Sender<Option<String>>>>,
    pub fleet: Option<Arc<FleetState>>,
}

async fn dashboard() -> impl IntoResponse {
    Html(include_str!("../dashboard/index.html"))
}

async fn theme_css(State(state): axum::extract::State<ApiState>) -> Response {
    if let Some(ref dir) = state.config.dashboard.theme_dir {
        let path = std::path::Path::new(dir).join("theme.css");
        match tokio::fs::read_to_string(&path).await {
            Ok(css) => (
                StatusCode::OK,
                [("content-type", "text/css; charset=utf-8")],
                css,
            ).into_response(),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        }
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn theme_html(State(state): axum::extract::State<ApiState>) -> Response {
    if let Some(ref dir) = state.config.dashboard.theme_dir {
        let path = std::path::Path::new(dir).join("theme.html");
        match tokio::fs::read_to_string(&path).await {
            Ok(html) => (
                StatusCode::OK,
                [("content-type", "text/html; charset=utf-8")],
                html,
            ).into_response(),
            Err(_) => StatusCode::NOT_FOUND.into_response(),
        }
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

pub async fn serve(
    config: Arc<Config>,
    stats: Arc<Stats>,
    proxy_state: Option<Arc<ProxyState>>,
    gpu_mgr: Option<Arc<Mutex<GpuManager>>>,
    shutdown_tx: Option<Arc<tokio::sync::watch::Sender<bool>>>,
    profile_tx: Option<Arc<tokio::sync::watch::Sender<Option<String>>>>,
    fleet_state: Option<Arc<FleetState>>,
) -> Result<(), anyhow::Error> {
    let addr = format!("{}:{}", config.api.address, config.api.port);
    let has_token = !config.api.access_token.is_empty();

    let state = ApiState {
        stats,
        config,
        proxy: proxy_state,
        gpu: gpu_mgr,
        shutdown_tx,
        profile_tx,
        fleet: fleet_state,
    };

    let router = Router::new()
        .route("/", get(dashboard))
        .route("/health", get(routes::health))
        .route("/api/summary", get(routes::summary))
        .route("/api/threads", get(routes::threads))
        .route("/api/proxy/connections", get(routes::proxy_connections))
        .route("/api/gpu/devices", get(routes::gpu_devices))
        .route("/api/gpu/health", get(routes::gpu_health))
        .route("/api/profiles", get(routes::profiles_list))
        .route("/api/presets", get(routes::presets_list))
        .route("/api/update", get(routes::update_check))
        .route("/api/market", get(routes::market_feed))
        .route("/metrics", get(routes::metrics))
        .route("/ws", get(ws::ws_handler))
        .route("/theme-custom.css", get(theme_css))
        .route("/theme-custom.html", get(theme_html))
        // Read-only fleet endpoints
        .route("/api/fleet/rigs", get(routes::fleet_rigs))
        .route("/api/fleet/alerts", get(routes::fleet_alerts));

    let admin_routes = Router::new()
        .route("/api/config", get(routes::config))
        .route("/api/config", put(routes::update_config))
        .route("/api/profiles", post(routes::profiles_save))
        .route("/api/profiles/activate", post(routes::profiles_activate))
        .route("/api/fleet/rigs", post(routes::fleet_add_rig))
        .route("/api/fleet/rigs/{name}", delete(routes::fleet_remove_rig))
        .route("/api/fleet/rigs/{name}/restart", post(routes::fleet_restart_rig))
        .route("/api/fleet/rigs/{name}/stop", post(routes::fleet_stop_rig))
        .route("/api/fleet/rigs/{name}/config", put(routes::fleet_update_rig_config))
        .route("/api/fleet/webhook", post(routes::fleet_test_webhook))
        .route("/api/restart", post(routes::restart))
        .route("/api/stop", post(routes::stop))
        .route("/api/control", post(routes::control_miner));

    let admin_routes = if has_token {
        let auth_layer = ServiceBuilder::new()
            .layer(axum::middleware::from_fn_with_state(
                state.clone(),
                auth::require_token,
            ));
        admin_routes.layer(auth_layer)
    } else {
        admin_routes
    };

    let router = router.merge(admin_routes).with_state(state);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("HTTP API listening on http://{addr}");

    axum::serve(listener, router).await?;

    Ok(())
}
