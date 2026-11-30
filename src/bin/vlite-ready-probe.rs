//! In-image loopback probe for the value-free `/ready` secret-projection
//! witness (design-tenant-provisioning PRD section 15). Run inside one exact
//! ACA replica by `secret-projection-collection.ps1` over ACA exec.
//!
//! It takes no arguments, sends one `GET /ready` to `127.0.0.1:8080`, and on
//! an HTTP 200 JSON answer within strict size bounds prints exactly one line:
//!
//! ```text
//! vlite.ha-ready-probe/1 {"schema":"vlite.ha-secret-projection/1",...}
//! ```
//!
//! holding only the re-serialized `secret_projection` object, whose fields are
//! closed (`deny_unknown_fields`, no duplicates). Every failure prints a fixed
//! reason code to stderr, never response bytes, and exits 1. The witness
//! carries names and digests only; this probe neither reads mounted files nor
//! authenticates, and a printed line proves nothing beyond this one answer.

use std::process::ExitCode;

#[cfg(feature = "json")]
mod probe {
    use serde::{Deserialize, Serialize};
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    pub const MARKER: &str = "vlite.ha-ready-probe/1";
    const SCHEMA: &str = "vlite.ha-secret-projection/1";
    /// Headers plus a `/ready` body; the witness itself is far smaller.
    pub const MAX_RESPONSE_BYTES: usize = 65_536;
    const MAX_FILES: usize = 16;
    const TIMEOUT: Duration = Duration::from_secs(5);

    #[derive(Deserialize, Serialize)]
    #[serde(deny_unknown_fields)]
    struct Projection {
        schema: String,
        deployment_id: String,
        app_name: String,
        role: String,
        generation: u32,
        files: Vec<String>,
        projection_sha256: String,
    }

    #[derive(Deserialize)]
    struct Ready {
        secret_projection: Option<Projection>,
    }

    fn name(value: &str, max: usize) -> bool {
        !value.is_empty()
            && value.len() <= max
            && value.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-._".contains(&byte)
            })
    }

    /// The witness line from one raw HTTP/1.1 response, or a fixed reason.
    pub fn witness(response: &[u8]) -> Result<String, &'static str> {
        if response.len() > MAX_RESPONSE_BYTES {
            return Err("ready_probe_oversized");
        }
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .ok_or("ready_probe_malformed_http")?;
        let head =
            std::str::from_utf8(&response[..split]).map_err(|_| "ready_probe_malformed_http")?;
        let body = &response[split + 4..];
        let mut lines = head.split("\r\n");
        if !lines
            .next()
            .is_some_and(|status| status.starts_with("HTTP/1.1 200 "))
        {
            return Err("ready_probe_not_ready");
        }
        let (mut length, mut length_seen, mut json, mut json_seen) = (None, false, false, false);
        for line in lines {
            let (key, value) = line.split_once(':').ok_or("ready_probe_malformed_http")?;
            let value = value.trim();
            if key.eq_ignore_ascii_case("transfer-encoding") {
                return Err("ready_probe_malformed_http");
            }
            if key.eq_ignore_ascii_case("content-length") {
                if length_seen || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("ready_probe_malformed_http");
                }
                length_seen = true;
                length = value.parse::<usize>().ok();
            }
            if key.eq_ignore_ascii_case("content-type") {
                if json_seen {
                    return Err("ready_probe_malformed_http");
                }
                json_seen = true;
                json = value.eq_ignore_ascii_case("application/json");
            }
        }
        if length != Some(body.len()) || !json {
            return Err("ready_probe_malformed_http");
        }
        let ready: Ready =
            serde_json::from_slice(body).map_err(|_| "ready_probe_malformed_json")?;
        let projection = ready
            .secret_projection
            .ok_or("ready_probe_projection_absent")?;
        if projection.schema != SCHEMA
            || !name(&projection.deployment_id, 63)
            || !name(&projection.app_name, 32)
            || !matches!(projection.role.as_str(), "writer" | "reader")
            || projection.files.is_empty()
            || projection.files.len() > MAX_FILES
            || !projection.files.iter().all(|file| name(file, 64))
            || projection.projection_sha256.len() != 64
            || !projection
                .projection_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("ready_probe_projection_invalid");
        }
        let json =
            serde_json::to_string(&projection).map_err(|_| "ready_probe_projection_invalid")?;
        Ok(format!("{MARKER} {json}"))
    }

    /// One bounded `GET /ready` to `address`; the raw response bytes.
    pub fn fetch(address: SocketAddr) -> Result<Vec<u8>, &'static str> {
        let mut stream =
            TcpStream::connect_timeout(&address, TIMEOUT).map_err(|_| "ready_probe_unreachable")?;
        stream
            .set_read_timeout(Some(TIMEOUT))
            .and_then(|()| stream.set_write_timeout(Some(TIMEOUT)))
            .map_err(|_| "ready_probe_unreachable")?;
        stream
            .write_all(
                b"GET /ready HTTP/1.1\r\nHost: 127.0.0.1:8080\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
            )
            .map_err(|_| "ready_probe_unreachable")?;
        let mut response = Vec::new();
        (&mut stream)
            .take(MAX_RESPONSE_BYTES as u64 + 1)
            .read_to_end(&mut response)
            .map_err(|_| "ready_probe_read_failed")?;
        if response.len() > MAX_RESPONSE_BYTES {
            return Err("ready_probe_oversized");
        }
        Ok(response)
    }
}

