//! Test-only loopback HTTPS site for reader transport tests.
//!
//! Each site mints a fresh in-memory CA and a leaf whose only SAN is the
//! requested host, served by the production [`TlsListener`] on an ephemeral
//! `127.0.0.1` port. Nothing is written to disk or installed as a global root:
//! [`Site::trust`] scopes the CA and a DNS override to one client builder.

use crate::server::tls::{TlsIdentity, TlsListener};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use std::net::{Ipv4Addr, SocketAddr};

/// Dropping the site drops its runtime, which cancels the accept loop and every
/// connection and closes the listener, including while a failing test unwinds.
pub(in crate::server::tenant_provisioning) struct Site {
    ca: reqwest::Certificate,
    address: SocketAddr,
    _runtime: tokio::runtime::Runtime,
}

impl Site {
    /// Serves `router` over TLS for the DNS name `host`. The listener is bound
    /// before this returns, so connections queue until the accept loop runs.
    pub(in crate::server::tenant_provisioning) fn start(host: &str, router: axum::Router) -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("test CA parameters");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca = CertifiedIssuer::self_signed(params, KeyPair::generate().expect("test CA key"))
            .expect("test CA");
        let key = KeyPair::generate().expect("test leaf key");
        let leaf = CertificateParams::new(vec![host.to_owned()])
            .expect("test leaf SAN")
            .signed_by(&key, &ca)
            .expect("test leaf");
        let identity =
            TlsIdentity::from_pem(leaf.pem().as_bytes(), key.serialize_pem().as_bytes(), None)
                .expect("test TLS identity");
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test site runtime");
        let address = runtime.block_on(async {
            let socket = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                .await
                .expect("bind loopback listener");
            let address = socket.local_addr().expect("loopback listener address");
            let listener = TlsListener::new(socket, identity).expect("test TLS listener");
            tokio::spawn(async move { axum::serve(listener, router).await });
            address
        });
        Self {
            ca: reqwest::Certificate::from_der(ca.der()).expect("test CA certificate"),
            address,
            _runtime: runtime,
        }
    }

    /// Adds only this site's CA and a `host` override to the bound socket.
    /// Request `https://{host}/...` without a port: the override supplies the
    /// ephemeral port. A `host` outside the leaf SAN must fail verification.
    pub(in crate::server::tenant_provisioning) fn trust(
        &self,
        builder: reqwest::blocking::ClientBuilder,
        host: &str,
    ) -> reqwest::blocking::ClientBuilder {
        self.resolve(builder.add_root_certificate(self.ca.clone()), host)
    }

    #[cfg(target_os = "linux")]
    pub(in crate::server::tenant_provisioning) fn gateway_client(
        &self,
        host: &str,
    ) -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .add_root_certificate(self.ca.clone())
            .resolve(host, self.address)
            .build()
            .unwrap()
    }

    pub(super) fn resolve(
        &self,
        builder: reqwest::blocking::ClientBuilder,
        host: &str,
    ) -> reqwest::blocking::ClientBuilder {
        builder.resolve(host, self.address)
    }
}
