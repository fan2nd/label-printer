//! Publish both names for the lifetime of the print center's local task set.
use mdns_sd::{DaemonEvent, ServiceDaemon, ServiceInfo};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    time::Duration,
};

fn addresses(ips: impl Iterator<Item = IpAddr>, ipv6: bool) -> Vec<IpAddr> {
    // Link-local addresses are scoped to a single interface. The responder
    // matches subnets, which can announce another interface's fe80::1 on LAN.
    // Use the same unicast addresses that MdnsFind can bind to a listener.
    let mut result: Vec<_> = ips
        .map(|ip| ip.to_canonical())
        .filter(|ip| !ip.is_loopback() && !ip.is_multicast() && !ip.is_unspecified())
        .filter(|ip| match ip {
            IpAddr::V4(ip) => !ip.is_link_local() && !ip.is_broadcast(),
            IpAddr::V6(ip) => ipv6 && !ip.is_unicast_link_local(),
        })
        .collect();
    result.sort_unstable();
    result.dedup();
    result
}

fn records(port: u16, instance: &str, ips: &[IpAddr]) -> mdns_sd::Result<[ServiceInfo; 2]> {
    // Only the stable HTTP name should ask MdnsFind for a port 80 route.
    let mut txt = vec![("path", "/"), ("mcp", "/mcp")];
    let vault = ServiceInfo::new(
        "_labelprinter._tcp.local.",
        "LabelPrinter",
        instance,
        ips,
        port,
        txt.as_slice(),
    )?;
    txt.push(("scheme", "http"));
    let web = ServiceInfo::new(
        "_http._tcp.local.",
        "LabelPrinter",
        "labelprinter.local.",
        ips,
        port,
        txt.as_slice(),
    )?;
    Ok([vault, web])
}

pub(super) async fn publish(port: u16, ipv6: bool) {
    if let Err(error) = run(port, ipv6).await {
        eprintln!("LabelPrinter 局域网发布失败，仍可通过访问地址连接：{error}");
    }
}

struct Publication {
    daemon: ServiceDaemon,
    names: Vec<String>,
}

async fn run(port: u16, ipv6: bool) -> Result<(), Box<dyn std::error::Error>> {
    let mut service = Publication {
        daemon: ServiceDaemon::new()?,
        names: Vec::new(),
    };
    // Select entire loopback interfaces by address. Matching only loopback
    // IPs would leave macOS lo0 joined via its link-local fe80::1.
    service.daemon.disable_interface(vec![
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ])?;
    let events = service.daemon.monitor()?;
    // Vault uses this identity to invalidate old previews only on a restart.
    let instance = format!("labelprinter-{}.local.", uuid::Uuid::new_v4().simple());
    let mut previous = Vec::new();
    loop {
        let interfaces = if_addrs::get_if_addrs()?;
        let ips = addresses(
            interfaces.iter().filter(|i| i.is_oper_up()).map(|i| i.ip()),
            ipv6,
        );
        if ips != previous {
            if ips.is_empty() {
                service.withdraw();
            } else {
                // Re-register in place so a delayed goodbye cannot erase the update.
                for info in records(port, &instance, &ips)? {
                    let name = info.get_fullname().to_owned();
                    service.daemon.register(info)?;
                    if !service.names.contains(&name) {
                        service.names.push(name);
                    }
                }
            }
            previous = ips;
        }
        loop {
            match events.recv_async().await? {
                DaemonEvent::IpAdd(_) | DaemonEvent::IpDel(_) => break,
                DaemonEvent::Error(error) => eprintln!("LabelPrinter 局域网发布异常：{error}"),
                _ => (),
            }
        }
    }
}

impl Publication {
    fn withdraw(&mut self) {
        for name in self.names.drain(..) {
            if let Err(error) = self.daemon.unregister(&name) {
                eprintln!("LabelPrinter 撤销 {name} 失败：{error}");
            }
        }
    }
}

impl Drop for Publication {
    fn drop(&mut self) {
        // Shutdown alone does not send goodbye records.
        self.withdraw();
        if let Ok(done) = self.daemon.shutdown() {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_addresses_cannot_send_lan_users_to_another_host() {
        let ips = [
            "fe80::1",
            "fe80::42",
            "169.254.1.2",
            "127.0.0.1",
            "::1",
            "192.168.5.20",
            "fd12::5",
            "::ffff:192.168.5.20",
        ]
        .map(|s| s.parse::<IpAddr>().unwrap());
        let lan = addresses(ips.into_iter(), true);
        assert_eq!(lan, [ips[5], ips[6]]);
        assert_eq!(addresses(ips.into_iter(), false), [ips[5]]);
        for info in records(31987, "labelprinter-uuid.local.", &lan).unwrap() {
            assert!(!info.is_addr_auto());
            assert_eq!(info.get_addresses().len(), 2);
            assert!(lan.iter().all(|ip| info.get_addresses().contains(ip)));
        }
    }

    #[test]
    fn stable_web_and_vault_instance_share_the_bound_port() {
        let instance = format!("labelprinter-{}.local.", uuid::Uuid::new_v4().simple());
        let [vault, web] = records(31987, &instance, &["192.168.1.5".parse().unwrap()]).unwrap();
        let [updated, next_web] = records(42315, &instance, &["fd12::1".parse().unwrap()]).unwrap();
        assert_eq!(web.get_fullname(), "LabelPrinter._http._tcp.local.");
        assert_eq!(web.get_hostname(), "labelprinter.local.");
        assert_eq!(next_web.get_hostname(), web.get_hostname());
        assert_eq!(web.get_property_val_str("scheme"), Some("http"));
        assert_eq!(web.get_properties().iter().count(), 3);
        assert_eq!(
            vault.get_fullname(),
            "LabelPrinter._labelprinter._tcp.local."
        );
        assert_eq!(vault.get_hostname(), instance);
        assert_eq!(updated.get_hostname(), instance);
        assert_eq!(vault.get_properties().iter().count(), 2);
        for (port, pair) in [(31987, [vault, web]), (42315, [updated, next_web])] {
            for info in pair {
                assert_eq!(info.get_port(), port);
                assert_eq!(info.get_property_val_str("path"), Some("/"));
                assert_eq!(info.get_property_val_str("mcp"), Some("/mcp"));
                assert!(info.requires_probe());
            }
        }
    }
}
