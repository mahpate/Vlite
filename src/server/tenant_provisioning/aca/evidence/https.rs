//! Authenticated internal reader and installed writer listings. The ARM readback
//! confirms the destination; neither it nor a TLS response grants a lease.
use super::*;
use crate::server::{cloud_backup::azure, principal_envelope, reader_staleness as stamp};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use reqwest::{Url, blocking::Client};

#[cfg(test)]
pub(in crate::server::tenant_provisioning) mod fixture;

pub(in crate::server::tenant_provisioning) const TIMEOUT: Duration = Duration::from_secs(10);

fn target(binding: &Binding, live: Option<&str>) -> Result<Url, ApiError> {
    let Some((resource_id::Type::ContainerApp, name)) = resource_id::parse(binding.app()) else {
        return Err(unproven());
    };
    let host = binding
        .endpoint
        .strip_prefix("https://")
        .ok_or_else(unproven)?;
    if live != Some(binding.endpoint.as_str())
        || Served::internal_fqdn(name, host).is_none()
        || host.split('.').count() != 6
        || !host.ends_with(".azurecontainerapps.io")
    {
        return Err(unproven());
    }
    Url::parse(&format!("{}/v1/collections", binding.endpoint)).map_err(|_| unproven())
}

pub(in crate::server::tenant_provisioning) fn builder() -> reqwest::blocking::ClientBuilder {
    Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .pool_max_idle_per_host(0)
        .timeout(TIMEOUT)
}

pub(in crate::server::tenant_provisioning) struct Transport<'a> {
    arm: &'a arm::ArmClient,
    client: Client,
}

impl<'a> Transport<'a> {
    pub(in crate::server::tenant_provisioning) fn new(
        arm: &'a arm::ArmClient,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            arm,
            client: builder().build().map_err(|_| unproven())?,
        })
    }

    #[cfg(test)]
    pub(in crate::server::tenant_provisioning) fn loopback(
        arm: &'a arm::ArmClient,
        site: &fixture::Site,
        host: &str,
    ) -> Self {
        Self {
            arm,
            client: site.trust(builder(), host).build().unwrap(),
        }
    }

    pub(super) fn origin(&self, b: &Binding) -> Result<Url, ApiError> {
        let owner = format!("{OWNER_TAG}:{}", b.tenant);
        let live = self.arm.probe_origin(b.app(), &owner, &b.config_digest);
        target(b, live.as_deref())
    }

    pub(super) fn get(
        &self,
        b: &Binding,
        raw: &str,
        token: &str,
        remaining: impl FnOnce() -> Result<Duration, ApiError>,
    ) -> Result<(StatusCode, HeaderMap), ApiError> {
        let url = self.origin(b)?;
        // The two management reads can outlive the original reservation.
        listing(&self.client, url, raw, token, remaining()?)
    }
}

fn listing(
    client: &Client,
    url: Url,
    raw: &str,
    token: &str,
    timeout: Duration,
) -> Result<(StatusCode, HeaderMap), ApiError> {
    let (_, headers) = collections(client, url, Some(raw), token, timeout)?;
    Ok((StatusCode::OK, headers))
}

pub(in crate::server::tenant_provisioning) fn writer_listing(
    client: &Client,
    url: &Url,
    token: &str,
) -> Result<(u16, Value), String> {
    writer_listing_within(client, url, token, TIMEOUT)
}

pub(in crate::server::tenant_provisioning) fn writer_listing_within(
    client: &Client,
    url: &Url,
    token: &str,
    timeout: Duration,
) -> Result<(u16, Value), String> {
    let (body, _) = collections(client, url.clone(), None, token, timeout)
        .map_err(|_| "writer_listing_unproven")?;
    Ok((StatusCode::OK.as_u16(), body))
}

