use axum::{Router, extract::connect_info::IntoMakeServiceWithConnectInfo, routing::get};
use tower_http::validate_request::ValidateRequestHeaderLayer;

use crate::{DeploymentImpl, middleware};

pub mod admin;
pub mod agents;
pub mod approvals;
pub mod browser_lifecycle;
pub mod build_stats;
pub mod capabilities;
pub mod chat;
pub mod config;
pub mod events;
pub mod filesystem;
pub mod frontend;
pub mod github;
pub mod health;
pub mod images;
pub mod inbox;
pub mod mcp_secrets;
pub mod onboarding;
pub mod output_validation;
pub mod project_builds;
pub mod project_github;
pub mod project_source_control;
pub mod projects;
pub mod push;
pub mod scratch;
pub mod speech;
pub mod tags;
mod untrusted_file;
pub mod version;
pub mod voicebox;
pub mod workflow;

/// The app router. LAN access is not remembered across restarts; the
/// desktop server uses [`router_with_saved_lan_access`].
pub fn router(
    deployment: DeploymentImpl,
) -> IntoMakeServiceWithConnectInfo<Router, std::net::SocketAddr> {
    let app = application(deployment);
    let controller = crate::lan::LanController::new(app.clone());
    app.merge(crate::lan::control_routes(controller))
        .into_make_service_with_connect_info::<std::net::SocketAddr>()
}

/// The app router, with LAN access remembered across restarts. If access
/// was on when the app last ran, it is back on before this returns, so the
/// settings page never sees it off for a moment.
pub async fn router_with_saved_lan_access(
    deployment: DeploymentImpl,
) -> IntoMakeServiceWithConnectInfo<Router, std::net::SocketAddr> {
    let app = application(deployment);
    let controller = crate::lan::LanController::with_store(
        app.clone(),
        utils::assets::asset_dir().join("lan_access.json"),
    );
    controller.restore().await;
    controller.register_push_session_source();
    app.merge(crate::lan::control_routes(controller))
        .into_make_service_with_connect_info::<std::net::SocketAddr>()
}

pub(crate) fn application(deployment: DeploymentImpl) -> Router {
    // Create routers with different middleware layers
    let base_routes = Router::new()
        .route("/health", get(health::health_check))
        .merge(browser_lifecycle::router())
        .merge(config::router())
        .merge(capabilities::router())
        .merge(chat::router(&deployment))
        .merge(tags::router(&deployment))
        .merge(filesystem::router())
        .merge(events::router(&deployment))
        .merge(agents::router())
        .merge(approvals::router())
        .merge(projects::router())
        .merge(project_builds::router())
        .merge(github::router())
        .merge(project_github::router())
        .merge(project_source_control::router())
        .merge(scratch::router(&deployment))
        .merge(workflow::router())
        .merge(onboarding::router())
        .merge(output_validation::router())
        .merge(version::router())
        .merge(build_stats::router())
        .merge(inbox::router())
        .merge(push::router())
        .merge(mcp_secrets::router())
        .merge(admin::router())
        .merge(voicebox::router())
        .merge(speech::router())
        .nest("/images", images::routes())
        .layer(ValidateRequestHeaderLayer::custom(
            middleware::validate_origin,
        ))
        .with_state(deployment);

    Router::new()
        .route("/", get(frontend::serve_frontend_root))
        .route("/{*path}", get(frontend::serve_frontend))
        .nest("/api", base_routes)
}
