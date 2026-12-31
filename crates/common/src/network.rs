use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::error::{ErrorCode, PithError, Result};

/// Default loopback bind address (strictly local to the host machine).
pub const DEFAULT_BIND_HOST: &str = "127.0.0.1";
/// Default local API server port.
pub const DEFAULT_BIND_PORT: u16 = 1234;
/// mDNS service type for optional local-link LAN discovery.
pub const MDNS_SERVICE_TYPE: &str = "_pith._tcp.local.";

/// Hard LAN-only network policy enforced inside the Rust backend.
///
/// Running models are restricted strictly to loopback or private LAN addresses
/// so external internet clients cannot access the runtime.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetworkPolicy {
    pub bind_addr: SocketAddr,
    pub lan_enabled: bool,
    pub require_auth_on_lan: bool,
    pub reject_public_forwarded_headers: bool,
}

impl NetworkPolicy {
    /// Builds and validates a `NetworkPolicy` from user configuration.
    ///
    /// Rejects wildcard binds (`0.0.0.0`, `::`), public/routable IPs, and
    /// disabling authentication while LAN mode is enabled.
    pub fn from_config(
        host: &str,
        port: u16,
        lan_enabled: bool,
        require_auth_on_lan: bool,
        reject_public_forwarded_headers: bool,
    ) -> Result<Self> {
        if port == 0 {
            return Err(PithError::new(
                ErrorCode::InvalidPort,
                "server port must be between 1 and 65535",
            )
            .with_hint("set server.port to a valid unprivileged port such as 1234"));
        }

        if lan_enabled && !require_auth_on_lan {
            return Err(PithError::new(
                ErrorCode::AuthRequiredOnLan,
                "API key authentication is mandatory when LAN mode is enabled",
            )
            .with_hint("keep server.require_auth_on_lan = true to protect your local network"));
        }

        let bind_addr = validate_bind_addr(host, port, lan_enabled)?;

        Ok(Self {
            bind_addr,
            lan_enabled,
            require_auth_on_lan,
            reject_public_forwarded_headers,
        })
    }

    pub fn validate_peer(&self, peer_ip: IpAddr) -> Result<()> {
        validate_peer_ip(peer_ip, self.lan_enabled)
    }

    pub fn validate_forwarded(&self, header_value: &str) -> Result<()> {
        if !self.reject_public_forwarded_headers {
            return Ok(());
        }
        validate_forwarded_header(header_value, self.lan_enabled)
    }
}

/// Normalizes IPv4-mapped IPv6 addresses (e.g. `::ffff:192.168.1.5`) to IPv4.
pub fn normalize_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4),
        IpAddr::V4(v4) => IpAddr::V4(v4),
    }
}

/// Returns true only for private LAN addresses (RFC1918 IPv4 or IPv6 ULA).
///
/// Explicitly excludes loopback, wildcard/unspecified, multicast, broadcast,
/// CGNAT (`100.64.0.0/10`), and all globally routable public addresses.
pub fn is_private_lan_ip(ip: IpAddr) -> bool {
    match normalize_ip(ip) {
        IpAddr::V4(v4) => is_rfc1918_v4(v4),
        IpAddr::V6(v6) => is_ula_v6(v6),
    }
}

/// Returns true only for loopback (`127.0.0.0/8`, `::1`) or private LAN IPs.
pub fn is_allowed_local_ip(ip: IpAddr) -> bool {
    let normalized = normalize_ip(ip);
    normalized.is_loopback() || is_private_lan_ip(normalized)
}

fn is_rfc1918_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    // 10.0.0.0/8
    o[0] == 10
        // 172.16.0.0/12
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        // 192.168.0.0/16
        || (o[0] == 192 && o[1] == 168)
}

fn is_ula_v6(ip: Ipv6Addr) -> bool {
    // fc00::/7 (Unique Local Address)
    (ip.segments()[0] & 0xfe00) == 0xfc00
}