fn collections(
    client: &Client,
    url: Url,
    challenge: Option<&str>,
    token: &str,
    timeout: Duration,
) -> Result<(Value, HeaderMap), ApiError> {
    if timeout.is_zero()
        || url.scheme() != "https"
        || url.path() != "/v1/collections"
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        return Err(unproven());
    }
    let mut signed = HeaderValue::from_str(token).map_err(|_| unproven())?;
    signed.set_sensitive(true);
    let mut request = client
        .get(url)
        .timeout(timeout.min(TIMEOUT))
        .header(principal_envelope::HEADER, signed);
    if let Some(raw) = challenge {
        request = request.header(stamp::CHALLENGE, raw);
    }
    let response = request.send().map_err(|_| unproven())?;
    let headers = response.headers();
    if response.status() != StatusCode::OK
        || stamp::single(headers, "cache-control") != Some("no-store")
        || stamp::single(headers, "content-type") != Some("application/json")
    {
        return Err(unproven());
    }
    let headers = headers.clone();
    let bytes = azure::read_limited(response, 64 * 1024).map_err(|_| unproven())?;
    let UniqueJson(body) = serde_json::from_slice(&bytes).map_err(|_| unproven())?;
    let items = body["items"].as_array().ok_or_else(unproven)?;
    if body["format_version"].as_u64() != Some(5)
        || body
            .get("seed_install")
            .is_some_and(|report| !report.is_object())
        || items.iter().any(|item| {
            !item["id"].is_u64()
                || !item["name"].is_string()
                || !item["dimensions"].is_u64()
                || !item["live_records"].is_u64()
                || !item["settings"].is_object()
                || !item["settings_persisted"].is_boolean()
        })
    {
        return Err(unproven());
    }
    Ok((body, headers))
}

#[cfg(test)]
mod tests {
    use super::super::tests::binding;
    use super::*;
    use axum::{Router, response::IntoResponse, routing::get};
    use fixture::Site;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const HOST: &str = "contoso-reader.internal.blue-1.westus2.azurecontainerapps.io";

