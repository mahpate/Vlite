//! Local emulator evidence only, not ACA/process/closure qualification.
#![cfg(feature = "server")]

use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::{Method, blocking::Client};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ACCOUNT: &str = "devstoreaccount1";
// Published Azurite development key, not a production credential.
const DEVELOPMENT_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

struct Container {
    client: Client,
    endpoint: String,
    name: String,
    key: Vec<u8>,
}

impl Container {
    fn request(&self, method: Method) -> Result<u16, reqwest::Error> {
        // Use the emulator's date for the SharedKey request.
        let date = self
            .client
            .get(&self.endpoint)
            .send()?
            .headers()
            .get("date")
            .expect("Azurite Date header")
            .to_str()
            .unwrap()
            .to_owned();
        let version = "2021-08-06";
        let path = format!("/{ACCOUNT}/{}", self.name);
        let canonical = format!(
            "{method}\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:{date}\nx-ms-version:{version}\n/{ACCOUNT}{path}\nrestype:container"
        );
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &self.key);
        let signature = STANDARD.encode(ring::hmac::sign(&key, canonical.as_bytes()).as_ref());
        Ok(self
            .client
            .request(
                method,
                format!("{}/{}?restype=container", self.endpoint, self.name),
            )
            .header("x-ms-date", date)
            .header("x-ms-version", version)
            .header("Authorization", format!("SharedKey {ACCOUNT}:{signature}"))
            .send()?
            .status()
            .as_u16())
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        match self.request(Method::DELETE) {
            Ok(202 | 404) => {}
            result => {
                eprintln!("membership Azurite container cleanup failed: {result:?}");
                assert!(std::thread::panicking(), "container cleanup failed");
            }
        }
    }
}

#[test]
#[ignore = "requires Azurite Blob service at a loopback VLITE_AZURITE_BLOB_ENDPOINT"]
fn registrations_and_seal_are_serialized_at_the_real_head() {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT")
        .expect("VLITE_AZURITE_BLOB_ENDPOINT, e.g. http://127.0.0.1:10000/devstoreaccount1");
    let url = reqwest::Url::parse(&endpoint).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"), "emulator only");
    assert_eq!(
        url.path().trim_end_matches('/').strip_prefix('/'),
        Some(ACCOUNT)
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let container = Container {
        client: Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap(),
        endpoint: endpoint.trim_end_matches('/').into(),
        name: format!("membership-{}-{unique}", std::process::id()),
        key: STANDARD.decode(DEVELOPMENT_KEY).unwrap(),
    };
    assert_eq!(container.request(Method::PUT).unwrap(), 201);
    let target = serde_json::to_vec(&serde_json::json!({
        "account": ACCOUNT,
        "container": container.name,
        "prefix": "membership/",
        "endpoint": container.endpoint,
        "auth": "emulator_shared_key",
    }))
    .unwrap();
    vlite::server::membership_azurite_race(&target, container.key.clone()).unwrap();
}
