use super::*;
use crate::runtime::assembler::device_config::SdkConfig;

#[test]
fn inline_ca_accepts_pem_and_base64_der() {
    use base64::Engine as _;
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
    let der = cert.cert.der().to_vec();
    assert_eq!(inline_ca_cert_der(&cert.cert.pem()).unwrap(), der);
    let b64 = base64::engine::general_purpose::STANDARD.encode(&der);
    assert_eq!(inline_ca_cert_der(&b64).unwrap(), der);
    assert!(inline_ca_cert_der("!!! not a cert !!!").is_err());

    let config = SdkConfig {
        tls_ca_cert: Some(b64),
        ..SdkConfig::default()
    };
    assert_eq!(
        config.core_tls_config().ca_cert_data.as_deref(),
        Some(der.as_slice())
    );
}
