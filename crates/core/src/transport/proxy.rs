//! Which proxy, if any, a context goes through.
//!
//! Decided once per transport: the server of a context never changes. `proxy-url` of
//! the kubeconfig wins and ignores `NO_PROXY`, like kubectl; otherwise the proxy
//! variables of the resolved environment apply (`HTTPS_PROXY` for an `https://` server,
//! `HTTP_PROXY` for `http://`, minus the hosts of `NO_PROXY`).
//!
//! The environment variables follow client-go (Go's `httpproxy` package), not only
//! hyper-util's matcher:
//!
//! - a `localhost` or loopback server (`127.0.0.1`, `::1`, as kind, minikube and k3d
//!   write them) is never sent through an environment proxy, even when `NO_PROXY` does
//!   not list it;
//! - a `NO_PROXY` entry `host:port` only matches that port of the server.
//!
//! The proxy URL may hold credentials: it never reaches an error, a log or a `Debug`
//! output. hyper-util's `Matcher` parses it (scheme, `user:password@`, `NO_PROXY`).

use std::fmt;
use std::net::IpAddr;

use http::{HeaderValue, Uri};
use hyper_util::client::proxy::matcher::{Intercept, Matcher};
use secrecy::{ExposeSecret, SecretString};

use crate::live::{ClusterTarget, ProxyEnv, TransportError};

/// How connections reach the API server.
#[derive(Clone)]
pub(crate) enum ProxyRoute {
    /// Straight to the server.
    Direct,
    /// Through an HTTP proxy, with a CONNECT tunnel.
    HttpConnect {
        /// The proxy (scheme, host and port only).
        proxy: Uri,
        /// `Proxy-Authorization: Basic …` from the user information of the URL
        /// (marked sensitive).
        authorization: Option<HeaderValue>,
    },
    /// Through a SOCKS5 proxy; the proxy resolves the server host name.
    Socks5 {
        /// The proxy (scheme, host and port only).
        proxy: Uri,
        /// User name and password from the user information of the URL.
        credentials: Option<(SecretString, SecretString)>,
    },
}

impl fmt::Debug for ProxyRoute {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            ProxyRoute::Direct => "Direct",
            ProxyRoute::HttpConnect { .. } => "HttpConnect(<redacted>)",
            ProxyRoute::Socks5 { .. } => "Socks5(<redacted>)",
        })
    }
}

/// The route to `server` (the parsed [`ClusterTarget::server`]).
pub(crate) fn proxy_route(
    target: &ClusterTarget,
    env: &ProxyEnv,
    server: &Uri,
) -> Result<ProxyRoute, TransportError> {
    let failure = |reason: &str| TransportError::Proxy {
        server: target.server_for_display(),
        reason: reason.to_string(),
    };

    if let Some(proxy_url) = &target.proxy_url {
        let intercept = Matcher::builder()
            .all(proxy_url.expose_url())
            .build()
            .intercept(server)
            .ok_or_else(|| failure("the proxy-url of the kubeconfig is not a usable proxy URL"))?;
        return route_from(&intercept).map_err(&failure);
    }

    let (proxy_url, variable, default_port) = match server.scheme_str() {
        Some("http") => (env.http_proxy.as_ref(), "HTTP_PROXY", 80),
        _ => (env.https_proxy.as_ref(), "HTTPS_PROXY", 443),
    };
    let Some(proxy_url) = proxy_url else {
        return Ok(ProxyRoute::Direct);
    };
    // Like client-go: environment proxies never apply to the local machine.
    if is_loopback_host(server) {
        return Ok(ProxyRoute::Direct);
    }
    let matcher = |no_proxy: &str| {
        Matcher::builder()
            .http(proxy_url.expose_url())
            .https(proxy_url.expose_url())
            .no(no_proxy)
            .build()
    };
    // Checked without NO_PROXY first, so that an unusable value is reported instead
    // of silently connecting without the proxy.
    if matcher("").intercept(server).is_none() {
        return Err(failure(&format!(
            "the {variable} value is not a usable proxy URL"
        )));
    }
    let no_proxy = no_proxy_for_port(
        env.no_proxy.as_deref().unwrap_or_default(),
        server.port_u16().unwrap_or(default_port),
    );
    match matcher(&no_proxy).intercept(server) {
        None => Ok(ProxyRoute::Direct),
        Some(intercept) => route_from(&intercept).map_err(&failure),
    }
}