/// Validates that a bind host/port strictly targets loopback or an explicit
/// private LAN interface IP. Wildcard and public binds are always rejected.
pub fn validate_bind_addr(host: &str, port: u16, allow_lan: bool) -> Result<SocketAddr> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return Err(
            PithError::new(ErrorCode::InvalidConfig, "server bind host cannot be empty")
                .with_hint("use 127.0.0.1 for host-only mode or a specific private LAN IP"),
        );
    }

    let ip: IpAddr = if trimmed.eq_ignore_ascii_case("localhost") {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        let stripped = trimmed
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(trimmed);
        stripped.parse::<IpAddr>().map_err(|_| {
            PithError::new(
                ErrorCode::InvalidConfig,
                format!("invalid bind IP address '{trimmed}': must be a literal loopback or private LAN IP"),
            )
            .with_hint("use 127.0.0.1, ::1, or an RFC1918 address such as 192.168.1.10")
        })?
    };

    let normalized = normalize_ip(ip);

    if normalized.is_unspecified() {
        return Err(PithError::new(
            ErrorCode::WildcardBindForbidden,
            format!(
                "wildcard bind address '{normalized}' is forbidden to prevent accidental internet exposure"
            ),
        )
        .with_hint("bind strictly to 127.0.0.1 or a specific private LAN interface IP (e.g. 192.168.x.x)"));
    }

    if normalized.is_loopback() {
        return Ok(SocketAddr::new(normalized, port));
    }

    if is_private_lan_ip(normalized) {
        if !allow_lan {
            return Err(PithError::new(
                ErrorCode::PublicNetworkForbidden,
                format!("cannot bind to LAN address '{normalized}' while LAN mode is disabled"),
            )
            .with_hint("explicitly enable server.lan_enabled = true and require API key auth"));
        }
        return Ok(SocketAddr::new(normalized, port));
    }

    Err(PithError::new(
        ErrorCode::PublicNetworkForbidden,
        format!(
            "bind address '{normalized}' is not a loopback or private LAN address and is blocked"
        ),
    )
    .with_hint("Pith only allows serving on loopback (127.0.0.1/::1) or private LAN (10/8, 172.16/12, 192.168/16, fc00::/7)"))
}

/// Defense-in-depth per-connection peer IP check.
pub fn validate_peer_ip(peer_ip: IpAddr, allow_lan: bool) -> Result<()> {
    let normalized = normalize_ip(peer_ip);

    if normalized.is_loopback() {
        return Ok(());
    }

    if is_private_lan_ip(normalized) {
        if allow_lan {
            return Ok(());
        }
        return Err(PithError::new(
            ErrorCode::Forbidden,
            format!("LAN peer '{normalized}' rejected because server is in loopback-only mode"),
        )
        .with_hint("enable LAN mode explicitly and authenticate with a pith_live_ API key"));
    }

    Err(PithError::new(
        ErrorCode::PublicNetworkForbidden,
        format!("non-LAN peer '{normalized}' blocked by LAN-only policy"),
    )
    .with_hint("access Pith only from loopback or a trusted device on your local network"))
}

/// Rejects proxy forwarding headers (`X-Forwarded-For`, `X-Real-IP`, `Forwarded`)
/// that originate from non-LAN / public IP addresses.
pub fn validate_forwarded_header(header_value: &str, allow_lan: bool) -> Result<()> {
    for part in header_value.split(',') {
        let candidate = extract_forwarded_ip_token(part);
        if candidate.is_empty() {
            continue;
        }
        let ip: IpAddr = candidate.parse().map_err(|_| {
            PithError::new(
                ErrorCode::PublicNetworkForbidden,
                "rejected request with unparseable forwarding header IP",
            )
            .with_hint("do not expose Pith behind a public reverse proxy")
        })?;
        validate_peer_ip(ip, allow_lan).map_err(|_| {
            PithError::new(
                ErrorCode::PublicNetworkForbidden,
                format!(
                    "forwarded client IP '{}' blocked by LAN-only policy",
                    normalize_ip(ip)
                ),
            )
            .with_hint("Pith refuses proxied traffic from outside your local network")
        })?;
    }
    Ok(())
}

