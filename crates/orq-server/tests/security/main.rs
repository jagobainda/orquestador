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
use axum::http::{HeaderName, Method, Request, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use orq_core::projection::{FramePayload, RunState};
use orq_engine::store::app::AppStore;
use orq_engine::store::paths::{DataRoot, PathEnv};
use orq_server::auth::{self, Auth};
use orq_server::error::ApiError;
use orq_server::{ServerOptions, bind};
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
const SESSION: HeaderName = HeaderName::from_static("x-orq-session");
const SESSION_LOCATION: &str = "/#session=";
const TICKETS: &str = "/api/v1/ws-tickets";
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

async fn ticket(app: &Router, session: &str) -> String {
    let response = send(
        app,
        request(Method::POST, TICKETS)
            .header(ORIGIN, ORIGIN_VALUE)
            .header(SESSION, session),
    )
    .await;
    issued_ticket(response).await
}

async fn issued_ticket(response: Response) -> String {
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    let issued: Value = serde_json::from_slice(&body(response).await).unwrap();
    issued["ticket"].as_str().unwrap().to_owned()
}

fn with_ticket(ticket: &str) -> String {
    format!("{RUN_WS}?after=0&ticket={ticket}")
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
            Request::builder().uri("/api/v1/capabilities"),
            Request::builder().uri("/"),
            Request::builder().method(Method::POST).uri("/api/v1/runs"),
            upgrade(Request::builder().uri(RUN_WS)),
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
            request(Method::GET, "/api/v1/capabilities"),
            request(Method::GET, "/"),
            request(Method::POST, "/api/v1/runs"),
            upgrade(request(Method::GET, RUN_WS)),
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
        let builder = request(method, "/api/v1/runs").header(SESSION, &session);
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
            .header(SESSION, &session),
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
        request(Method::GET, "/api/v1/capabilities").header(SESSION, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert_eq!(
        serde_json::from_slice::<Value>(&body(response).await).unwrap(),
        json!({"nativeFolderPicker": false})
    );
    let response = send(&app, request(Method::GET, "/")).await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = send(
        &app,
        request(Method::GET, "/api/v1/capabilities")
            .header(ORIGIN, ORIGIN_VALUE)
            .header(SESSION, &session),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn websocket_upgrades_require_origin_and_a_ticket() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    let issued = ticket(&app, &session).await;
    assert_error(
        send(&app, upgrade(request(Method::GET, &with_ticket(&issued)))).await,
        StatusCode::FORBIDDEN,
        "forbidden_origin",
    )
    .await;
    for target in [
        RUN_WS.to_owned(),
        with_ticket("wrong"),
        with_ticket(&session),
        with_ticket(&token),
        format!("{}x", with_ticket(&issued)),
    ] {
        let builder = upgrade(request(Method::GET, &target))
            .header(ORIGIN, ORIGIN_VALUE)
            .header(SESSION, &session)
            .header(COOKIE, format!("orq_4317={session}"));
        assert_error(
            send(&app, builder).await,
            StatusCode::UNAUTHORIZED,
            "authentication_required",
        )
        .await;
    }
    assert_ne!(issued, ticket(&app, &session).await);
}

#[tokio::test]
async fn tickets_are_issued_only_to_the_session() {
    let (app, token) = app();
    let session = login(&app, &token).await;
    for builder in [
        request(Method::POST, TICKETS).header(ORIGIN, ORIGIN_VALUE),
        request(Method::POST, TICKETS)
            .header(ORIGIN, ORIGIN_VALUE)
            .header(COOKIE, format!("orq_4317={session}")),
        request(Method::POST, TICKETS)
            .header(ORIGIN, ORIGIN_VALUE)
            .header(SESSION, &token),
    ] {
        assert_error(
            send(&app, builder).await,
            StatusCode::UNAUTHORIZED,
            "authentication_required",
        )
        .await;
    }
    assert_error(
        send(
            &app,
            request(Method::POST, TICKETS).header(SESSION, &session),
        )
        .await,
        StatusCode::FORBIDDEN,
        "forbidden_origin",
    )
    .await;
    let issued = ticket(&app, &session).await;
    assert_eq!(issued.len(), 32);
    assert_ne!(issued, session);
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
        for uri in ["/api/v1/capabilities", "/api/v1/missing"] {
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
        request(Method::GET, "/api/v1/capabilities").header(SESSION, &session),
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
        "/runs/33333333-3333-4333-8333-333333333333",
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

fn websocket_status(port: u16, origin: &str, ticket: &str) -> (StatusCode, String) {
    let mut request = format!("ws://127.0.0.1:{port}{}", with_ticket(ticket))
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert(ORIGIN, origin.parse().unwrap());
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
    let app = auth::router(api(), auth);
    let served = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, served)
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
    let issue = Request::builder()
        .method(Method::POST)
        .uri(TICKETS)
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(ORIGIN, &origin)
        .header(SESSION, session)
        .body(Body::empty())
        .unwrap();
    let issued = issued_ticket(app.oneshot(issue).await.unwrap()).await;
    let (rejected, _) = websocket_status(port, "http://evil.example", &issued);
    assert_eq!(rejected, StatusCode::FORBIDDEN);
    let (upgraded, policy) = websocket_status(port, &origin, &issued);
    assert_eq!(upgraded, StatusCode::SWITCHING_PROTOCOLS);
    assert!(policy.contains(&format!("connect-src 'self' ws://127.0.0.1:{port};")));
    let (reused, _) = websocket_status(port, &origin, &issued);
    assert_eq!(reused, StatusCode::UNAUTHORIZED);
    stop.send(()).unwrap();
    timeout(IO_LIMIT, server).await.unwrap().unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn run_pause_and_resume_need_the_host_the_session_the_origin_and_a_live_run() {
    let dir = tempfile::tempdir().unwrap();
    let root = DataRoot::resolve(&PathEnv {
        data_dir: Some(dir.path().join("datos").into()),
        ..PathEnv::default()
    })
    .unwrap();
    let ended = {
        let mut store = AppStore::open(&root).unwrap();
        let project = store.open_project(dir.path().to_str().unwrap()).unwrap();
        let FramePayload::RunUpdated(run) = store.create_run(project.id).unwrap().payload else {
            panic!("run frame expected");
        };
        store.transition(run.id, RunState::Running).unwrap();
        store.transition(run.id, RunState::Paused).unwrap();
        run.id
    };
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
    for control in ["pause", "resume"] {
        let target = |run: &str| format!("/api/v1/runs/{run}/{control}");
        let missing_origin =
            call(Method::POST, &target(&ended.to_string())).header(SESSION, &session);
        assert_error(
            oneshot(missing_origin).await.unwrap(),
            StatusCode::FORBIDDEN,
            "forbidden_origin",
        )
        .await;
        let missing_session =
            call(Method::POST, &target(&ended.to_string())).header(ORIGIN, &origin);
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
            let misdirected = Request::builder()
                .method(Method::POST)
                .uri(target(&ended.to_string()))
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
        let cross_site = call(Method::POST, &target(&ended.to_string()))
            .header(ORIGIN, "http://evil.example")
            .header(CONTENT_TYPE, "text/plain");
        assert_error(
            oneshot(cross_site).await.unwrap(),
            StatusCode::FORBIDDEN,
            "forbidden_origin",
        )
        .await;
        let oversized = call(Method::POST, &target(&ended.to_string()))
            .header(ORIGIN, &origin)
            .header(SESSION, &session)
            .header(CONTENT_TYPE, "text/plain")
            .body(Body::from(vec![b'x'; 2 << 20]))
            .unwrap();
        let ignored = app.clone().oneshot(oversized).await.unwrap();
        assert_eq!(ignored.status(), StatusCode::CONFLICT);
        let error: Value = serde_json::from_slice(&body(ignored).await).unwrap();
        assert_eq!(
            error["error"],
            json!({"code": "run_inactive", "message": "La ejecución no está activa."})
        );
        for (run, status, code) in [
            (
                "99999999-9999-4999-8999-999999999999".to_owned(),
                StatusCode::NOT_FOUND,
                "not_found",
            ),
            ("no-es-uuid".to_owned(), StatusCode::NOT_FOUND, "not_found"),
            (ended.to_string(), StatusCode::CONFLICT, "run_inactive"),
        ] {
            let builder = call(Method::POST, &target(&run))
                .header(ORIGIN, &origin)
                .header(SESSION, &session);
            assert_error(oneshot(builder).await.unwrap(), status, code).await;
        }
    }
}