/// Whether the host of `server` is `localhost` or a loopback IP address (Go's
/// `httpproxy` never proxies them).
fn is_loopback_host(server: &Uri) -> bool {
    let Some(host) = server.host() else {
        return false;
    };
    let host = host.trim_end_matches('.');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    // An IPv6 host keeps its brackets in a URI (`[::1]`).
    let bare = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// `no_proxy` as hyper-util's matcher reads it, for a server on `port`.
///
/// hyper-util does not know the `host:port` form that Go accepts. An entry with a port
/// is kept without its port when the port is the server port, and dropped otherwise.
/// Brackets around an IPv6 address are removed. Other entries (domains, IP addresses,
/// CIDR ranges, `*`) are kept as they are.
fn no_proxy_for_port(no_proxy: &str, port: u16) -> String {
    no_proxy
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .filter_map(|entry| match split_entry_port(entry) {
            (host, Some(entry_port)) => (entry_port == port).then_some(host),
            (host, None) => Some(host),
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// The host and port of a `NO_PROXY` entry written `host`, `host:port`, `ipv4:port`,
/// `[ipv6]` or `[ipv6]:port`. A bare IPv6 address has several `:` and no brackets, so
/// it has no port. An entry that does not parse is kept whole, without a port.
fn split_entry_port(entry: &str) -> (&str, Option<u16>) {
    if let Some((host, after)) = entry
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
    {
        if after.is_empty() {
            return (host, None);
        }
        return match after.strip_prefix(':').map(str::parse) {
            Some(Ok(port)) => (host, Some(port)),
            _ => (entry, None),
        };
    }
    match entry.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => match port.parse() {
            Ok(port) => (host, Some(port)),
            Err(_) => (entry, None),
        },
        _ => (entry, None),
    }
}

/// The route of one proxy, by scheme; the error is a short reason.
fn route_from(intercept: &Intercept) -> Result<ProxyRoute, &'static str> {
    let proxy = intercept.uri().clone();
    match proxy.scheme_str() {
        Some("http") => Ok(ProxyRoute::HttpConnect {
            proxy,
            authorization: intercept.basic_auth().cloned().map(|mut value| {
                value.set_sensitive(true);
                value
            }),
        }),
        // hyper-util gives raw credentials (not a header) for non-HTTP schemes.
        Some("socks5" | "socks5h") => Ok(ProxyRoute::Socks5 {
            proxy,
            credentials: intercept
                .raw_auth()
                .map(|(user, password)| (SecretString::from(user), SecretString::from(password))),
        }),
        Some("https") => Err("HTTPS proxies (TLS to the proxy) are not supported"),
        _ => Err("this proxy scheme is not supported (use http, socks5 or socks5h)"),
    }
}

/// The SOCKS5 credentials as plain strings, for hyper-util's SOCKS connector.
pub(crate) fn expose_socks_credentials(
    credentials: &(SecretString, SecretString),
) -> (String, String) {
    (
        credentials.0.expose_secret().to_string(),
        credentials.1.expose_secret().to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::ProxyUrl;

    fn server(url: &str) -> Uri {
        url.parse().unwrap_or_default()
    }

    #[test]
    fn proxy_url_wins_and_ignores_no_proxy() {
        let mut target = ClusterTarget::new("https://api.k8s.test:6443");
        target.proxy_url = Some(ProxyUrl::new("http://user:witness-pass@proxy.test:3128"));
        let env = ProxyEnv {
            https_proxy: Some(ProxyUrl::new("http://other.test:8080")),
            http_proxy: None,
            no_proxy: Some(String::from("k8s.test")),
        };
        let route = proxy_route(&target, &env, &server(&target.server));
        let Ok(ProxyRoute::HttpConnect {
            proxy,
            authorization,
        }) = route
        else {
            panic!("expected a CONNECT route, got {route:?}");
        };
        assert_eq!(proxy.host(), Some("proxy.test"));
        assert_eq!(proxy.port_u16(), Some(3128));
        assert!(authorization.is_some_and(|value| value.is_sensitive()));
    }

    #[test]
    fn environment_proxy_respects_no_proxy() {
        let target = ClusterTarget::new("https://api.k8s.test:6443");
        let mut env = ProxyEnv {
            https_proxy: Some(ProxyUrl::new("http://proxy.test:3128")),
            http_proxy: None,
            no_proxy: Some(String::from(".k8s.test, 10.0.0.0/8")),
        };
        let uri = server(&target.server);
        assert!(matches!(
            proxy_route(&target, &env, &uri),
            Ok(ProxyRoute::Direct)
        ));
        env.no_proxy = Some(String::from("example.test"));
        assert!(matches!(
            proxy_route(&target, &env, &uri),
            Ok(ProxyRoute::HttpConnect { .. })
        ));
        // An `http://` server uses HTTP_PROXY, which is not set.
        let plain = ClusterTarget::new("http://api.k8s.test:8080");
        assert!(matches!(
            proxy_route(&plain, &env, &server(&plain.server)),
            Ok(ProxyRoute::Direct)
        ));
    }

    fn corporate_proxy() -> ProxyEnv {
        ProxyEnv {
            https_proxy: Some(ProxyUrl::new("http://corp-proxy.test:3128")),
            http_proxy: Some(ProxyUrl::new("http://corp-proxy.test:3128")),
            no_proxy: Some(String::from("example.test")),
        }
    }

    #[test]
    fn loopback_servers_never_use_an_environment_proxy() {
        for url in [
            "https://127.0.0.1:6443",
            "https://127.0.0.2:6443",
            "https://localhost:6443",
            "https://LOCALHOST:6443",
            "https://[::1]:6443",
            "http://127.0.0.1:8080",
        ] {
            let target = ClusterTarget::new(url);
            let route = proxy_route(&target, &corporate_proxy(), &server(&target.server));
            assert!(matches!(route, Ok(ProxyRoute::Direct)), "{url}: {route:?}");
        }
        // A name that only looks local still goes through the proxy.
        for url in ["https://localhost.test:6443", "https://10.0.0.1:6443"] {
            let target = ClusterTarget::new(url);
            let route = proxy_route(&target, &corporate_proxy(), &server(&target.server));
            assert!(
                matches!(route, Ok(ProxyRoute::HttpConnect { .. })),
                "{url}: {route:?}"
            );
        }
    }

    #[test]
    fn proxy_url_still_wins_for_loopback_servers() {
        let mut target = ClusterTarget::new("https://127.0.0.1:6443");
        target.proxy_url = Some(ProxyUrl::new("http://proxy.test:3128"));
        let route = proxy_route(&target, &ProxyEnv::none(), &server(&target.server));
        assert!(
            matches!(route, Ok(ProxyRoute::HttpConnect { .. })),
            "{route:?}"
        );
    }

    #[test]
    fn no_proxy_entries_with_a_port_match_only_that_port() {
        let target = ClusterTarget::new("https://api.k8s.test:6443");
        let uri = server(&target.server);
        let with = |no_proxy: &str| ProxyEnv {
            no_proxy: Some(String::from(no_proxy)),
            ..corporate_proxy()
        };
        assert!(matches!(
            proxy_route(&target, &with("api.k8s.test:6443"), &uri),
            Ok(ProxyRoute::Direct)
        ));
        assert!(matches!(
            proxy_route(&target, &with("other.test, .k8s.test:6443"), &uri),
            Ok(ProxyRoute::Direct)
        ));
        assert!(matches!(
            proxy_route(&target, &with("api.k8s.test:443"), &uri),
            Ok(ProxyRoute::HttpConnect { .. })
        ));
        // Without a port in the URL, the scheme's default port is compared.
        let default_port = ClusterTarget::new("https://api.k8s.test");
        assert!(matches!(
            proxy_route(
                &default_port,
                &with("api.k8s.test:443"),
                &server(&default_port.server)
            ),
            Ok(ProxyRoute::Direct)
        ));
    }

    #[test]
    fn no_proxy_ports_are_rewritten_for_the_matcher() {
        assert_eq!(
            no_proxy_for_port(" a.test:6443 , b.test:443,c.test, ,10.0.0.0/8", 6443),
            "a.test,c.test,10.0.0.0/8"
        );
        assert_eq!(
            no_proxy_for_port(
                "[fd00::1]:6443,fd00::2,[fd00::3]:1,10.1.2.3:6443,[fd00::4]",
                6443
            ),
            "fd00::1,fd00::2,10.1.2.3,fd00::4"
        );
        assert_eq!(no_proxy_for_port("*", 6443), "*");
    }

    #[test]
    fn socks5_keeps_its_credentials_secret() {
        let mut target = ClusterTarget::new("https://api.k8s.test:6443");
        target.proxy_url = Some(ProxyUrl::new("socks5://user:witness-pass@proxy.test:1080"));
        let route = proxy_route(&target, &ProxyEnv::none(), &server(&target.server));
        assert!(!format!("{route:?}").contains("witness"));
        let Ok(ProxyRoute::Socks5 {
            credentials: Some(credentials),
            ..
        }) = route
        else {
            panic!("expected a SOCKS5 route with credentials");
        };
        assert_eq!(
            expose_socks_credentials(&credentials),
            (String::from("user"), String::from("witness-pass"))
        );
    }

    #[test]
    fn unusable_proxies_are_errors_without_the_url() {
        for url in [
            "https://user:witness-pass@proxy.test:3128",
            "socks4://witness-host:1080",
            "ftp://witness-host",
        ] {
            let mut target = ClusterTarget::new("https://api.k8s.test:6443");
            target.proxy_url = Some(ProxyUrl::new(url));
            let error = proxy_route(&target, &ProxyEnv::none(), &server(&target.server));
            let Err(error @ TransportError::Proxy { .. }) = error else {
                panic!("expected a proxy error for a proxy URL, got {error:?}");
            };
            assert!(!error.to_string().contains("witness"), "{error}");
        }
        let target = ClusterTarget::new("https://api.k8s.test:6443");
        let env = ProxyEnv {
            https_proxy: Some(ProxyUrl::new("ftp://witness-host")),
            ..ProxyEnv::none()
        };
        let error = proxy_route(&target, &env, &server(&target.server));
        assert!(
            matches!(&error, Err(TransportError::Proxy { reason, .. }) if reason.contains("HTTPS_PROXY"))
        );
    }
}
