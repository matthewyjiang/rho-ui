use std::io::{Read as _, Write as _};
use std::net::TcpStream;

use super::{RedirectListener, CALLBACK_PATH};

/// Sends `request_line` to the listener at `redirect_uri`, as a browser
/// would, and gives the status line it answered with.
fn send(redirect_uri: &str, request_line: &str) -> String {
    let address = redirect_uri
        .strip_prefix("http://")
        .and_then(|rest| rest.split_once('/'))
        .map(|(address, _)| address)
        .expect("an http address");
    let mut stream = TcpStream::connect(address).expect("the listener answers");
    write!(
        stream,
        "{request_line}\r\nhost: {address}\r\naccept: text/html\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.lines().next().unwrap_or_default().to_owned()
}

/// Only a `GET` of the callback path is a redirect: another path or method
/// gets 404 and isn't handed on, so a page that probes the port can't pass
/// for the sign-in's return. The redirect's whole URL, query included, is
/// what reaches the daemon.
#[test]
fn only_the_callback_path_is_handed_on() {
    let mut listener = RedirectListener::bind().expect("a free loopback port");
    let uri = listener.redirect_uri().to_owned();
    assert!(
        uri.starts_with("http://127.0.0.1:") && uri.ends_with(CALLBACK_PATH),
        "{uri}"
    );

    let wrong = [
        "GET /other?code=c&state=s HTTP/1.1",
        "POST /oauth/callback?code=c&state=s HTTP/1.1",
        "GET /oauth/callbackx?code=c HTTP/1.1",
    ];
    for line in wrong {
        assert_eq!(send(&uri, line), "HTTP/1.1 404 Not Found", "{line}");
    }
    let right = format!("GET {CALLBACK_PATH}?code=granted&state=s1&iss=https%3A%2F%2Fa HTTP/1.1");
    assert_eq!(send(&uri, &right), "HTTP/1.1 200 OK");

    let handed = smol::block_on(listener.next());
    assert_eq!(
        handed,
        Some(format!("{uri}?code=granted&state=s1&iss=https%3A%2F%2Fa"))
    );
}
