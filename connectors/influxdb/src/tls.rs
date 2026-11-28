//! The TLS settings of a connection. The TLS modes have the meanings of the
//! PostgreSQL `sslmode` values, as for each engine of Tabloxide.

use std::sync::Arc;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::crypto::{
    CryptoProvider, verify_tls12_signature, verify_tls13_signature,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{
    ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
};

/// gRPC uses HTTP/2. The server selects it with this protocol name.
const HTTP2: &[u8] = b"h2";

fn provider() -> Arc<CryptoProvider> {
    Arc::new(tokio_rustls::rustls::crypto::ring::default_provider())
}

/// Accepts each certificate. The modes `prefer` and `require` encrypt the connection,
/// but they do not check who the server is.
#[derive(Debug)]
struct AcceptEachCertificate(Arc<CryptoProvider>);

impl ServerCertVerifier for AcceptEachCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn finish(mut config: ClientConfig) -> Arc<ClientConfig> {
    config.alpn_protocols = vec![HTTP2.to_vec()];
    Arc::new(config)
}

/// TLS without a check of the certificate, for the modes `prefer` and `require`.
///
/// # Errors
///
/// Returns an error if the TLS library does not have the protocol versions.
pub fn without_check() -> Result<Arc<ClientConfig>, Error> {
    let provider = provider();
    let config = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptEachCertificate(provider)))
        .with_no_client_auth();
    Ok(finish(config))
}

/// TLS with a check of the certificate chain and of the host name, for the mode
/// `verify-full`. The trusted certificates are those of the operating system, and
/// the list of Mozilla.
///
/// # Errors
///
/// Returns an error if the TLS library does not have the protocol versions.
pub fn with_check() -> Result<Arc<ClientConfig>, Error> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // A certificate of the operating system that is not valid is not a failure.
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(finish(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_setting_offers_http2() {
        assert_eq!(without_check().unwrap().alpn_protocols, [HTTP2.to_vec()]);
        assert_eq!(with_check().unwrap().alpn_protocols, [HTTP2.to_vec()]);
    }
}
