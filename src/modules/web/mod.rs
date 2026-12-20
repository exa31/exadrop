use axum::{
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
    Router,
};
use std::{net::SocketAddr, sync::Arc, sync::OnceLock};

use crate::{
    modules::tunnel::service::TunnelService,
    pkg::security::{extract_cookie, is_direct_loopback_request, secure_eq, CASHIER_COOKIE_NAME},
};

const INDEX_HTML: &str = include_str!("../../../static/index.html");
const DASHBOARD_HTML: &str = include_str!("../../../static/dashboard.html");
const COMMON_CSS: &str = include_str!("../../../static/css/common.css");
const CUSTOMER_CSS: &str = include_str!("../../../static/css/customer.css");
const DASHBOARD_CSS: &str = include_str!("../../../static/css/dashboard.css");
const CUSTOMER_JS: &str = include_str!("../../../static/js/customer.js");
const DASHBOARD_JS: &str = include_str!("../../../static/js/dashboard.js");
const LOGO_SVG: &str = include_str!("../../../static/assets/logo.svg");
const POSTER_QR_HTML: &str = include_str!("../../../static/poster-qr.html");

fn versioned_html(raw: &'static str) -> String {
    let ver = env!("CARGO_PKG_VERSION");
    let mut out = raw.to_string();
    for asset in [
        "/assets/css/common.css",
        "/assets/css/customer.css",
        "/assets/css/dashboard.css",
        "/assets/js/customer.js",
        "/assets/js/dashboard.js",
    ] {
        let with_ver = format!("{}?v={}", asset, ver);
        out = out.replace(
            &format!("href=\"{}\"", asset),
            &format!("href=\"{}\"", with_ver),
        );
        out = out.replace(
            &format!("src=\"{}\"", asset),
            &format!("src=\"{}\"", with_ver),
        );
    }
    out
}

fn index_html() -> &'static str {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE.get_or_init(|| versioned_html(INDEX_HTML))
}

fn dashboard_html() -> &'static str {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE.get_or_init(|| versioned_html(DASHBOARD_HTML))
}

fn poster_qr_html() -> &'static str {
    static CACHE: OnceLock<String> = OnceLock::new();
    CACHE.get_or_init(|| versioned_html(POSTER_QR_HTML))
}

fn html_response(status: StatusCode, body: &'static str) -> Response {
    (
        status,
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/html; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        body,
    )
        .into_response()
}

const BLOCKED_DASHBOARD_HTML: &str = r#"<!DOCTYPE html>
<html lang="id">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>ExaDrop — Akses Dibatasi</title>
  <link rel="icon" type="image/svg+xml" href="/assets/logo.svg">
  <link rel="stylesheet" href="/assets/css/common.css">
</head>
<body style="display:flex;align-items:center;justify-content:center;min-height:100dvh;padding:1.5rem;">
  <main style="max-width:460px;width:100%;background:#fff;border:1px solid #e2e8f0;border-radius:16px;padding:1.75rem;text-align:center;box-shadow:0 4px 12px rgba(15,23,42,0.08);">
    <img src="/assets/logo.svg" alt="ExaDrop" width="56" height="56" style="border-radius:12px;margin-bottom:0.75rem;">
    <h1 style="margin:0 0 0.5rem;font-size:1.35rem;">Dashboard Khusus Kasir</h1>
    <p style="margin:0 0 1.25rem;color:#475569;font-size:0.95rem;">
      Untuk menjaga privasi file pelanggan, Dashboard Kasir hanya dapat diakses langsung dari PC kasir.
    </p>
    <a href="/" class="btn btn-primary" style="width:100%;">Ke Halaman Upload File</a>
  </main>
</body>
</html>"#;

const PIN_UNLOCK_HTML: &str = r#"<!DOCTYPE html>
<html lang="id">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>ExaDrop — Kunci PIN Kasir</title>
  <link rel="icon" type="image/svg+xml" href="/assets/logo.svg">
  <link rel="stylesheet" href="/assets/css/common.css">
