use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{Query, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, LOCATION, ORIGIN, REFERRER_POLICY,
    UPGRADE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::assets;
use crate::error::ApiError;

const SESSION_HEADER: HeaderName = HeaderName::from_static("x-orq-session");
const TICKET_LIFETIME: Duration = Duration::from_secs(30);
const UNAUTHENTICATED_PAGE: &str = "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>Orquestador Desktop</title></head><body><p>Abre de nuevo el enlace de arranque.</p></body></html>";

pub struct Auth {
    host: String,
    origin: String,
    session: String,
    csp: HeaderValue,
    launch_token: Mutex<Option<String>>,
    tickets: Mutex<Vec<(String, Instant)>>,
}

#[derive(Deserialize)]
struct LaunchQuery {
    token: String,
}

#[derive(Deserialize)]
struct TicketQuery {
    ticket: String,
}

impl Auth {
    pub fn new(port: u16) -> (Arc<Self>, String) {
        let launch_token = random_secret();
        let csp = format!(
            "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self' ws://127.0.0.1:{port}; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'"
        );
        let auth = Self {
            host: format!("127.0.0.1:{port}"),
            origin: format!("http://127.0.0.1:{port}"),
            session: random_secret(),
            csp: HeaderValue::from_str(&csp).expect("valid CSP header"),
            launch_token: Mutex::new(Some(launch_token.clone())),
            tickets: Mutex::new(Vec::new()),
        };
        (Arc::new(auth), launch_token)
    }

    pub fn launch_url(&self, token: &str) -> String {
        format!("{}/auth?token={token}", self.origin)
    }

    fn check_host(&self, headers: &HeaderMap) -> Result<(), ApiError> {
        match single_header(headers, &HOST) {
            Ok(Some(host)) if host == self.host => Ok(()),
            _ => Err(ApiError::new(
                StatusCode::MISDIRECTED_REQUEST,
                "invalid_host",
                "Host no permitido.",
            )),
        }
    }

    fn check_origin(&self, request: &Request) -> Result<(), ApiError> {
        let forbidden = || {
            ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "Origen no permitido.",
            )
        };
        match single_header(request.headers(), &ORIGIN).map_err(|()| forbidden())? {
            Some(origin) if origin == self.origin => Ok(()),
            Some(_) => Err(forbidden()),
            None if requires_origin(request) => Err(forbidden()),
            None => Ok(()),
        }
    }

    fn exchange(&self, request: &Request) -> Response {
        let Ok(Query(query)) = Query::<LaunchQuery>::try_from_uri(request.uri()) else {
            return unauthenticated(request);
        };
        let mut launch_token = self.launch_token.lock().expect("launch token lock");
        let matches = launch_token
            .as_deref()
            .is_some_and(|expected| secrets_equal(expected, &query.token));
        if !matches || request.method() != Method::GET {
            return unauthenticated(request);
        }
        launch_token.take();
        let location = format!("/#session={}", self.session);
        let mut response = StatusCode::SEE_OTHER.into_response();
        let headers = response.headers_mut();
        headers.insert(
            LOCATION,
            HeaderValue::from_str(&location).expect("valid location header"),
        );
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }

    fn is_authorized(&self, request: &Request) -> bool {
        if request.headers().contains_key(UPGRADE) {
            return self.redeem_ticket(request.uri());
        }
        matches!(
            single_header(request.headers(), &SESSION_HEADER),
            Ok(Some(session)) if secrets_equal(&self.session, session)
        )
    }

    fn issue_ticket(&self) -> String {
        let ticket = random_secret();
        self.live_tickets().push((ticket.clone(), Instant::now()));
        ticket
    }

    fn redeem_ticket(&self, uri: &Uri) -> bool {
        let Ok(Query(query)) = Query::<TicketQuery>::try_from_uri(uri) else {
            return false;
        };
        let mut tickets = self.live_tickets();
        tickets
            .iter()
            .position(|(ticket, _)| secrets_equal(ticket, &query.ticket))
            .map(|index| tickets.swap_remove(index))
            .is_some()
    }

    fn live_tickets(&self) -> MutexGuard<'_, Vec<(String, Instant)>> {
        let mut tickets = self.tickets.lock().expect("ticket lock");
        tickets.retain(|(_, issued)| issued.elapsed() < TICKET_LIFETIME);
        tickets
    }
}

pub fn router(api: Router, auth: Arc<Auth>) -> Router {
    Router::new()
        .route("/api/v1/ws-tickets", post(issue_ticket))
        .with_state(Arc::clone(&auth))
        .nest("/api/v1", api)
        .fallback(assets::serve)
        .layer(middleware::from_fn_with_state(auth, guard))
}

pub async fn guard(State(auth): State<Arc<Auth>>, request: Request, next: Next) -> Response {
    let mut response = authorize(&auth, request, next).await;
    let headers = response.headers_mut();
    headers.insert(CONTENT_SECURITY_POLICY, auth.csp.clone());
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
}

async fn issue_ticket(State(auth): State<Arc<Auth>>) -> Json<Value> {
    Json(json!({"ticket": auth.issue_ticket()}))
}

async fn authorize(auth: &Auth, request: Request, next: Next) -> Response {
    if let Err(error) = auth.check_host(request.headers()) {
        return no_store(error.into_response());
    }
    if let Err(error) = auth.check_origin(&request) {
        return no_store(error.into_response());
    }
    if request.uri().path() == "/auth" {
        return auth.exchange(&request);
    }
    if !is_api(&request) {
        return next.run(request).await;
    }
    if !auth.is_authorized(&request) {
        return unauthenticated(&request);
    }
    no_store(next.run(request).await)
}

fn unauthenticated(request: &Request) -> Response {
    let response = if is_api(request) {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "authentication_required",
            "Abre de nuevo el enlace de arranque.",
        )
        .into_response()
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(CONTENT_TYPE, "text/html; charset=utf-8")],
            UNAUTHENTICATED_PAGE,
        )
            .into_response()
    };
    no_store(response)
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn is_api(request: &Request) -> bool {
    request.uri().path().starts_with("/api/")
}

fn requires_origin(request: &Request) -> bool {
    let safe = matches!(*request.method(), Method::GET | Method::HEAD);
    !safe || request.headers().contains_key(UPGRADE)
}

fn single_header<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Result<Option<&'a str>, ()> {
    let mut values = headers.get_all(name).iter();
    let first = values.next();
    if values.next().is_some() {
        return Err(());
    }
    first
        .map(|value| value.to_str().map_err(|_| ()))
        .transpose()
}

fn secrets_equal(expected: &str, candidate: &str) -> bool {
    expected.as_bytes().ct_eq(candidate.as_bytes()).into()
}

fn random_secret() -> String {
    Uuid::new_v4().simple().to_string()
}
