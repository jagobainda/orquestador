use std::net::Ipv4Addr;
use std::path::Path;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, ETAG, HOST, IF_MATCH, LOCATION,
    ORIGIN, REFERRER_POLICY, SET_COOKIE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::request::Builder;
use axum::http::{HeaderName, Method, Request, StatusCode};
use axum::response::Response;
use axum::routing::{get, patch};
use axum::{Json, Router};
use orq_engine::store::paths::{DataRoot, PathEnv};
use orq_server::auth::{self, Auth};
use orq_server::error::ApiError;
use orq_server::{ServerOptions, bind};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::time::timeout;
use tower::ServiceExt;

const PORT: u16 = 4317;
const HOST_VALUE: &str = "127.0.0.1:4317";
const ORIGIN_VALUE: &str = "http://127.0.0.1:4317";
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";
const SESSION: HeaderName = HeaderName::from_static("x-orq-session");
const SESSION_LOCATION: &str = "/#session=";
const UNAUTHENTICATED_TEXT: &str = "Abre de nuevo el enlace de arranque.";
const PROVIDERS: &str = "/api/v1/providers";
const PROVIDER: &str = "/api/v1/providers/codex";
const IO_LIMIT: Duration = Duration::from_secs(5);

fn api() -> Router {
    Router::new()
        .route(
            "/providers",
            get(|| async { Json(json!({"providers": []})) }),
        )
        .route(
            "/providers/{provider_id}",
            patch(|| async { StatusCode::NO_CONTENT }),
        )
        .fallback(|| async { ApiError::not_found() })
}

fn app() -> (Router, String) {
    let (auth, token) = Auth::new(PORT);
    (auth::router(api(), auth), token)
}

fn request(method: Method, uri: &str) -> Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(HOST, HOST_VALUE)
}

fn launch(token: &str) -> String {
    format!("/auth?token={token}")
}

