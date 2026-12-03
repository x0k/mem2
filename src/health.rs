//! `mem2 --healthcheck`: probe the local HTTP service without curl.
//!
//! The distroless runtime has no shell and no curl, so the container health check
//! runs this binary again with `--healthcheck`. The probe is a plain blocking TCP
//! request: it must not initialise tracing, config or the database, and it must
//! work while the service is still starting.

use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs as _};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};

const TIMEOUT: Duration = Duration::from_secs(2);

/// Exit 0 when `/health` answers `200`, otherwise return an error.
pub fn check() -> Result<()> {
    let raw = std::env::var("MEM2_ADDR").unwrap_or_else(|_| mem2::config::DEFAULT_ADDR.to_string());
    let target = target(&raw)?;

    let mut stream = TcpStream::connect_timeout(&target, TIMEOUT)
        .with_context(|| format!("health check: connect to {target}"))?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .context("health check: set read timeout")?;
    stream
        .set_write_timeout(Some(TIMEOUT))
        .context("health check: set write timeout")?;

    write!(
        stream,
        "GET /health HTTP/1.1\r\nHost: {target}\r\nConnection: close\r\n\r\n"
    )
    .context("health check: send request")?;

    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .context("health check: read response")?;
    let response = String::from_utf8_lossy(&response);
    let status = response.lines().next().unwrap_or_default();
    let code = status.split_whitespace().nth(1).unwrap_or_default();
    if code == "200" {
        Ok(())
    } else {
        bail!("health check failed: {status:?}");
    }
}

/// Resolves `MEM2_ADDR` to an address the probe can connect to.
///
/// A wildcard bind (`0.0.0.0`, `[::]`) means "every interface", but the probe
/// must dial a concrete loopback address. `localhost` follows the same
/// normalisation `Config` applies before binding.
fn target(raw: &str) -> Result<SocketAddr> {
    let raw = raw.trim();
    if raw.is_empty() {
        bail!("MEM2_ADDR is empty");
    }
    let raw = raw.replace("localhost", "127.0.0.1");

    let addr = match raw.parse::<SocketAddr>() {
        Ok(addr) => addr,
        Err(_) => raw
            .to_socket_addrs()
            .with_context(|| format!("health check: resolve {raw:?}"))?
            .next()
            .ok_or_else(|| anyhow::anyhow!("health check: {raw:?} resolved to no addresses"))?,
    };

    if addr.ip().is_unspecified() {
        let ip = match addr.ip() {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
        };
        return Ok(SocketAddr::new(ip, addr.port()));
    }
    Ok(addr)
}

#[cfg(test)]
mod tests {
    use super::target;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    #[test]
    fn wildcard_addresses_probe_loopback() {
        let v4 = target("0.0.0.0:8799").unwrap();
        assert_eq!(v4.ip(), IpAddr::V4(Ipv4Addr::LOCALHOST));
        assert_eq!(v4.port(), 8799);

        let v6 = target("[::]:8799").unwrap();
        assert_eq!(v6.ip(), IpAddr::V6(Ipv6Addr::LOCALHOST));
        assert_eq!(v6.port(), 8799);
    }

    #[test]
    fn explicit_address_is_kept() {
        assert_eq!(
            target("127.0.0.1:8799").unwrap().to_string(),
            "127.0.0.1:8799"
        );
    }

    #[test]
    fn localhost_follows_config_normalisation() {
        assert_eq!(
            target("localhost:8799").unwrap().to_string(),
            "127.0.0.1:8799"
        );
    }

    #[test]
    fn a_missing_port_is_an_error() {
        assert!(target("127.0.0.1").is_err());
    }
}
