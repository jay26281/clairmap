//! TLS（ADR-0041 D107）：rustls + ring，信任锚取操作系统的证书库。
//!
//! 只做服务器证书校验（不带客户端证书）；协议版本用 rustls 的安全缺省（TLS 1.2 与 1.3）。证书库读一次、进程内复用。
//! 读不到任何系统根证书时 HTTPS 一律失败（[`TlsSetupError`]），不会退回到不校验。

use std::sync::{Arc, OnceLock};

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore};

/// 建立 TLS 客户端配置失败（没有可用的系统根证书，或协议版本配置失败）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TlsSetupError;

fn config() -> Result<Arc<ClientConfig>, TlsSetupError> {
    static CONFIG: OnceLock<Result<Arc<ClientConfig>, TlsSetupError>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let loaded = rustls_native_certs::load_native_certs();
            let mut roots = RootCertStore::empty();
            let (added, _ignored) = roots.add_parsable_certificates(loaded.certs);
            if added == 0 {
                return Err(TlsSetupError);
            }
            // ring 后端（ADR-0041 D108）：aws-lc-rs 要在 Windows 上带 C 工具链与 NASM 构建，ring 不要；
            // rustls 0.23.48 起把它标为“不支持后量子密钥交换”的弃用，连本机与自建服务够用，不换。
            #[allow(deprecated, reason = "ring 后端不支持后量子密钥交换；见 ADR-0041 D108")]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|_| TlsSetupError)?
                .with_root_certificates(roots)
                .with_no_client_auth();
            Ok(Arc::new(config))
        })
        .clone()
}

/// 为 `host`（域名或 IP 文本）新建一个客户端连接状态。SNI 与证书校验都按这个主机名（IP 字面量按 IP）。
pub(crate) fn client(host: &str) -> Result<ClientConnection, TlsSetupError> {
    let name = ServerName::try_from(host.to_string()).map_err(|_| TlsSetupError)?;
    ClientConnection::new(config()?, name).map_err(|_| TlsSetupError)
}
