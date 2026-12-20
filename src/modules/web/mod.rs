use axum::{
    http::{header, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
    Router,
};

const INDEX_HTML: &str = include_str!("../../../static/index.html");
const DASHBOARD_HTML: &str = include_str!("../../../static/dashboard.html");
const COMMON_CSS: &str = include_str!("../../../static/css/common.css");
const CUSTOMER_CSS: &str = include_str!("../../../static/css/customer.css");
const DASHBOARD_CSS: &str = include_str!("../../../static/css/dashboard.css");
const CUSTOMER_JS: &str = include_str!("../../../static/js/customer.js");
const DASHBOARD_JS: &str = include_str!("../../../static/js/dashboard.js");
const LOGO_SVG: &str = include_str!("../../../static/assets/logo.svg");

pub fn web_router() -> Router {
    Router::new()
        .route("/", get(customer_page))
        .route("/dashboard", get(dashboard_page))
        .route("/kasir", get(dashboard_page))
        .route("/admin", get(dashboard_page))
        .route("/assets/logo.svg", get(|| svg_asset(LOGO_SVG)))
        .route("/favicon.ico", get(|| svg_asset(LOGO_SVG)))
        .route("/assets/css/common.css", get(|| css_asset(COMMON_CSS)))
        .route("/assets/css/customer.css", get(|| css_asset(CUSTOMER_CSS)))
        .route(
            "/assets/css/dashboard.css",
            get(|| css_asset(DASHBOARD_CSS)),
        )
        .route("/assets/js/customer.js", get(|| js_asset(CUSTOMER_JS)))
        .route("/assets/js/dashboard.js", get(|| js_asset(DASHBOARD_JS)))
        // Captive portal probe convenience redirects
        .route("/generate_204", get(redirect_to_portal))
        .route("/hotspot-detect.html", get(redirect_to_portal))
        .route("/connecttest.txt", get(redirect_to_portal))
        .route("/ncsi.txt", get(redirect_to_portal))
}

async fn customer_page() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn dashboard_page() -> Html<&'static str> {
    Html(DASHBOARD_HTML)
}

async fn css_asset(body: &'static str) -> Response {
    asset_response("text/css; charset=utf-8", body)
}

async fn js_asset(body: &'static str) -> Response {
    asset_response("application/javascript; charset=utf-8", body)
}

async fn svg_asset(body: &'static str) -> Response {
    asset_response("image/svg+xml", body)
}

fn asset_response(content_type: &'static str, body: &'static str) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=3600"),
            ),
        ],
        body,
    )
        .into_response()
}

async fn redirect_to_portal() -> Redirect {
    Redirect::temporary("/")
}
