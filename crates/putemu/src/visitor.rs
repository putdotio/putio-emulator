use std::net::IpAddr;

use axum::http::uri::{Authority, Uri};
use axum::http::{HeaderMap, HeaderName, header};

const FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

/// Only programs and pages of this machine may talk to `putemu`. Any port is fine.
///
/// A page that loads an image or a video sends no `Origin`, so its `Referer` has to tell.
/// Programs other than browsers send none of these headers.
pub fn is_local(headers: &HeaderMap) -> bool {
    let all = |name: HeaderName, is_local: fn(&str) -> bool| {
        headers
            .get_all(name)
            .iter()
            .all(|value| value.to_str().is_ok_and(is_local))
    };
    let from_other_site = headers
        .get(FETCH_SITE)
        .is_some_and(|site| site == "cross-site");
    let names_its_page =
        headers.contains_key(header::ORIGIN) || headers.contains_key(header::REFERER);
    headers.contains_key(header::HOST)
        && all(header::HOST, is_local_host)
        && all(header::ORIGIN, is_local_page)
        && all(header::REFERER, is_local_page)
        && (names_its_page || !from_other_site)
}

fn is_local_page(address: &str) -> bool {
    address.parse::<Uri>().is_ok_and(|uri| {
        matches!(uri.scheme_str(), Some("http" | "https"))
            && uri
                .authority()
                .is_some_and(|host| is_local_host(host.as_str()))
    })
}

fn is_local_host(host: &str) -> bool {
    if host.contains('@') {
        return false;
    }
    host.parse::<Authority>().is_ok_and(|host| {
        let name = host.host();
        let address = name.trim_start_matches('[').trim_end_matches(']');
        // Browsers and systems keep these names on this machine.
        let name = name.to_ascii_lowercase();
        name == "localhost"
            || name.ends_with(".localhost")
            || address
                .parse::<IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    })
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    fn local(headers: &[(&'static str, &'static str)]) -> bool {
        let headers = headers
            .iter()
            .map(|(name, value)| {
                (
                    HeaderName::from_static(name),
                    HeaderValue::from_static(value),
                )
            })
            .collect();
        is_local(&headers)
    }

    #[test]
    fn answers_programs_and_pages_of_this_machine() {
        for host in [
            "127.0.0.1:7888",
            "localhost",
            "LOCALHOST:1",
            "[::1]:80",
            "tv.localhost",
        ] {
            assert!(local(&[("host", host)]), "{host}");
        }
        let host = ("host", "127.0.0.1:7888");
        let cross = ("sec-fetch-site", "cross-site");
        for page in [
            "http://localhost:5173",
            "https://127.0.0.1",
            "http://[::1]:3000",
            "https://tv.example.localhost",
        ] {
            assert!(local(&[host, cross, ("origin", page)]), "{page}");
            assert!(local(&[host, cross, ("referer", page)]), "{page}");
        }
        for site in ["none", "same-origin", "same-site"] {
            assert!(local(&[host, ("sec-fetch-site", site)]), "{site}");
        }
    }

    #[test]
    fn refuses_other_hosts_and_pages() {
        for host in [
            "example.com",
            "localhost.example.com",
            "examplelocalhost",
            "127.0.0.1.example.com",
            "192.168.1.2:7888",
            "0.0.0.0:7888",
            "example.com@127.0.0.1",
            "",
        ] {
            assert!(!local(&[("host", host)]), "{host}");
        }
        assert!(!local(&[]));
        let host = ("host", "127.0.0.1:7888");
        for page in [
            "https://example.com",
            "http://localhost.example.com",
            "http://example.com/127.0.0.1",
            "http://localhost@example.com/",
            "null",
            "file:///x",
            "localhost",
            "",
        ] {
            assert!(!local(&[host, ("origin", page)]), "{page}");
            assert!(!local(&[host, ("referer", page)]), "{page}");
        }
        let page = ("referer", "http://localhost:5173/");
        let foreign = ("origin", "https://example.com");
        assert!(!local(&[host, page, foreign]));
        assert!(!local(&[host, ("sec-fetch-site", "cross-site")]));
    }
}