async fn send(app: &Router, builder: Builder) -> Response {
    let response = app
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let headers = response.headers();
    assert_eq!(headers[CONTENT_SECURITY_POLICY], CSP);
    assert_eq!(headers[X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[REFERRER_POLICY], "no-referrer");
    response
}

async fn body(response: Response) -> Vec<u8> {
    to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec()
}

async fn assert_error(response: Response, status: StatusCode, code: &str) {
    assert_eq!(response.status(), status);
    assert_eq!(response.headers()[CONTENT_TYPE], "application/json");
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert!(!response.headers().contains_key(SET_COOKIE));
    let error: Value = serde_json::from_slice(&body(response).await).unwrap();
    assert_eq!(error["error"]["code"], code);
    assert!(
        error["error"]["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty())
    );
}

async fn assert_unauthenticated_page(response: Response) {
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert!(!response.headers().contains_key(SET_COOKIE));
    let page = String::from_utf8(body(response).await).unwrap();
    assert!(page.contains(UNAUTHENTICATED_TEXT));
    assert!(!page.to_ascii_lowercase().contains("<script"));
}

async fn login(app: &Router, token: &str) -> String {
    let response = send(app, request(Method::GET, &launch(token))).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    session_from(&response)
}

fn session_from(response: &Response) -> String {
    response.headers()[LOCATION]
        .to_str()
        .unwrap()
        .strip_prefix(SESSION_LOCATION)
        .expect("session fragment")
        .to_owned()
}

#[tokio::test]
async fn launch_token_becomes_a_distinct_session_secret_only_the_page_can_read() {
    let (app, token) = app();
    let response = send(&app, request(Method::GET, &launch(&token))).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert!(!response.headers().contains_key(SET_COOKIE));
    let session = session_from(&response);
    assert_eq!(session.len(), 32);
    assert!(
        session
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    );
    assert_ne!(session, token);
    assert!(body(response).await.is_empty());
}

#[tokio::test]
async fn every_launch_gets_fresh_secrets() {
    let (first, first_token) = app();
    let (second, second_token) = app();
    assert_ne!(first_token, second_token);
    assert_ne!(
        login(&first, &first_token).await,
        login(&second, &second_token).await
    );
}

#[tokio::test]
async fn launch_token_is_single_use() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    assert_unauthenticated_page(send(&app, request(Method::GET, &launch(&token))).await).await;
    assert_unauthenticated_page(
        send(
            &app,
            request(Method::GET, &launch(&token)).header(SESSION, &session),
        )
        .await,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_launch_exchanges_consume_the_token_once() {
    let (app, token) = app();
    let uri = launch(&token);
    let mut handles = Vec::new();
    for _ in 0..8 {
        let app = app.clone();
        let uri = uri.clone();
        handles.push(tokio::spawn(async move {
            send(&app, request(Method::GET, &uri)).await.status()
        }));
    }
    let mut succeeded = 0;
    let mut rejected = 0;
    for handle in handles {
        match handle.await.unwrap() {
            StatusCode::SEE_OTHER => succeeded += 1,
            StatusCode::UNAUTHORIZED => rejected += 1,
            other => panic!("unexpected status {other}"),
        }
    }
    assert_eq!(succeeded, 1);
    assert_eq!(rejected, 7);
}

#[tokio::test]
async fn invalid_launch_requests_keep_the_token_unused() {
    let (app, token) = app();
    let mut altered = token.clone();
    let last = if altered.pop() == Some('0') { '1' } else { '0' };
    altered.push(last);
    for uri in [
        launch(&altered),
        launch(""),
        "/auth".to_owned(),
        format!("/auth?token={token}&token={token}"),
        format!("/auth?token={token}x"),
    ] {
        assert_unauthenticated_page(send(&app, request(Method::GET, &uri)).await).await;
    }
    for method in [Method::POST, Method::HEAD] {
        let response = send(
            &app,
            request(method, &launch(&token)).header(ORIGIN, ORIGIN_VALUE),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(!response.headers().contains_key(LOCATION));
    }
    login(&app, &token).await;
}

#[tokio::test]
async fn foreign_hosts_are_misdirected_before_dispatch() {
    let (app, token) = app();
    let foreign = [
        "localhost:4317",
        "127.0.0.1",
        "127.0.0.1:4318",
        "127.0.0.2:4317",
        "[::1]:4317",
        "evil.example",
        "evil.example:4317",
    ];
    let launch_uri = launch(&token);
    for host in foreign {
        let builder = Request::builder().uri(&launch_uri).header(HOST, host);
        assert_error(
            send(&app, builder).await,
            StatusCode::MISDIRECTED_REQUEST,
            "invalid_host",
        )
        .await;
    }
    assert_error(
        send(&app, Request::builder().uri(&launch_uri)).await,
        StatusCode::MISDIRECTED_REQUEST,
        "invalid_host",
    )
    .await;
    assert_error(
        send(
            &app,
            request(Method::GET, &launch_uri).header(HOST, HOST_VALUE),
        )
        .await,
        StatusCode::MISDIRECTED_REQUEST,
        "invalid_host",
    )
    .await;
    let session = login(&app, &token).await;
    for host in foreign {
        for builder in [
            Request::builder().uri(PROVIDERS),
            Request::builder().uri("/"),
            Request::builder().method(Method::PATCH).uri(PROVIDER),
        ] {
            let builder = builder
                .header(HOST, host)
                .header(ORIGIN, ORIGIN_VALUE)
                .header(SESSION, &session);
            assert_error(
                send(&app, builder).await,
                StatusCode::MISDIRECTED_REQUEST,
                "invalid_host",
            )
            .await;
        }
    }
}

#[tokio::test]
async fn foreign_origins_are_forbidden_before_dispatch() {
    let (app, token) = app();
    let foreign = [
        "http://evil.example",
        "http://localhost:4317",
        "http://127.0.0.1:4318",
        "https://127.0.0.1:4317",
        "http://127.0.0.1:4317/",
        "http://127.0.0.1",
        "null",
        "",
    ];
    for origin in foreign {
        let builder = request(Method::GET, &launch(&token)).header(ORIGIN, origin);
        assert_error(
            send(&app, builder).await,
            StatusCode::FORBIDDEN,
            "forbidden_origin",
        )
        .await;
    }
    let duplicated = request(Method::GET, &launch(&token))
        .header(ORIGIN, ORIGIN_VALUE)
        .header(ORIGIN, ORIGIN_VALUE);
    assert_error(
        send(&app, duplicated).await,
        StatusCode::FORBIDDEN,
        "forbidden_origin",
    )
    .await;
    let session = login(&app, &token).await;
    for origin in foreign {
        for builder in [
            request(Method::GET, PROVIDERS),
            request(Method::GET, "/"),
            request(Method::PATCH, PROVIDER),
        ] {
            let builder = builder.header(ORIGIN, origin).header(SESSION, &session);
            assert_error(
                send(&app, builder).await,
                StatusCode::FORBIDDEN,
                "forbidden_origin",
            )
            .await;
        }
    }
}

#[tokio::test]
async fn mutations_require_an_exact_origin() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    for method in [
        Method::POST,
        Method::PATCH,
        Method::PUT,
        Method::DELETE,
        Method::OPTIONS,
    ] {
        let builder = request(method, PROVIDER).header(SESSION, &session);
        assert_error(
            send(&app, builder).await,
            StatusCode::FORBIDDEN,
            "forbidden_origin",
        )
        .await;
    }
    let response = send(
        &app,
        request(Method::PATCH, PROVIDER)
            .header(ORIGIN, ORIGIN_VALUE)
            .header(SESSION, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
}

#[tokio::test]
async fn safe_reads_and_navigation_need_no_origin() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    let response = send(
        &app,
        request(Method::GET, PROVIDERS).header(SESSION, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert_eq!(
        serde_json::from_slice::<Value>(&body(response).await).unwrap(),
        json!({"providers": []})
    );
    let response = send(&app, request(Method::GET, "/")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = send(
        &app,
        request(Method::GET, PROVIDERS)
            .header(ORIGIN, ORIGIN_VALUE)
            .header(SESSION, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn api_requests_without_the_session_header_are_unauthorized() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    let attempts = [
        vec![],
        vec![(SESSION, "wrong".to_owned())],
        vec![(SESSION, token.clone())],
        vec![(SESSION, format!("{session}x"))],
        vec![(SESSION, String::new())],
        vec![(SESSION, session.clone()), (SESSION, session.clone())],
        vec![(COOKIE, format!("orq_4317={session}"))],
        vec![(HeaderName::from_static("x-other"), session.clone())],
    ];
    for headers in attempts {
        for uri in [PROVIDERS, "/api/v1/missing"] {
            let builder = headers
                .iter()
                .fold(request(Method::GET, uri), |builder, (name, value)| {
                    builder.header(name, value)
                });
            assert_error(
                send(&app, builder).await,
                StatusCode::UNAUTHORIZED,
                "authentication_required",
            )
            .await;
        }
    }
    let response = send(
        &app,
        request(Method::GET, PROVIDERS).header(SESSION, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn embedded_assets_are_public_and_served_with_their_media_type() {
    let (app, _) = app();
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist");
    let response = send(&app, request(Method::GET, "/")).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CONTENT_TYPE], "text/html");
    assert_eq!(
        body(response).await,
        std::fs::read(dist.join("index.html")).unwrap()
    );
    let mut served = 0;
    for entry in std::fs::read_dir(dist.join("assets")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        let response = send(&app, request(Method::GET, &format!("/assets/{name}"))).await;
        assert_eq!(response.status(), StatusCode::OK);
        let expected = match path.extension().and_then(|extension| extension.to_str()) {
            Some("js") => Some("text/javascript"),
            Some("css") => Some("text/css"),
            _ => None,
        };
        if let Some(expected) = expected {
            assert_eq!(response.headers()[CONTENT_TYPE], expected);
        }
        assert_eq!(body(response).await, std::fs::read(&path).unwrap());
        served += 1;
    }
    assert!(served > 0);
}

#[tokio::test]
async fn unknown_paths_are_not_found() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    for uri in [
        "/missing",
        "/providers",
        "/assets/missing.js",
        "/../../Cargo.toml",
        "/assets/../../../Cargo.toml",
        "/%2e%2e/%2e%2e/Cargo.toml",
    ] {
        let response = send(&app, request(Method::GET, uri)).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        assert!(body(response).await.is_empty());
    }
    assert_error(
        send(
            &app,
            request(Method::GET, "/api/v1/missing").header(SESSION, &session),
        )
        .await,
        StatusCode::NOT_FOUND,
        "not_found",
    )
    .await;
}

async fn exchange_head(port: u16, head: &str) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut received = Vec::new();
    let mut buffer = [0; 1024];
    while !received.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = timeout(IO_LIMIT, stream.read(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        assert!(read > 0, "connection closed before the response head");
        received.extend_from_slice(&buffer[..read]);
    }
    String::from_utf8(received).unwrap()
}

fn header_line<'a>(head: &'a str, name: &str) -> &'a str {
    head.lines()
        .find_map(|line| {
            line.split_once(": ")
                .filter(|(key, _)| key.eq_ignore_ascii_case(name))
        })
        .map(|(_, value)| value)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn loopback_launch_link_bootstraps_a_session() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (auth, token) = Auth::new(port);
    let origin = format!("http://127.0.0.1:{port}");
    let launch_url = auth.launch_url(&token);
    assert_eq!(launch_url, format!("{origin}/auth?token={token}"));
    let (stop, stopped) = oneshot::channel::<()>();
    let shutdown = async {
        let _ = stopped.await;
    };
    let app = auth::router(api(), auth);
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown)
            .await
    });
    let launch_path = launch_url.strip_prefix(&origin).unwrap();
    let launched = exchange_head(
        port,
        &format!(
            "GET {launch_path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        ),
    )
    .await;
    assert!(launched.starts_with("HTTP/1.1 303 "));
    let session = header_line(&launched, "location")
        .strip_prefix(SESSION_LOCATION)
        .unwrap();
    let read = |origin: &str| {
        format!(
            "GET {PROVIDERS} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\nX-Orq-Session: {session}\r\nConnection: close\r\n\r\n"
        )
    };
    let rejected = exchange_head(port, &read("http://evil.example")).await;
    assert!(rejected.starts_with("HTTP/1.1 403 "), "{rejected}");
    let listed = exchange_head(port, &read(&origin)).await;
    assert!(listed.starts_with("HTTP/1.1 200 "), "{listed}");
    let policy = header_line(&listed, "content-security-policy");
    assert!(policy.contains("connect-src 'self';"), "{policy}");
    assert!(!policy.contains("ws:"), "{policy}");
    stop.send(()).unwrap();
    timeout(IO_LIMIT, server).await.unwrap().unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_toggle_needs_the_host_the_session_the_origin_and_the_revision() {
    let dir = tempfile::tempdir().unwrap();
    let root = DataRoot::resolve(&PathEnv {
        data_dir: Some(dir.path().join("datos").into()),
        ..PathEnv::default()
    })
    .unwrap();
    let server = bind(ServerOptions {
        data_root: Some(root),
        ..ServerOptions::default()
    })
    .await
    .unwrap();
    let origin = format!("http://127.0.0.1:{}", server.port());
    let host = origin.strip_prefix("http://").unwrap().to_owned();
    let app = server.router();
    let call = |method: Method, uri: &str| {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(HOST, &host)
    };
    let oneshot = |builder: Builder| app.clone().oneshot(builder.body(Body::empty()).unwrap());
    let launch = server.launch_url().strip_prefix(&origin).unwrap();
    let session = session_from(&oneshot(call(Method::GET, launch)).await.unwrap());
    let listed = oneshot(call(Method::GET, PROVIDERS).header(SESSION, &session))
        .await
        .unwrap();
    assert_eq!(listed.status(), StatusCode::OK);
    let revision = listed.headers()[ETAG].to_str().unwrap().to_owned();
    let toggle = |builder: Builder| {
        builder
            .header(IF_MATCH, &revision)
            .header(CONTENT_TYPE, "application/json")
    };

    let missing_origin = toggle(call(Method::PATCH, PROVIDER)).header(SESSION, &session);
    assert_error(
        oneshot(missing_origin).await.unwrap(),
        StatusCode::FORBIDDEN,
        "forbidden_origin",
    )
    .await;
    let missing_session = toggle(call(Method::PATCH, PROVIDER)).header(ORIGIN, &origin);
    assert_error(
        oneshot(missing_session).await.unwrap(),
        StatusCode::UNAUTHORIZED,
        "authentication_required",
    )
    .await;
    for foreign in [
        format!("localhost:{}", server.port()),
        "evil.example".into(),
    ] {
        let misdirected = toggle(Request::builder().method(Method::PATCH).uri(PROVIDER))
            .header(HOST, foreign)
            .header(ORIGIN, &origin)
            .header(SESSION, &session);
        assert_error(
            oneshot(misdirected).await.unwrap(),
            StatusCode::MISDIRECTED_REQUEST,
            "invalid_host",
        )
        .await;
    }
    let cross_site = call(Method::PATCH, PROVIDER)
        .header(ORIGIN, "http://evil.example")
        .header(CONTENT_TYPE, "text/plain");
    assert_error(
        oneshot(cross_site).await.unwrap(),
        StatusCode::FORBIDDEN,
        "forbidden_origin",
    )
    .await;
    let oversized = toggle(call(Method::PATCH, PROVIDER))
        .header(ORIGIN, &origin)
        .header(SESSION, &session)
        .body(Body::from(vec![b' '; 2 << 20]))
        .unwrap();
    assert_error(
        app.clone().oneshot(oversized).await.unwrap(),
        StatusCode::PAYLOAD_TOO_LARGE,
        "body_too_large",
    )
    .await;
    let unknown = toggle(call(Method::PATCH, "/api/v1/providers/inexistente"))
        .header(ORIGIN, &origin)
        .header(SESSION, &session)
        .body(Body::from(json!({"enabled": false}).to_string()))
        .unwrap();
    assert_error(
        app.clone().oneshot(unknown).await.unwrap(),
        StatusCode::NOT_FOUND,
        "not_found",
    )
    .await;
}
