//! Keeps other web pages out. The server runs uploaded bots, and Python bots run without a
//! sandbox (local trust, decision 0005), so any page the user visits must not be able to
//! upload or start one:
//!
//! - WebSockets are not covered by CORS: a page anywhere could open
//!   `ws://127.0.0.1:8770/api/bot`. So every WebSocket upgrade and every request that is not
//!   a plain read (GET/HEAD) needs an `Origin` of the server's own pages (or of the Vite dev
//!   server), or no `Origin` at all (curl, scripts: not a browser page).
//! - DNS rebinding makes a hostile name resolve to 127.0.0.1, so its pages count as same
//!   origin. So the `Host` header must be the server's own address (on a loopback bind:
//!   `127.0.0.1`, `localhost` or `[::1]` with the port).
//! - Other machines (a server started with `--bind` on a network address) are not browser
//!   pages either, and a program there can send any `Host` and no `Origin`. So writes and
//!   WebSocket upgrades are accepted only from this machine; others may read and follow
//!   `/api/live` (M7 security review: uploading a Python bot and starting a season would
//!   otherwise run code here for anyone on the network).

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Request};
use axum::http::{header, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

#[derive(Clone)]
pub struct Allowed {
    /// Acceptable `Host` values.
    pub hosts: Vec<String>,
    /// Acceptable `Origin` values.
    pub origins: Vec<String>,
}

impl Allowed {
    pub fn for_addr(addr: std::net::SocketAddr) -> Allowed {
        let port = addr.port();
        let mut hosts = vec![
            format!("127.0.0.1:{port}"),
            format!("localhost:{port}"),
            format!("[::1]:{port}"),
        ];
        if !addr.ip().is_loopback() && !addr.ip().is_unspecified() {
            hosts.push(addr.to_string());
        }
        let mut origins: Vec<String> = hosts.iter().map(|h| format!("http://{h}")).collect();
        // the Vite dev server proxies /api here (web/app/vite.config.ts)
        for dev in ["127.0.0.1:5173", "localhost:5173"] {
            origins.push(format!("http://{dev}"));
        }
        Allowed { hosts, origins }
    }
}

fn deny(why: &str) -> Response {
    (StatusCode::FORBIDDEN, why.to_string()).into_response()
}

pub async fn check(
    axum::extract::State(allowed): axum::extract::State<Allowed>,
    req: Request,
    next: Next,
) -> Response {
    let h = req.headers();
    let host = h
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !allowed.hosts.iter().any(|a| a == host) {
        return deny("unexpected Host: open the app at http://127.0.0.1:<port>/");
    }
    let upgrade = h.get(header::UPGRADE).is_some();
    let writes = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    // the peer is known when the server is served with connection info (always, outside
    // unit tests)
    let remote = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|c| !is_loopback(c.0));
    let path = req.uri().path();
    if remote && (writes || (upgrade && path != "/api/live")) {
        return deny("only this machine may upload bots, start seasons or run bots");
    }
    // bot files are the user's code, not league results
    if remote && path.starts_with("/api/bots/") && path.ends_with("/file") {
        return deny("only this machine may download bot files");
    }
    if upgrade || writes {
        if let Some(origin) = h.get(header::ORIGIN) {
            let origin = origin.to_str().unwrap_or("");
            if !allowed.origins.iter().any(|a| a == origin) {
                return deny("requests from other sites are not accepted");
            }
        }
    }
    next.run(req).await
}

/// Loopback, also as an IPv4-mapped IPv6 address (a dual-stack socket).
fn is_loopback(peer: SocketAddr) -> bool {
    match peer.ip() {
        std::net::IpAddr::V4(a) => a.is_loopback(),
        std::net::IpAddr::V6(a) => {
            a.is_loopback() || a.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request as HttpRequest;
    use axum::routing::{get, post};
    use axum::Router;
    use tower::ServiceExt;

    fn app() -> Router {
        let allowed = Allowed::for_addr("127.0.0.1:8770".parse().unwrap());
        Router::new()
            .route("/r", get(|| async { "ok" }))
            .route("/w", post(|| async { "ok" }))
            .layer(axum::middleware::from_fn_with_state(allowed, check))
    }

    async fn status(method: &str, path: &str, headers: &[(&str, &str)]) -> StatusCode {
        status_from(None, method, path, headers).await
    }

    async fn status_from(
        peer: Option<&str>,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
    ) -> StatusCode {
        let mut b = HttpRequest::builder().method(method).uri(path);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        let mut req = b.body(Body::empty()).unwrap();
        if let Some(p) = peer {
            req.extensions_mut()
                .insert(ConnectInfo::<SocketAddr>(p.parse().unwrap()));
        }
        app().oneshot(req).await.unwrap().status()
    }

    #[tokio::test]
    async fn other_machines_may_read_but_not_write_or_run_bots() {
        // a program on the network sends this machine's Host and no Origin
        let host = ("host", "127.0.0.1:8770");
        let lan = Some("192.168.1.20:50000");
        assert_eq!(status_from(lan, "GET", "/r", &[host]).await, StatusCode::OK);
        assert_eq!(
            status_from(lan, "POST", "/w", &[host]).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status_from(lan, "GET", "/r", &[host, ("upgrade", "websocket")]).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status_from(lan, "GET", "/api/bots/mine/file", &[host]).await,
            StatusCode::FORBIDDEN
        );
        // this machine, also through a dual-stack socket
        for local in ["127.0.0.1:50000", "[::1]:50000", "[::ffff:127.0.0.1]:50000"] {
            assert_eq!(
                status_from(Some(local), "POST", "/w", &[host]).await,
                StatusCode::OK
            );
        }
    }

    #[tokio::test]
    async fn only_the_servers_own_pages_may_write_or_open_sockets() {
        let host = ("host", "127.0.0.1:8770");
        // the app itself, the dev server, and clients that are not browser pages
        assert_eq!(status("GET", "/r", &[host]).await, StatusCode::OK);
        assert_eq!(
            status("POST", "/w", &[host, ("origin", "http://127.0.0.1:8770")]).await,
            StatusCode::OK
        );
        assert_eq!(
            status(
                "POST",
                "/w",
                &[
                    ("host", "localhost:8770"),
                    ("origin", "http://localhost:5173")
                ]
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(status("POST", "/w", &[host]).await, StatusCode::OK);
        // another site: writes and socket upgrades refused, reads left to the browser's CORS
        assert_eq!(
            status("POST", "/w", &[host, ("origin", "https://evil.example")]).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(
                "GET",
                "/r",
                &[
                    host,
                    ("origin", "https://evil.example"),
                    ("upgrade", "websocket")
                ]
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status("GET", "/r", &[host, ("origin", "https://evil.example")]).await,
            StatusCode::OK
        );
        // DNS rebinding: a foreign name pointing at 127.0.0.1 is same-origin to the browser
        assert_eq!(
            status("GET", "/r", &[("host", "evil.example:8770")]).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            status(
                "POST",
                "/w",
                &[
                    ("host", "evil.example:8770"),
                    ("origin", "http://evil.example:8770")
                ]
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }
}
