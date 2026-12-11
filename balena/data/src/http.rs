//! One HTTP client setup for every provider: native-tls (Debian's OpenSSL and
//! its CA bundle in the image).

use std::time::Duration;

use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// An agent with `timeout` for each whole request. HTTP error statuses come
/// back as responses, not errors, so providers can read their bodies.
pub fn agent(timeout: Duration) -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}
