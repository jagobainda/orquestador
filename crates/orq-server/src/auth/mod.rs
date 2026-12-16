use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::{Query, Request, State};
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, LOCATION, ORIGIN, REFERRER_POLICY,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::assets;
use crate::error::ApiError;

const SESSION_HEADER: HeaderName = HeaderName::from_static("x-orq-session");
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";
const UNAUTHENTICATED_PAGE: &str = "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>Orquestador Desktop</title></head><body><p>Abre de nuevo el enlace de arranque.</p></body></html>";

pub struct Auth {
    host: String,
    origin: String,
    session: String,
    session_location: HeaderValue,
    launch_token: Mutex<Option<String>>,
}

#[derive(Deserialize)]
struct LaunchQuery {
    token: String,
}

impl Auth {
    pub fn new(port: u16) -> (Arc<Self>, String) {
        let launch_token = random_secret();
        let session = random_secret();
        let session_location =
            HeaderValue::from_str(&format!("/#session={session}")).expect("valid location header");
        let auth = Self {
            host: format!("127.0.0.1:{port}"),
            origin: format!("http://127.0.0.1:{port}"),
            session,
            session_location,
            launch_token: Mutex::new(Some(launch_token.clone())),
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
        if request.method() != Method::GET {
            return unauthenticated(request);
        }
        let Ok(Query(query)) = Query::<LaunchQuery>::try_from_uri(request.uri()) else {
            return unauthenticated(request);
        };
        let exchanged = {
            let mut launch_token = self
                .launch_token
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let matches = launch_token
                .as_deref()
                .is_some_and(|expected| secrets_equal(expected, &query.token));
            if matches {
                launch_token.take();
            }
            matches
        };
        if !exchanged {
            return unauthenticated(request);
        }
        let mut response = StatusCode::SEE_OTHER.into_response();
        let headers = response.headers_mut();
        headers.insert(LOCATION, self.session_location.clone());
        headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }

    fn is_authorized(&self, request: &Request) -> bool {
        matches!(
            single_header(request.headers(), &SESSION_HEADER),
            Ok(Some(session)) if secrets_equal(&self.session, session)
        )
    }
}

pub fn router(api: Router, auth: Arc<Auth>) -> Router {
    Router::new()
        .nest("/api/v1", api)
        .fallback(assets::serve)
        .layer(middleware::from_fn_with_state(auth, guard))
}

pub async fn guard(State(auth): State<Arc<Auth>>, request: Request, next: Next) -> Response {
    let mut response = authorize(&auth, request, next).await;
    let headers = response.headers_mut();
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    response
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
    !matches!(*request.method(), Method::GET | Method::HEAD)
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

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use axum::body::Body;

    use super::*;

    #[test]
    fn exchange_recovers_from_a_poisoned_launch_token_mutex() {
        let (auth, token) = Auth::new(4317);
        let poisoned = catch_unwind(AssertUnwindSafe(|| {
            let _guard = auth.launch_token.lock().unwrap();
            panic!("poison");
        }));
        assert!(poisoned.is_err());

        let request = Request::builder()
            .method(Method::GET)
            .uri(format!("/auth?token={token}"))
            .body(Body::empty())
            .unwrap();
        let response = auth.exchange(&request);
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[LOCATION], auth.session_location);
        assert_eq!(response.headers()[CACHE_CONTROL], "no-store");

        let replay = Request::builder()
            .method(Method::GET)
            .uri(format!("/auth?token={token}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(auth.exchange(&replay).status(), StatusCode::UNAUTHORIZED);
    }
}