</head>
<body style="display:flex;align-items:center;justify-content:center;min-height:100dvh;padding:1.5rem;">
  <main style="max-width:400px;width:100%;background:#fff;border:1px solid #e2e8f0;border-radius:16px;padding:1.75rem;box-shadow:0 4px 12px rgba(15,23,42,0.08);">
    <div style="text-align:center;margin-bottom:1rem;">
      <img src="/assets/logo.svg" alt="ExaDrop" width="52" height="52" style="border-radius:12px;">
      <h1 style="margin:0.5rem 0 0.25rem;font-size:1.25rem;">Akses Kasir Jarak Jauh</h1>
      <p style="margin:0;color:#475569;font-size:0.875rem;">Masukkan PIN kasir untuk membuka dashboard.</p>
    </div>
    <form id="pin-form">
      <label for="pin-input" style="display:block;font-weight:700;font-size:0.9rem;margin-bottom:0.35rem;">PIN Kasir</label>
      <input type="password" id="pin-input" required autocomplete="current-password" style="width:100%;min-height:48px;padding:0.75rem;border:1.5px solid #64748b;border-radius:12px;margin-bottom:0.75rem;">
      <p id="pin-error" role="alert" style="margin:0 0 0.75rem;color:#b91c1c;font-size:0.85rem;font-weight:600;" hidden></p>
      <button type="submit" class="btn btn-primary" style="width:100%;">Buka Dashboard</button>
    </form>
    <p style="text-align:center;margin:1rem 0 0;"><a href="/" style="font-size:0.85rem;color:#475569;">Kembali ke Upload Pelanggan</a></p>
  </main>
  <script>
    document.getElementById("pin-form").addEventListener("submit", async (e) => {
      e.preventDefault();
      const errEl = document.getElementById("pin-error");
      errEl.hidden = true;
      const pin = document.getElementById("pin-input").value;
      const res = await fetch("/api/v1/tunnel/unlock", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ pin }),
      });
      if (res.ok) {
        window.location.reload();
      } else {
        const body = await res.json().catch(() => null);
        errEl.textContent = (body && body.message) || "PIN tidak valid.";
        errEl.hidden = false;
      }
    });
  </script>
</body>
</html>"#;

pub fn web_router() -> Router {
    web_router_with_tunnel(None)
}

pub fn web_router_with_tunnel(tunnel: Option<Arc<TunnelService>>) -> Router {
    Router::new()
        .route("/", get(customer_page))
        .route("/dashboard", get(dashboard_page))
        .route("/kasir", get(dashboard_page))
        .route("/admin", get(dashboard_page))
        .route("/poster-qr", get(poster_qr_page))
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
        .route("/generate_204", get(redirect_to_portal))
        .route("/hotspot-detect.html", get(redirect_to_portal))
        .route("/connecttest.txt", get(redirect_to_portal))
        .route("/ncsi.txt", get(redirect_to_portal))
        .with_state(tunnel)
}

async fn customer_page() -> Response {
    html_response(StatusCode::OK, index_html())
}

async fn poster_qr_page(
    State(tunnel): State<Option<Arc<TunnelService>>>,
    headers: HeaderMap,
    connect_info: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
) -> Response {
    let peer = connect_info.map(|c| c.0 .0);
    if is_direct_loopback_request(&headers, peer) {
        return html_response(StatusCode::OK, poster_qr_html());
    }
    if let Some(tunnel_svc) = tunnel {
        if let Some(expected_hash) = tunnel_svc.remote_pin_hash().await {
            if let Some(cookie_val) = extract_cookie(&headers, CASHIER_COOKIE_NAME) {
                if secure_eq(&cookie_val, &expected_hash) {
                    return html_response(StatusCode::OK, poster_qr_html());
                }
            }
            return (StatusCode::UNAUTHORIZED, Html(PIN_UNLOCK_HTML)).into_response();
        }
    }
    (StatusCode::FORBIDDEN, Html(BLOCKED_DASHBOARD_HTML)).into_response()
}

async fn dashboard_page(
    State(tunnel): State<Option<Arc<TunnelService>>>,
    headers: HeaderMap,
    connect_info: Option<axum::Extension<ConnectInfo<SocketAddr>>>,
) -> Response {
    let peer = connect_info.map(|c| c.0 .0);
    if is_direct_loopback_request(&headers, peer) {
        return html_response(StatusCode::OK, dashboard_html());
    }

    if let Some(tunnel_svc) = tunnel {
        if let Some(expected_hash) = tunnel_svc.remote_pin_hash().await {
            if let Some(cookie_val) = extract_cookie(&headers, CASHIER_COOKIE_NAME) {
                if secure_eq(&cookie_val, &expected_hash) {
                    return html_response(StatusCode::OK, dashboard_html());
                }
            }
            return (StatusCode::UNAUTHORIZED, Html(PIN_UNLOCK_HTML)).into_response();
        }
    }

    (StatusCode::FORBIDDEN, Html(BLOCKED_DASHBOARD_HTML)).into_response()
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
                HeaderValue::from_static("no-cache, must-revalidate"),
            ),
        ],
        body,
    )
        .into_response()
}

async fn redirect_to_portal() -> Redirect {
    Redirect::temporary("/")
}
