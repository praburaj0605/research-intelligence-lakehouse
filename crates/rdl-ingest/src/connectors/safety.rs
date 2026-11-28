//! Connector safety (EN-1.5, TD-051): which hosts the platform may connect to.
//!
//! A host must match the deployment's allow-list (empty = any host), and every
//! address it resolves to must be a public address, unless the operator has
//! allowed that private network (`RDL_CONNECTORS__ALLOWED_NETWORKS`, for
//! on-premises installs). This blocks loopback, private, link-local and
//! cloud-metadata addresses, including IPv4 hidden in IPv6. The caller connects
//! to the checked address, not to a fresh lookup, so DNS rebinding cannot swap
//! it afterwards.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// Host patterns: `db.example.org` or `*.example.org`. Empty = any host.
    pub allowed_hosts: Vec<String>,
    /// Private networks that are allowed (CIDR), e.g. `10.20.0.0/16`.
    pub allowed_networks: Vec<Network>,
    /// Allow connections without TLS (`tls = disable`); off in production.
    pub allow_plaintext: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    addr: IpAddr,
    prefix: u8,
}

impl Network {
    pub fn parse(s: &str) -> Result<Self, String> {
        let (a, p) = s
            .trim()
            .split_once('/')
            .ok_or_else(|| format!("{s}: expected address/prefix"))?;
        let addr: IpAddr = a.parse().map_err(|_| format!("{s}: bad address"))?;
        let prefix: u8 = p.parse().map_err(|_| format!("{s}: bad prefix"))?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        if prefix > max {
            return Err(format!("{s}: prefix longer than {max}"));
        }
        Ok(Self { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, ip) {
            (IpAddr::V4(n), IpAddr::V4(i)) => {
                mask32(u32::from(n), self.prefix) == mask32(u32::from(i), self.prefix)
            }
            (IpAddr::V6(n), IpAddr::V6(i)) => {
                mask128(u128::from(n), self.prefix) == mask128(u128::from(i), self.prefix)
            }
            _ => false,
        }
    }
}

fn mask32(v: u32, p: u8) -> u32 {
    if p == 0 {
        0
    } else {
        v & (u32::MAX << (32 - p))
    }
}
fn mask128(v: u128, p: u8) -> u128 {
    if p == 0 {
        0
    } else {
        v & (u128::MAX << (128 - p))
    }
}

fn v4_public(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let in_net =
        |a: [u8; 4], p: u8| mask32(u32::from(ip), p) == mask32(u32::from(Ipv4Addr::from(a)), p);
    !(o[0] == 0                         // "this network"
        || ip.is_loopback()             // 127/8
        || ip.is_private()              // 10/8, 172.16/12, 192.168/16
        || ip.is_link_local()           // 169.254/16, incl. cloud metadata 169.254.169.254
        || in_net([100, 64, 0, 0], 10)  // carrier-grade NAT
        || in_net([192, 0, 0, 0], 24)   // IETF protocol assignments
        || in_net([192, 0, 2, 0], 24) || in_net([198, 51, 100, 0], 24) || in_net([203, 0, 113, 0], 24) // documentation
        || in_net([198, 18, 0, 0], 15)  // benchmarking
        || ip.is_multicast()            // 224/4
        || o[0] >= 240) // reserved and broadcast
}

fn v6_public(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return v4_public(v4);
    }
    let s = ip.segments();
    // NAT64 (64:ff9b::/96) carries an IPv4 address in the last 32 bits.
    if s[0] == 0x64 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0] {
        return v4_public(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    !(ip.is_unspecified()
        || ip.is_loopback()
        || (s[0] & 0xfe00) == 0xfc00     // unique local fc00::/7
        || (s[0] & 0xffc0) == 0xfe80     // link-local fe80::/10
        || (s[0] & 0xff00) == 0xff00     // multicast
        || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
        || s[..6] == [0, 0, 0, 0, 0, 0]) // IPv4-compatible (deprecated) and other ::/96
}

/// Whether an address is public on the internet.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v4_public(v),
        IpAddr::V6(v) => v6_public(v),
    }
}

fn host_allowed(host: &str, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return true;
    }
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    patterns.iter().any(|p| {
        let p = p.trim().to_ascii_lowercase();
        match p.strip_prefix("*.") {
            Some(suffix) => h.ends_with(&format!(".{suffix}")),
            None => h == p,
        }
    })
}

