//! The local AI server's address: whether it is this PC, and how to name it
//! without its password. The one rule for both, used by the requests
//! themselves (`note_analysis`), the diagnostics and the Local AI page.

use std::net::IpAddr;

use reqwest::Url;

/// Where an address leads, read by the parser that sends the requests, so
/// every spelling it accepts (`127.1`, `0x7f000001`, `LOCALHOST`) counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Empty,
    /// Not an http or https address: nothing can be sent to it.
    Unusable,
    /// 127.0.0.0/8, ::1 or localhost.
    ThisPc,
    /// Any other computer, one on the home network included.
    Elsewhere {
        /// https.
        encrypted: bool,
    },
}

pub fn place(address: &str) -> Place {
    let address = address.trim();
    if address.is_empty() {
        return Place::Empty;
    }
    let Some(url) = parse(address) else {
        return Place::Unusable;
    };
    let host = url.host_str().unwrap_or_default();
    if is_this_pc(host) {
        Place::ThisPc
    } else {
        Place::Elsewhere {
            encrypted: url.scheme() == "https",
        }
    }
}

/// `address` as an http or https URL with a host. The parser decides, extra
/// slashes included ("http:///localhost" is localhost), as it does for the
/// request.
fn parse(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then_some(url)
}

/// `host` as the parser writes it: numbers in their usual form, IPv6 in
/// brackets, names in lower case.
fn is_this_pc(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    match host.parse::<IpAddr>() {
        // `::ffff:127.0.0.1` is 127.0.0.1.
        Ok(ip) => ip.to_canonical().is_loopback(),
        Err(_) => host.strip_suffix('.').unwrap_or(host) == "localhost",
    }
}

/// `address` for a message: without what can be a user name, a password or a
/// key (everything up to the last `@`, and what follows a `?` or `#`). It
/// works on the text, as an address that cannot be parsed can hold one too.
pub fn without_secrets(address: &str) -> String {
    let address = address.trim();
    let (scheme, rest) = match address.split_once("://") {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), address),
    };
    let rest = rest.rsplit('@').next().unwrap_or_default();
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    format!("{scheme}{}", rest.trim_end_matches('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_pc_is_known_in_every_spelling() {
        for address in [
            "http://127.0.0.1:1234/v1",
            " HTTP://LocalHost:1234/v1 ",
            "https://localhost",
            "http://localhost./v1",
            "http://127.9.8.7",
            "http://127.1:11434",
            "http://0x7f000001",
            "http://0177.0.0.1",
            "http://2130706433",
            "http://%6cocalhost",
            "http://[::1]:8080",
            "http://[0:0:0:0:0:0:0:1]",
            "http://[::ffff:127.0.0.1]",
            "http://dana:secret@127.0.0.1:1234",
            "http://ai.example.com@localhost",
            "http:///127.0.0.1:1234/v1",
            "http:////localhost",
            "http://\\localhost",
            "http:localhost:1234",
        ] {
            assert_eq!(place(address), Place::ThisPc, "{address}");
        }
    }

    #[test]
    fn a_name_that_only_looks_like_this_pc_is_elsewhere() {
        for address in [
            "http://localhost.example.com",
            "http://127.0.0.1.example.com",
            "http://127.example.com",
            "http://localhost@ai.example.com",
            "http://127.0.0.1:80@ai.example.com",
            "http://notlocalhost",
            "http://192.168.1.20:1234/v1",
            "http://10.0.0.5",
            "http://desktop.local",
            "http://0.0.0.0:1234",
            "http://[fe80::1]",
            // The host "v1".
            "http:///v1",
        ] {
            let elsewhere = Place::Elsewhere { encrypted: false };
            assert_eq!(place(address), elsewhere, "{address}");
        }
        assert_eq!(
            place("https://ai.example.com/v1"),
            Place::Elsewhere { encrypted: true }
        );
    }

    /// Nothing that worked is refused: the HTTP client cannot send to these
    /// either.
    #[test]
    fn what_is_no_web_address_is_unusable() {
        assert_eq!(place("  "), Place::Empty);
        for address in [
            "localhost:1234",
            "127.0.0.1",
            "ftp://localhost",
            "http://",
            "https:///",
            "http://bad host",
            "http://localhost:99999",
        ] {
            assert_eq!(place(address), Place::Unusable, "{address}");
            let sent = reqwest::blocking::Client::new().get(address).send();
            assert!(sent.unwrap_err().is_builder(), "{address}");
        }
    }

    #[test]
    fn secrets_are_left_out_of_a_shown_address() {
        for (address, shown) in [
            ("http://127.0.0.1:1234/v1/", "http://127.0.0.1:1234/v1"),
            ("http://dana:pw@host:1/v1", "http://host:1/v1"),
            ("http://dana:p/w@x@host:1/v1", "http://host:1/v1"),
            ("http://dana:p?w#x@host/v1", "http://host/v1"),
            ("https://host/v1?key=abc", "https://host/v1"),
            ("https://host/v1#abc", "https://host/v1"),
            ("dana:pw@host", "host"),
            ("", ""),
        ] {
            assert_eq!(without_secrets(address), shown, "{address}");
        }
    }
}
