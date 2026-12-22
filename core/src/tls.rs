//! Which certificates Arakun's own HTTPS requests trust.
//!
//! On Linux, the system's store as well as the roots built into Arakun. A cloud
//! machine's network goes through the Worker, which ends TLS with a certificate
//! of its own; a company proxy does the same. Its owner adds that certificate to
//! the system's store, where git and curl find it, so Arakun looks there too.
//!
//! `tungstenite` does this for the relay's WebSocket by itself (its
//! `rustls-tls-native-roots`, in core/Cargo.toml). `ureq` trusts either its
//! built-in roots or a list, so here the list holds both.

use ureq::tls::TlsConfig;

/// The TLS settings for an HTTP agent that reaches other hosts.
#[cfg(target_os = "linux")]
pub fn config() -> TlsConfig {
    use ureq::tls::{Certificate, RootCerts};
    static ROOTS: std::sync::OnceLock<RootCerts> = std::sync::OnceLock::new();
    let roots = ROOTS.get_or_init(|| {
        let system = rustls_native_certs::load_native_certs();
        for e in &system.errors {
            eprintln!("arakun: system certificates: {e}");
        }
        // ureq skips a certificate it can't read.
        let certs: Vec<Certificate<'static>> = webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .chain(&system.certs)
            .map(|c| Certificate::from_der(c).to_owned())
            .collect();
        RootCerts::new_with_certs(&certs)
    });
    TlsConfig::builder().root_certs(roots.clone()).build()
}

/// The TLS settings for an HTTP agent that reaches other hosts.
#[cfg(not(target_os = "linux"))]
pub fn config() -> TlsConfig {
    TlsConfig::default()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use ureq::tls::RootCerts;

    #[test]
    fn the_built_in_roots_stay_trusted_next_to_the_systems() {
        let config = config();
        let RootCerts::Specific(certs) = config.root_certs() else {
            panic!("not a list of certificates");
        };
        let system = rustls_native_certs::load_native_certs().certs;
        for wanted in webpki_root_certs::TLS_SERVER_ROOT_CERTS
            .iter()
            .chain(&system)
        {
            assert!(certs.iter().any(|c| c.der() == wanted.as_ref()));
        }
    }
}