impl Policy {
    /// Resolve `host` and return the addresses the caller may connect to, or why not.
    pub async fn check(
        &self,
        host: &str,
        port: u16,
        tls_disabled: bool,
    ) -> Result<Vec<SocketAddr>, String> {
        let bare = self.precheck(host, tls_disabled)?;
        let addrs: Vec<SocketAddr> = match bare.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => tokio::time::timeout(
                Duration::from_secs(10),
                tokio::net::lookup_host((bare, port)),
            )
            .await
            .map_err(|_| format!("Looking up {bare} timed out."))?
            .map_err(|_| format!("{bare} could not be found."))?
            .collect(),
        };
        self.vet(bare, addrs)
    }

    /// [`Self::check`] for synchronous callers (a storage endpoint handed out by
    /// an Iceberg catalog, EN-2.1). Resolution blocks the calling thread.
    pub fn check_blocking(
        &self,
        host: &str,
        port: u16,
        tls_disabled: bool,
    ) -> Result<Vec<SocketAddr>, String> {
        use std::net::ToSocketAddrs;
        let bare = self.precheck(host, tls_disabled)?;
        let addrs: Vec<SocketAddr> = match bare.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => (bare, port)
                .to_socket_addrs()
                .map_err(|_| format!("{bare} could not be found."))?
                .collect(),
        };
        self.vet(bare, addrs)
    }

    fn precheck<'h>(&self, host: &'h str, tls_disabled: bool) -> Result<&'h str, String> {
        if tls_disabled && !self.allow_plaintext {
            return Err("This deployment requires TLS for database connections.".into());
        }
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        if !host_allowed(bare, &self.allowed_hosts) {
            return Err(format!(
                "{bare} is not on this deployment's list of allowed database hosts."
            ));
        }
        Ok(bare)
    }

    fn vet(&self, bare: &str, addrs: Vec<SocketAddr>) -> Result<Vec<SocketAddr>, String> {
        if addrs.is_empty() {
            return Err(format!("{bare} could not be found."));
        }
        for a in &addrs {
            let ip = a.ip();
            if !is_public(ip) && !self.allowed_networks.iter().any(|n| n.contains(ip)) {
                return Err(format!(
                    "{bare} resolves to a private or reserved address, which is not allowed. An operator can allow a private network for on-premises databases."
                ));
            }
        }
        Ok(addrs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_addresses() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.20.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "192.0.2.1",
            "::1",
            "::",
            "fd00::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "::127.0.0.1",
            "2001:db8::1",
        ] {
            assert!(!is_public(bad.parse().unwrap()), "{bad} should be blocked");
        }
        for good in [
            "8.8.8.8",
            "1.1.1.1",
            "52.95.110.1",
            "2a00:1450:4009:80b::200e",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
        ] {
            assert!(is_public(good.parse().unwrap()), "{good} should be allowed");
        }
    }

    #[test]
    fn networks() {
        let n = Network::parse("10.20.0.0/16").unwrap();
        assert!(n.contains("10.20.9.9".parse().unwrap()));
        assert!(!n.contains("10.21.0.1".parse().unwrap()));
        assert!(!n.contains("::1".parse().unwrap()));
        assert!(
            Network::parse("fd00::/8")
                .unwrap()
                .contains("fd12::1".parse().unwrap())
        );
        assert!(Network::parse("10.0.0.0/33").is_err());
        assert!(Network::parse("10.0.0.0").is_err());
        assert!(Network::parse("x/8").is_err());
    }

    #[test]
    fn host_patterns() {
        let p = vec!["db.example.org".to_string(), "*.uni.example".to_string()];
        assert!(host_allowed("db.example.org", &p));
        assert!(host_allowed("DB.Example.org.", &p));
        assert!(host_allowed("pg.research.uni.example", &p));
        assert!(!host_allowed("uni.example", &p));
        assert!(!host_allowed("evil-uni.example", &p));
        assert!(!host_allowed("db.example.org.evil.com", &p));
        assert!(host_allowed("anything", &[]));
    }

    #[tokio::test]
    async fn checks_before_connecting() {
        let open = Policy::default();
        assert!(open.check("127.0.0.1", 5432, false).await.is_err());
        assert!(open.check("[::1]", 5432, false).await.is_err());
        assert!(open.check("localhost", 5432, false).await.is_err());
        assert!(open.check("8.8.8.8", 5432, false).await.is_ok());
        assert!(
            open.check("8.8.8.8", 5432, true)
                .await
                .unwrap_err()
                .contains("requires TLS")
        );
        let onprem = Policy {
            allowed_networks: vec![Network::parse("127.0.0.0/8").unwrap()],
            allow_plaintext: true,
            ..Default::default()
        };
        assert_eq!(
            onprem.check("127.0.0.1", 5432, true).await.unwrap()[0].port(),
            5432
        );
        let listed = Policy {
            allowed_hosts: vec!["*.example.org".into()],
            ..Default::default()
        };
        assert!(
            listed
                .check("8.8.8.8", 5432, false)
                .await
                .unwrap_err()
                .contains("not on this deployment's list")
        );
    }
}
