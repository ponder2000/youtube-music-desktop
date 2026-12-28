use std::time::Duration;

use url::Url;

use crate::lyrics::USER_AGENT;

const PROBE_PATH: &str = "/generate_204";
const TIMEOUT: Duration = Duration::from_secs(3);

/// Checks real internet reachability using the same lightweight endpoint YouTube Music
/// polls itself. Only an HTTP 204 response counts, so captive portals and redirects fail.
pub fn online(home: &Url) -> bool {
    let Ok(url) = home.join(PROBE_PATH) else {
        return false;
    };
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(TIMEOUT))
        .max_redirects(0)
        .build()
        .into();
    match agent
        .head(url.as_str())
        .header("User-Agent", USER_AGENT)
        .header("Cache-Control", "no-cache")
        .call()
    {
        Ok(response) => response.status().as_u16() == 204,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    use super::*;

    fn probe(status: &str, extra_headers: &str) -> bool {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n{extra_headers}\r\n"
        );
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            stream.write_all(response.as_bytes()).unwrap();
        });
        let home = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        let online = online(&home);
        server.join().unwrap();
        online
    }

    #[test]
    fn only_a_direct_no_content_probe_counts_as_online() {
        assert!(probe("204 No Content", ""));
        assert!(!probe("200 OK", ""));
        assert!(!probe(
            "302 Found",
            "Location: http://127.0.0.1/captive-portal\r\n"
        ));
        assert!(!probe("503 Service Unavailable", ""));
    }
}
