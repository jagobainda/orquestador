use std::net::Ipv4Addr;
use std::path::Path;
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::extract::ws::WebSocketUpgrade;
use axum::http::header::{
    CACHE_CONTROL, CONNECTION, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, HOST, LOCATION,
    ORIGIN, REFERRER_POLICY, SEC_WEBSOCKET_KEY, SEC_WEBSOCKET_VERSION, SET_COOKIE, UPGRADE,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::request::Builder;
use axum::http::{Method, Request, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use orq_server::auth::{self, Auth};
use orq_server::error::ApiError;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::task::block_in_place;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Error, HandshakeError};
use tower::ServiceExt;

const PORT: u16 = 4317;
const HOST_VALUE: &str = "127.0.0.1:4317";
const ORIGIN_VALUE: &str = "http://127.0.0.1:4317";
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self' ws://127.0.0.1:4317; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";
const COOKIE_ATTRIBUTES: &str = "; HttpOnly; SameSite=Strict; Path=/";
const UNAUTHENTICATED_TEXT: &str = "Abre de nuevo el enlace de arranque.";
const RUN_WS: &str = "/api/v1/runs/33333333-3333-4333-8333-333333333333/ws";
const IO_LIMIT: Duration = Duration::from_secs(5);

fn api() -> Router {
    Router::new()
        .route(
            "/capabilities",
            get(|| async { Json(json!({"nativeFolderPicker": false})) }),
        )
        .route("/runs", post(|| async { StatusCode::CREATED }))
        .route(
            "/runs/{run_id}/ws",
            get(|upgrade: WebSocketUpgrade| async move { upgrade.on_upgrade(|_| async {}) }),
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

fn upgrade(builder: Builder) -> Builder {
    builder
        .header(CONNECTION, "upgrade")
        .header(UPGRADE, "websocket")
        .header(SEC_WEBSOCKET_VERSION, "13")
        .header(SEC_WEBSOCKET_KEY, "dGhlIHNhbXBsZSBub25jZQ==")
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
    let set_cookie = response.headers()[SET_COOKIE].to_str().unwrap();
    set_cookie
        .strip_suffix(COOKIE_ATTRIBUTES)
        .expect("exact cookie attributes")
        .to_owned()
}

fn credential(session: &str) -> &str {
    session.strip_prefix("orq_4317=").unwrap()
}

#[tokio::test]
async fn launch_token_becomes_a_distinct_http_only_session_cookie() {
    let (app, token) = app();
    let response = send(&app, request(Method::GET, &launch(&token))).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()[LOCATION], "/");
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    let set_cookie = response.headers()[SET_COOKIE].to_str().unwrap();
    let credential = set_cookie
        .strip_prefix("orq_4317=")
        .and_then(|rest| rest.strip_suffix(COOKIE_ATTRIBUTES))
        .unwrap();
    assert_eq!(credential.len(), 32);
    assert!(
        credential
            .chars()
            .all(|character| character.is_ascii_hexdigit())
    );
    assert_ne!(credential, token);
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
            request(Method::GET, &launch(&token)).header(COOKIE, &session),
        )
        .await,
    )
    .await;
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
        assert!(!response.headers().contains_key(SET_COOKIE));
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
            Request::builder().uri("/api/v1/capabilities"),
            Request::builder().uri("/"),
            Request::builder().method(Method::POST).uri("/api/v1/runs"),
            upgrade(Request::builder().uri(RUN_WS)),
        ] {
            let builder = builder
                .header(HOST, host)
                .header(ORIGIN, ORIGIN_VALUE)
                .header(COOKIE, &session);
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
            request(Method::GET, "/api/v1/capabilities"),
            request(Method::GET, "/"),
            request(Method::POST, "/api/v1/runs"),
            upgrade(request(Method::GET, RUN_WS)),
        ] {
            let builder = builder.header(ORIGIN, origin).header(COOKIE, &session);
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
        let builder = request(method, "/api/v1/runs").header(COOKIE, &session);
        assert_error(
            send(&app, builder).await,
            StatusCode::FORBIDDEN,
            "forbidden_origin",
        )
        .await;
    }
    let response = send(
        &app,
        request(Method::POST, "/api/v1/runs")
            .header(ORIGIN, ORIGIN_VALUE)
            .header(COOKIE, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
}

#[tokio::test]
async fn safe_reads_and_navigation_need_no_origin() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    let response = send(
        &app,
        request(Method::GET, "/api/v1/capabilities").header(COOKIE, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert_eq!(
        serde_json::from_slice::<Value>(&body(response).await).unwrap(),
        json!({"nativeFolderPicker": false})
    );
    let response = send(&app, request(Method::GET, "/").header(COOKIE, &session)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = send(
        &app,
        request(Method::GET, "/api/v1/capabilities")
            .header(ORIGIN, ORIGIN_VALUE)
            .header(COOKIE, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn websocket_upgrades_require_origin_and_session() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    assert_error(
        send(
            &app,
            upgrade(request(Method::GET, RUN_WS)).header(COOKIE, &session),
        )
        .await,
        StatusCode::FORBIDDEN,
        "forbidden_origin",
    )
    .await;
    for cookie in [None, Some("orq_4317=wrong".to_owned())] {
        let builder = upgrade(request(Method::GET, RUN_WS)).header(ORIGIN, ORIGIN_VALUE);
        let builder = match cookie {
            Some(cookie) => builder.header(COOKIE, cookie),
            None => builder,
        };
        assert_error(
            send(&app, builder).await,
            StatusCode::UNAUTHORIZED,
            "authentication_required",
        )
        .await;
    }
}

#[tokio::test]
async fn requests_without_a_valid_session_are_unauthorized() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    let valid = credential(&session).to_owned();
    let cookies = [
        None,
        Some("orq_4317=wrong".to_owned()),
        Some(format!("orq_4317={token}")),
        Some(format!("orq_4318={valid}")),
        Some(format!("orq_4317={valid}x")),
        Some(format!("other={valid}")),
    ];
    for cookie in cookies {
        let with_cookie = |builder: Builder| match &cookie {
            Some(cookie) => builder.header(COOKIE, cookie),
            None => builder,
        };
        for uri in ["/api/v1/capabilities", "/api/v1/missing"] {
            assert_error(
                send(&app, with_cookie(request(Method::GET, uri))).await,
                StatusCode::UNAUTHORIZED,
                "authentication_required",
            )
            .await;
        }
        for uri in ["/", "/index.html", "/assets/missing.js", "/missing"] {
            assert_unauthenticated_page(send(&app, with_cookie(request(Method::GET, uri))).await)
                .await;
        }
    }
    let response = send(
        &app,
        request(Method::GET, "/api/v1/capabilities")
            .header(COOKIE, format!("theme=light; {session}; lang=es")),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn embedded_assets_are_served_with_their_media_type() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    let dist = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist");
    let response = send(&app, request(Method::GET, "/").header(COOKIE, &session)).await;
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
        let response = send(
            &app,
            request(Method::GET, &format!("/assets/{name}")).header(COOKIE, &session),
        )
        .await;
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
        "/runs/33333333-3333-4333-8333-333333333333",
        "/assets/missing.js",
        "/../../Cargo.toml",
        "/assets/../../../Cargo.toml",
        "/%2e%2e/%2e%2e/Cargo.toml",
    ] {
        let response = send(&app, request(Method::GET, uri).header(COOKIE, &session)).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
        assert!(body(response).await.is_empty());
    }
    assert_error(
        send(
            &app,
            request(Method::GET, "/api/v1/missing").header(COOKIE, &session),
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

fn websocket_status(port: u16, origin: &str, cookie: &str) -> (StatusCode, String) {
    let mut request = format!("ws://127.0.0.1:{port}{RUN_WS}")
        .into_client_request()
        .unwrap();
    let headers = request.headers_mut();
    headers.insert(ORIGIN, origin.parse().unwrap());
    headers.insert(COOKIE, cookie.parse().unwrap());
    let stream = std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_read_timeout(Some(IO_LIMIT)).unwrap();
    let (status, headers) = block_in_place(|| match tungstenite::client(request, stream) {
        Ok((_, response)) => (response.status(), response.headers().clone()),
        Err(HandshakeError::Failure(Error::Http(response))) => {
            (response.status(), response.headers().clone())
        }
        Err(error) => panic!("{error}"),
    });
    let policy = headers
        .get(CONTENT_SECURITY_POLICY)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    (status, policy)
}

#[tokio::test(flavor = "multi_thread")]
async fn loopback_launch_link_bootstraps_a_websocket_session() {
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
    let server = tokio::spawn(async move {
        axum::serve(listener, auth::router(api(), auth))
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
    let set_cookie = header_line(&launched, "set-cookie");
    let session = set_cookie.strip_suffix(COOKIE_ATTRIBUTES).unwrap();
    assert!(session.starts_with(&format!("orq_{port}=")));
    let (rejected, _) = websocket_status(port, "http://evil.example", session);
    assert_eq!(rejected, StatusCode::FORBIDDEN);
    let (upgraded, policy) = websocket_status(port, &origin, session);
    assert_eq!(upgraded, StatusCode::SWITCHING_PROTOCOLS);
    assert!(policy.contains(&format!("connect-src 'self' ws://127.0.0.1:{port};")));
    stop.send(()).unwrap();
    timeout(IO_LIMIT, server).await.unwrap().unwrap().unwrap();
}