    #[test]
    fn installed_writer_listing_needs_verified_tls_and_an_unambiguous_response() {
        let host = "contoso-writer.internal.blue-1.westus2.azurecontainerapps.io";
        let requests = Arc::new(AtomicUsize::new(0));
        let calls = requests.clone();
        let router = Router::new().route("/v1/collections", get(move |headers: HeaderMap| {
            let index = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(stamp::single(&headers, principal_envelope::HEADER), Some("fixture"));
                assert!(!headers.contains_key(stamp::CHALLENGE));
                let body = match index {
                    0 => r#"{"items":[],"format_version":5,"seed_install":{"database_lineage":42}}"#,
                    1 => r#"{"items":[],"format_version":5,"seed_install":{"id":1,"id":2}}"#,
                    _ => r#"{"status":"ok"}"#,
                };
                ([("content-type", "application/json"), ("cache-control", "no-store")], body)
            }
        }));
        let site = Site::start(host, router.clone());
        let wrong = Site::start("wrong.example.test", router);
        let url = Url::parse(&format!("https://{host}/v1/collections")).unwrap();
        let trusted = site.trust(builder(), host).build().unwrap();
        let untrusted = site.resolve(builder(), host).build().unwrap();
        let mismatched = wrong.trust(builder(), host).build().unwrap();
        for client in [&untrusted, &mismatched] {
            assert!(writer_listing(client, &url, "fixture").is_err());
        }
        assert!(writer_listing(&trusted, &url.join("?extra").unwrap(), "fixture").is_err());
        assert!(writer_listing_within(&trusted, &url, "fixture", Duration::ZERO).is_err());
        assert!(
            Served::ready_get_within(&trusted, &url.join("/ready").unwrap(), Duration::ZERO)
                .is_err()
        );
        assert_eq!(requests.load(Ordering::SeqCst), 0);
        let (status, body) = writer_listing(&trusted, &url, "fixture").unwrap();
        assert_eq!(status, 200);
        assert_eq!(body["seed_install"]["database_lineage"], 42);
        assert!(writer_listing(&trusted, &url, "fixture").is_err());
        assert!(writer_listing(&trusted, &url, "fixture").is_err());
        assert_eq!(requests.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn only_the_approved_internal_reader_and_live_origin_can_be_addressed() {
        let mut b = binding();
        let approved = b.endpoint.clone();
        assert_eq!(
            target(&b, Some(&approved)).unwrap().as_str(),
            format!("https://{HOST}/v1/collections")
        );
        assert!(target(&b, None).is_err());
        assert!(target(&b, Some(&approved.replace("blue-1", "blue-2"))).is_err());
        for invalid in [
            approved.replace("https:", "http:"),
            approved.replace("contoso-reader", "contoso-writer"),
            approved.replace(".internal.", "."),
            approved.replace("blue-1.westus2.", ""),
            approved.replace("azurecontainerapps.io", "example.test"),
            approved.replace("https://", "https://user@"),
            format!("{approved}:443"),
            format!("{approved}/"),
            format!("{approved}?query"),
            format!("{approved}#fragment"),
        ] {
            b.endpoint = invalid.clone();
            assert!(target(&b, Some(&invalid)).is_err());
        }
    }

    #[test]
    fn tls_requires_the_reader_hostname_and_a_complete_uncached_listing() {
        let requests = Arc::new(AtomicUsize::new(0));
        let calls = requests.clone();
        let router = Router::new().route(
            "/v1/collections",
            get(move |headers: HeaderMap| {
                let index = calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    assert_eq!(
                        stamp::single(&headers, principal_envelope::HEADER),
                        Some("fixture")
                    );
                    assert_eq!(stamp::single(&headers, stamp::CHALLENGE), Some("challenge"));
                    let json = r#"{"items":[],"format_version":5}"#;
                    let body = match index {
                        5 => r#"{"items":[],"format_version":5"#.to_owned(),
                        6 => r#"{"items":[],"items":[],"format_version":5}"#.to_owned(),
                        7 => r#"{"items":[null],"format_version":5}"#.to_owned(),
                        8 => r#"{"items":[],"format_version":"5"}"#.to_owned(),
                        9 => format!("{json}{}", " ".repeat(65_537 - json.len())),
                        10 => format!("{json}{}", " ".repeat(65_536 - json.len())),
                        11 => r#"{"items":[],"format_version":5,"seed_install":{"id":1,"id":2}}"#
                            .to_owned(),
                        12 => r#"{"items":[],"format_version":4}"#.to_owned(),
                        15 | 16 => {
                            let mut item =
                                crate::server::collections::info_json(&crate::CollectionInfo {
                                    id: 0,
                                    name: "default".into(),
                                    dimensions: 16,
                                    live_records: 2,
                                    settings: Default::default(),
                                    settings_persisted: true,
                                });
                            if index == 16 {
                                item["live_records"] = serde_json::json!("2");
                            }
                            serde_json::json!({"items":[item],"format_version":5}).to_string()
                        }
                        _ => json.to_owned(),
                    };
                    let mut reply = ([("content-type", "application/json")], body).into_response();
                    if index != 1 {
                        reply
                            .headers_mut()
                            .append("cache-control", "no-store".parse().unwrap());
                    }
                    if index == 2 {
                        reply
                            .headers_mut()
                            .append("cache-control", "public".parse().unwrap());
                    }
                    if index == 3 {
                        *reply.status_mut() = StatusCode::TEMPORARY_REDIRECT;
                        reply
                            .headers_mut()
                            .insert("location", "/v1/collections".parse().unwrap());
                    }
                    if index == 4 {
                        *reply.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
                    }
                    if index == 13 {
                        reply.headers_mut().remove("content-type");
                    }
                    if index == 14 {
                        let stream = tokio_stream::iter([Ok::<_, std::io::Error>(format!(
                            "{json}{}",
                            " ".repeat(65_537 - json.len())
                        ))]);
                        *reply.body_mut() = axum::body::Body::from_stream(stream);
                    }
                    reply
                }
            }),
        );
        let wrong = Site::start("wrong.example.test", router.clone());
        let site = Site::start(HOST, router);
        let url = Url::parse(&format!("https://{HOST}/v1/collections")).unwrap();
        let send = |client: &Client, timeout| {
            listing(client, url.clone(), "challenge", "fixture", timeout)
        };
        let trusted = site.trust(builder(), HOST).build().unwrap();
        let untrusted = site.resolve(builder(), HOST).build().unwrap();
        let mismatched = wrong.trust(builder(), HOST).build().unwrap();
        assert!(send(&trusted, Duration::ZERO).is_err());
        assert!(send(&untrusted, TIMEOUT).is_err());
        assert!(send(&mismatched, TIMEOUT).is_err());
        assert_eq!(requests.load(Ordering::SeqCst), 0);
        for index in 0..=16 {
            assert_eq!(
                send(&trusted, TIMEOUT).is_ok(),
                matches!(index, 0 | 10 | 15),
                "case {index}"
            );
            assert_eq!(requests.load(Ordering::SeqCst), index + 1);
        }
    }
}
