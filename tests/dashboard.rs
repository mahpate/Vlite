#![cfg(feature = "server")]

use axum::{body::Body, http::Request};
use http_body_util::BodyExt;
use tower::ServiceExt;
use vlite::{
    Database,
    server::{BearerToken, Service, authenticated_router},
};

#[tokio::test]
async fn public_dashboard_assets_are_hardened_but_do_not_exempt_data_routes() {
    let directory = tempfile::tempdir().unwrap();
    let service =
        Service::new(Database::create(directory.path().join("dashboard.vlite"), 3).unwrap());
    let token = "secret_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let app = authenticated_router(service.clone(), BearerToken::new(token).unwrap());
    for (uri, content_type, marker) in [
        ("/dashboard", "text/html", "VLite dashboard"),
        ("/dashboard/app.js", "text/javascript", "confirmOperation"),
        (
            "/dashboard/navigation.js",
            "text/javascript",
            "VLiteNavigation",
        ),
        (
            "/dashboard/observability.js",
            "text/javascript",
            "parsePrometheus",
        ),
        ("/dashboard/style.css", "text/css", "color-scheme"),
        (
            "/dashboard/console-tools.js",
            "text/javascript",
            "function advancedTools",
        ),
        (
            "/dashboard/tenant-deployments.js",
            "text/javascript",
            "window.VLiteTenantDeployments = api",
        ),
        (
            "/dashboard/admin-tools.js",
            "text/javascript",
            "window.VLiteAdminTools = api",
        ),
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with(content_type)
        );
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        assert_eq!(response.headers()["referrer-policy"], "no-referrer");
        let csp = response.headers()["content-security-policy"]
            .to_str()
            .unwrap();
        assert!(
            csp.contains("frame-ancestors 'none'")
                && csp.contains("connect-src 'self'")
                && csp.contains("font-src 'self'")
        );
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let content = std::str::from_utf8(&bytes).unwrap();
        assert!(content.contains(marker));
        assert!(!content.contains(token));
        if uri == "/dashboard" {
            for control in [
                "record-ttl",
                "patch-metadata",
                "rerank-mode",
                "group-search",
                "named-search",
                "dense-sparse-search",
                "geo-search",
                "recommend-run",
                "facets-run",
                "stats-run",
                "language-run",
                "feed-cursor",
                "feed-next",
                "webhook-create",
                "webhook-delete",
                "webhook-status",
                "disk-build",
                "disk-probe",
                "pitr-run",
                "encryption-badge",
            ] {
                assert!(content.contains(&format!("id=\"{control}\"")), "{control}");
            }
            assert!(content.contains("id=\"webhook-secret\" type=\"password\""));
            assert!(content.contains("id=\"pitr-run\" type=\"button\" data-admin"));
            assert!(!content.contains("onclick="));
        }
    }
    for uri in [
        "/v1/database",
        "/metrics",
        "/ready",
        "/openapi.json",
        "/dashboard/../metrics",
        "/dashboard/private",
        "/dashboard/app.js/other",
        "/v1/changes",
        "/v1/admin/webhooks",
        "/v1/collections/default/query",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 401, "{uri}");
    }
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/index/hnsw")
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    service.close().await.unwrap();
}

/// The graph explorer assets are public, hardened and served in every server
/// build; graph.js hides its own controls when the graph routes are absent.
#[tokio::test]
async fn graph_dashboard_assets_are_public_and_hardened() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::new(Database::create(directory.path().join("graph.vlite"), 3).unwrap());
    let token = "secret_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let app = authenticated_router(service.clone(), BearerToken::new(token).unwrap());
    for (uri, content_type, marker) in [
        ("/dashboard/graph.js", "text/javascript", "VLiteGraphTools"),
        ("/dashboard/graph.css", "text/css", "#graph"),
        ("/dashboard/graph3d.js", "text/javascript", "forceLayout"),
        ("/dashboard/ambience.js", "text/javascript", "WebGLRenderer"),
        (
            "/dashboard/three.min.js",
            "text/javascript",
            "WebGLRenderer",
        ),
        ("/dashboard/three.LICENSE", "text/plain", "MIT License"),
        ("/dashboard/theme.css", "text/css", "--vlite-background"),
        (
            "/dashboard/fonts/OFL-Outfit.txt",
            "text/plain",
            "SIL OPEN FONT LICENSE",
        ),
        (
            "/dashboard/fonts/OFL-JetBrainsMono.txt",
            "text/plain",
            "SIL OPEN FONT LICENSE",
        ),
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{uri}");
        let headers = response.headers();
        assert!(
            headers["content-type"]
                .to_str()
                .unwrap()
                .starts_with(content_type)
        );
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(headers["x-content-type-options"], "nosniff");
        let csp = headers["content-security-policy"].to_str().unwrap();
        assert!(csp.contains("frame-ancestors 'none'") && csp.contains("connect-src 'self'"));
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert!(std::str::from_utf8(&bytes).unwrap().contains(marker));
    }
    for uri in [
        "/dashboard/fonts/outfit-latin-wght-normal.woff2",
        "/dashboard/fonts/jetbrains-mono-latin-wght-normal.woff2",
    ] {
        let response = app
            .clone()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{uri}");
        assert_eq!(response.headers()["content-type"], "font/woff2");
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        assert!(
            response.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("font-src 'self'")
        );
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert!(bytes.starts_with(b"wOF2"), "{uri}");
        assert!(bytes.len() > 1000, "{uri}");
    }
    service.close().await.unwrap();
}