fn extract_forwarded_ip_token(entry: &str) -> &str {
    // Handle RFC 7239 `for=1.2.3.4;proto=https` as well as plain `X-Forwarded-For`.
    let mut token = entry.trim();
    for segment in token.split(';') {
        let seg = segment.trim();
        if let Some(rest) = seg
            .strip_prefix("for=")
            .or_else(|| seg.strip_prefix("FOR="))
            .or_else(|| seg.strip_prefix("For="))
        {
            token = rest.trim();
            break;
        }
    }

    let unquoted = token
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(token);

    if let Some(bracketed) = unquoted.strip_prefix('[') {
        if let Some(end) = bracketed.find(']') {
            return &bracketed[..end];
        }
    }

    // Strip IPv4:port while keeping bare IPv6 intact.
    if unquoted.matches(':').count() == 1 {
        if let Some((host, port)) = unquoted.rsplit_once(':') {
            if port.chars().all(|c| c.is_ascii_digit()) {
                return host;
            }
        }
    }

    unquoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_loopback_by_default() {
        let addr = validate_bind_addr("127.0.0.1", 1234, false).expect("loopback allowed");
        assert_eq!(addr.to_string(), "127.0.0.1:1234");

        let addr_v6 = validate_bind_addr("::1", 1234, false).expect("ipv6 loopback allowed");
        assert_eq!(addr_v6.to_string(), "[::1]:1234");

        let local = validate_bind_addr("localhost", 1234, false).expect("localhost allowed");
        assert_eq!(local.to_string(), "127.0.0.1:1234");
    }

    #[test]
    fn rejects_wildcard_binds_always() {
        for host in ["0.0.0.0", "::", "[::]"] {
            for allow_lan in [false, true] {
                let err = validate_bind_addr(host, 1234, allow_lan).expect_err("wildcard blocked");
                assert_eq!(err.code, ErrorCode::WildcardBindForbidden);
            }
        }
    }

    #[test]
    fn enforces_rfc1918_and_ula_only_for_lan() {
        // Blocked when LAN mode is off
        let err = validate_bind_addr("192.168.1.50", 1234, false).expect_err("lan off");
        assert_eq!(err.code, ErrorCode::PublicNetworkForbidden);

        // Allowed when LAN mode is explicitly enabled
        assert!(validate_bind_addr("192.168.1.50", 1234, true).is_ok());
        assert!(validate_bind_addr("10.0.0.5", 1234, true).is_ok());
        assert!(validate_bind_addr("172.16.4.2", 1234, true).is_ok());
        assert!(validate_bind_addr("172.31.255.1", 1234, true).is_ok());
        assert!(validate_bind_addr("fd12:3456:789a::1", 1234, true).is_ok());

        // Public, CGNAT, and edge-of-range IPs are ALWAYS blocked
        for host in [
            "8.8.8.8",
            "1.1.1.1",
            "172.15.255.255",
            "172.32.0.1",
            "192.169.0.1",
            "100.64.0.1",
            "2001:db8::1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
        ] {
            let err = validate_bind_addr(host, 1234, true).expect_err("public/non-LAN blocked");
            assert_eq!(err.code, ErrorCode::PublicNetworkForbidden, "host={host}");
        }
    }

    #[test]
    fn rejects_arbitrary_hostnames() {
        let err = validate_bind_addr("example.com", 1234, true).expect_err("hostname blocked");
        assert_eq!(err.code, ErrorCode::InvalidConfig);
    }

    #[test]
    fn network_policy_requires_auth_on_lan_and_valid_port() {
        let err = NetworkPolicy::from_config("192.168.1.20", 1234, true, false, true)
            .expect_err("must require auth on LAN");
        assert_eq!(err.code, ErrorCode::AuthRequiredOnLan);

        let err_port = NetworkPolicy::from_config("127.0.0.1", 0, false, true, true)
            .expect_err("port 0 rejected");
        assert_eq!(err_port.code, ErrorCode::InvalidPort);

        let ok = NetworkPolicy::from_config("192.168.1.20", 1234, true, true, true)
            .expect("valid LAN policy");
        assert!(ok.lan_enabled);
        assert!(ok.require_auth_on_lan);
    }

    #[test]
    fn validates_peer_and_forwarded_ips() {
        let pub_ip: IpAddr = "203.0.113.5".parse().expect("valid ip");
        let lan_ip: IpAddr = "192.168.1.42".parse().expect("valid ip");
        let mapped_pub: IpAddr = "::ffff:8.8.4.4".parse().expect("valid ip");
        let mapped_lan: IpAddr = "::ffff:10.0.0.8".parse().expect("valid ip");

        assert!(validate_peer_ip(lan_ip, false).is_err());
        assert!(validate_peer_ip(lan_ip, true).is_ok());
        assert!(validate_peer_ip(mapped_lan, true).is_ok());
        assert!(validate_peer_ip(pub_ip, true).is_err());
        assert!(validate_peer_ip(mapped_pub, true).is_err());

        assert!(validate_forwarded_header("192.168.1.10, 10.0.0.2", true).is_ok());
        assert!(validate_forwarded_header("for=\"[fd00::1]:54321\";proto=http", true).is_ok());
        assert!(validate_forwarded_header("192.168.1.10, 8.8.8.8", true).is_err());
        assert!(validate_forwarded_header("for=203.0.113.9:8080", true).is_err());
        assert!(validate_forwarded_header("invalid-token", true).is_err());
    }
}
