//! Finding OvishaViewer hosts on the same network with mDNS (Bonjour / Avahi style).
//! Nothing leaves the local network: no server is asked.

use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};

use crate::{NetError, Result};

/// mDNS service type every host announces.
pub const SERVICE_TYPE: &str = "_ovishaviewer._udp.local.";

/// A host seen on the local network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// Display name the host chose.
    pub name: String,
    /// Addresses to try, IPv4 first.
    pub addrs: Vec<SocketAddr>,
}

/// Keeps announcing this computer while it is alive; stops when dropped.
pub struct Announcer {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Announcer {
    /// Announces `name` on `port` on every network interface.
    pub fn start(name: &str, port: u16) -> Result<Announcer> {
        let err = |e: mdns_sd::Error| NetError::Discovery(e.to_string());
        let daemon = ServiceDaemon::new().map_err(err)?;
        let host = format!("ovv-{}.local.", host_label(name));
        let props = [("name", name), ("v", env!("CARGO_PKG_VERSION"))];
        let info = ServiceInfo::new(SERVICE_TYPE, name, &host, (), port, &props[..])
            .map_err(err)?
            .enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        daemon.register(info).map_err(err)?;
        Ok(Announcer { daemon, fullname })
    }
}

impl Drop for Announcer {
    fn drop(&mut self) {
        // Say goodbye so viewers drop us from their lists straight away.
        if let Ok(done) = self.daemon.unregister(&self.fullname) {
            let _ = done.recv_timeout(Duration::from_millis(500));
        }
        let _ = self.daemon.shutdown();
    }
}

/// Listens for hosts for `wait`, then returns what it found, sorted by name.
pub fn discover(wait: Duration) -> Result<Vec<Peer>> {
    let err = |e: mdns_sd::Error| NetError::Discovery(e.to_string());
    let daemon = ServiceDaemon::new().map_err(err)?;
    let events = daemon.browse(SERVICE_TYPE).map_err(err)?;
    let deadline = Instant::now() + wait;
    let mut peers: Vec<Peer> = Vec::new();

    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        let Ok(event) = events.recv_timeout(left) else { break };
        if let ServiceEvent::ServiceResolved(info) = event {
            let name = info
                .get_property_val_str("name")
                .map(str::to_string)
                .unwrap_or_else(|| mdns_sd::instance_name_unescaped(&info.fullname));
            let mut ips: Vec<IpAddr> = info.get_addresses().iter().map(|ip| ip.to_ip_addr()).collect();
            ips.sort_by_key(|ip| (ip.is_ipv6(), ip.is_loopback(), *ip));
            let addrs = ips.into_iter().map(|ip| SocketAddr::new(ip, info.get_port())).collect();
            match peers.iter_mut().find(|p| p.name == name) {
                Some(p) => p.addrs = addrs,
                None => peers.push(Peer { name, addrs }),
            }
        }
    }
    let _ = daemon.stop_browse(SERVICE_TYPE);
    let _ = daemon.shutdown();
    peers.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(peers)
}

/// Turns a display name into a valid DNS label: letters, digits and dashes.
fn host_label(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    out.truncate(40);
    if out.is_empty() { "host".into() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_labels_are_dns_safe() {
        assert_eq!(host_label("Akshay's Laptop"), "akshay-s-laptop");
        assert_eq!(host_label("पुणे"), "host");
        assert_eq!(host_label("  office--pc 2 "), "office-pc-2");
    }
}