/// The dashboard paths `text` (served at `uri`) makes the browser load: the
/// page's `src`/`href` attributes, a stylesheet's `url()` (`@import` too), and
/// a script's `import("…")`, `new URL("…", …)` and `"/dashboard/…"` literals.
/// Relative ones resolve against `uri`'s directory; in-page fragments, data
/// URIs and other origins are not assets.
fn dashboard_references(uri: &str, text: &str) -> Vec<String> {
    fn between<'a>(text: &'a str, open: &str, close: char) -> Vec<&'a str> {
        text.match_indices(open)
            .filter_map(|(at, _)| {
                let rest = &text[at + open.len()..];
                rest.find(close).map(|end| &rest[..end])
            })
            .collect()
    }
    let mut found: Vec<String> = Vec::new();
    if uri == "/dashboard" {
        for open in ["src=\"", "href=\""] {
            found.extend(between(text, open, '"').into_iter().map(str::to_owned));
        }
    } else if uri.ends_with(".css") {
        for inner in between(text, "url(", ')') {
            found.push(inner.trim_matches(|c| c == '"' || c == '\'').to_owned());
        }
    } else {
        for open in ["import(\"", "new URL(\""] {
            found.extend(between(text, open, '"').into_iter().map(str::to_owned));
        }
        for rest in between(text, "\"/dashboard/", '"') {
            found.push(format!("/dashboard/{rest}"));
        }
    }
    let directory = &uri[..=uri.rfind('/').unwrap()];
    found
        .into_iter()
        .filter(|reference| {
            !["#", "data:", "http://", "https://", "mailto:"]
                .iter()
                .any(|skip| reference.starts_with(skip))
        })
        .map(|reference| {
            if reference.starts_with('/') {
                reference
            } else {
                format!("{directory}{}", reference.trim_start_matches("./"))
            }
        })
        .collect()
}

/// Regression guard: every asset the dashboard page loads, from index.html or
/// transitively from a served stylesheet or script, is answered 200 by the
/// real router without credentials, with its type and the dashboard hardening
/// headers. tenant-deployments.js was once referenced by index.html but never
/// routed (401 without a token, 404 with one), so admin-tools.js threw on load
/// and the whole Administration workspace was dead; the tours and node tests
/// serve src/dashboard statically and could not see it.
#[tokio::test]
async fn every_asset_the_dashboard_page_loads_is_served_without_credentials() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::new(Database::create(directory.path().join("assets.vlite"), 3).unwrap());
    let token = "secret_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let app = authenticated_router(service.clone(), BearerToken::new(token).unwrap());
    let mut pending = vec!["/dashboard".to_owned()];
    let mut served = std::collections::BTreeSet::new();
    while let Some(uri) = pending.pop() {
        if !served.insert(uri.clone()) {
            continue;
        }
        let response = app
            .clone()
            .oneshot(Request::builder().uri(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            200,
            "{uri} is loaded by the dashboard page, so it must be served without credentials"
        );
        let expected = match uri.rsplit_once('.').map(|(_, extension)| extension) {
            _ if uri == "/dashboard" => "text/html",
            Some("js") => "text/javascript",
            Some("css") => "text/css",
            Some("woff2") => "font/woff2",
            other => panic!("{uri}: unexpected dashboard asset type {other:?}"),
        };
        let headers = response.headers();
        assert!(
            headers["content-type"]
                .to_str()
                .unwrap()
                .starts_with(expected),
            "{uri}"
        );
        assert_eq!(headers["cache-control"], "no-store", "{uri}");
        assert_eq!(headers["x-content-type-options"], "nosniff", "{uri}");
        assert_eq!(headers["referrer-policy"], "no-referrer", "{uri}");
        let csp = headers["content-security-policy"].to_str().unwrap();
        assert!(
            csp.contains("frame-ancestors 'none'") && csp.contains("script-src 'self'"),
            "{uri}"
        );
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        if expected != "font/woff2" {
            pending.extend(dashboard_references(
                &uri,
                std::str::from_utf8(&bytes).unwrap(),
            ));
        }
    }
    // The crawl reaches every script tag and every transitive asset kind.
    for reached in [
        "/dashboard/style.css",
        "/dashboard/theme.css",
        "/dashboard/fonts/outfit-latin-wght-normal.woff2",
        "/dashboard/fonts/jetbrains-mono-latin-wght-normal.woff2",
        "/dashboard/graph.css",
        "/dashboard/console-tools.js",
        "/dashboard/tenant-deployments.js",
        "/dashboard/admin-tools.js",
        "/dashboard/navigation.js",
        "/dashboard/app.js",
        "/dashboard/observability.js",
        "/dashboard/graph.js",
        "/dashboard/graph3d.js",
        "/dashboard/ambience.js",
        "/dashboard/three.min.js",
    ] {
        assert!(
            served.contains(reached),
            "{reached} not reached: {served:?}"
        );
    }
    service.close().await.unwrap();
}

#[test]
fn dashboard_references_resolve_like_the_browser() {
    assert_eq!(
        dashboard_references(
            "/dashboard",
            r##"<link href="/dashboard/a.css"><a href="#top"></a><script src="/dashboard/b.js"></script>"##,
        ),
        ["/dashboard/b.js", "/dashboard/a.css"]
    );
    assert_eq!(
        dashboard_references(
            "/dashboard/style.css",
            r#"@import url("theme.css"); src: url('fonts/f.woff2'); fill: url(#x)"#,
        ),
        ["/dashboard/theme.css", "/dashboard/fonts/f.woff2"]
    );
    assert_eq!(
        dashboard_references(
            "/dashboard/graph.js",
            r#"import("./three.min.js"); new URL("graph3d.js", base); h("link", { href: "/dashboard/graph.css" })"#,
        ),
        [
            "/dashboard/three.min.js",
            "/dashboard/graph3d.js",
            "/dashboard/graph.css"
        ]
    );
}