#[cfg(feature = "json")]
fn main() -> ExitCode {
    if std::env::args_os().len() != 1 {
        eprintln!("ready_probe_usage: takes no arguments");
        return ExitCode::from(2);
    }
    match probe::fetch(([127, 0, 0, 1], 8080).into()).and_then(|response| probe::witness(&response))
    {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(reason) => {
            eprintln!("{reason}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(feature = "json"))]
fn main() -> ExitCode {
    eprintln!("ready_probe_unavailable: built without the json feature");
    ExitCode::FAILURE
}

#[cfg(all(test, feature = "json"))]
mod tests {
    use super::probe::{MARKER, MAX_RESPONSE_BYTES, fetch, witness};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn projection() -> String {
        format!(
            r#"{{"schema":"vlite.ha-secret-projection/1","deployment_id":"test-ha","app_name":"test-writer","role":"writer","generation":7,"files":["archive-policy.json","trust.json"],"projection_sha256":"{DIGEST}"}}"#
        )
    }

    fn http(status: &str, headers: &str, body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 {status}\r\n{headers}content-length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    fn ready(body: &str) -> Vec<u8> {
        http("200 OK", "content-type: application/json\r\n", body)
    }

    #[test]
    fn emits_only_the_reserialized_projection_object() {
        let body = format!(
            r#"{{"status":"ready","mode":"writer","epoch":3,"secret_projection":{}}}"#,
            projection()
        );
        let line = witness(&ready(&body)).unwrap();
        assert_eq!(line, format!("{MARKER} {}", projection()));
        assert!(!line.contains("epoch") && !line.contains('\n'));
    }

    #[test]
    fn refuses_non_ready_malformed_or_unbounded_answers() {
        let body = format!(r#"{{"secret_projection":{}}}"#, projection());
        let cases: Vec<(Vec<u8>, &str)> = vec![
            (
                http(
                    "503 Service Unavailable",
                    "content-type: application/json\r\n",
                    &body,
                ),
                "ready_probe_not_ready",
            ),
            (
                http("200 OK", "content-type: text/plain\r\n", &body),
                "ready_probe_malformed_http",
            ),
            (
                http(
                    "200 OK",
                    "content-type: application/json\r\ntransfer-encoding: chunked\r\n",
                    &body,
                ),
                "ready_probe_malformed_http",
            ),
            (
                http(
                    "200 OK",
                    "content-type: application/json\r\ncontent-length: 999999999999999999999999999999999999999\r\n",
                    &body,
                ),
                "ready_probe_malformed_http",
            ),
            (
                http(
                    "200 OK",
                    "content-type: application/json\r\ncontent-type: application/json\r\n",
                    &body,
                ),
                "ready_probe_malformed_http",
            ),
            (
                http(
                    "200 OK",
                    "content-type: application/json\r\ncontent-length: 1\r\n",
                    &body,
                ),
                "ready_probe_malformed_http",
            ),
            (
                b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\r\n{}".to_vec(),
                "ready_probe_malformed_http",
            ),
            (b"garbage".to_vec(), "ready_probe_malformed_http"),
            (ready("{"), "ready_probe_malformed_json"),
            (
                ready(r#"{"status":"ready"}"#),
                "ready_probe_projection_absent",
            ),
            (
                ready(&format!(
                    r#"{{"secret_projection":{0},"secret_projection":{0}}}"#,
                    projection()
                )),
                "ready_probe_malformed_json",
            ),
            (
                ready(&projection().replace(r#""role":"writer""#, r#""role":"gateway""#)),
                "ready_probe_projection_absent",
            ),
            (vec![b'x'; MAX_RESPONSE_BYTES + 1], "ready_probe_oversized"),
        ];
        for (response, expected) in cases {
            assert_eq!(witness(&response), Err(expected));
        }
    }

    #[test]
    fn refuses_projection_fields_outside_the_closed_schema() {
        for projection in [
            projection().replace(r#""generation":7"#, r#""generation":7,"value":"x""#),
            projection().replace(r#""generation":7"#, r#""generation":"7""#),
            projection().replace(r#""generation":7"#, r#""generation":7,"generation":8"#),
        ] {
            let body = format!(r#"{{"secret_projection":{projection}}}"#);
            assert_eq!(witness(&ready(&body)), Err("ready_probe_malformed_json"));
        }
        for projection in [
            projection().replace(
                "vlite.ha-secret-projection/1",
                "vlite.ha-secret-projection/2",
            ),
            projection().replace(r#""role":"writer""#, r#""role":"gateway""#),
            projection().replace(DIGEST, &DIGEST.to_uppercase()),
            projection().replace(DIGEST, "abc"),
            projection().replace(r#"["archive-policy.json","trust.json"]"#, "[]"),
            projection().replace("trust.json", "trust json"),
            projection().replace("test-writer", "Test-Writer"),
        ] {
            let body = format!(r#"{{"secret_projection":{projection}}}"#);
            assert_eq!(
                witness(&ready(&body)),
                Err("ready_probe_projection_invalid"),
                "{projection}"
            );
        }
    }

    #[test]
    fn fetches_one_bounded_get_ready() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 512];
            let read = stream.read(&mut request).unwrap();
            stream.write_all(&ready(r#"{"status":"ready"}"#)).unwrap();
            String::from_utf8_lossy(&request[..read]).into_owned()
        });
        let response = fetch(address).unwrap();
        let request = server.join().unwrap();
        assert!(request.starts_with("GET /ready HTTP/1.1\r\n"), "{request}");
        assert_eq!(witness(&response), Err("ready_probe_projection_absent"));

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0u8; 512];
            let _ = stream.read(&mut request).unwrap();
            let _ = stream.write_all(&vec![b'x'; MAX_RESPONSE_BYTES + 2]);
        });
        assert_eq!(fetch(address), Err("ready_probe_oversized"));
        server.join().unwrap();
    }
}
