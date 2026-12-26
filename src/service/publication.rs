//! Publish one DNS-SD service for the HTTP listeners owned by this process.
use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use std::time::Duration;

const SERVICE: &str = "_labelprinter._tcp.local.";
const TXT: &[(&str, &str)] = &[("path", "/"), ("mcp", "/mcp")];

fn record(port: u16) -> mdns_sd::Result<ServiceInfo> {
    // Vault identifies each running server by this alias. Never claim the
    // host records owned by the system's Bonjour responder.
    let host = format!("labelprinter-{}.local.", uuid::Uuid::new_v4().simple());
    Ok(ServiceInfo::new(SERVICE, "LabelPrinter", &host, (), port, TXT)?.enable_addr_auto())
}

pub(super) struct Publication {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Publication {
    pub(super) fn publish(port: u16, ipv6: bool) -> Option<Self> {
        match Self::start(port, ipv6) {
            Ok(service) => Some(service),
            Err(error) => {
                eprintln!("LabelPrinter 局域网发布失败，仍可通过访问地址连接：{error}");
                None
            }
        }
    }

    fn start(port: u16, ipv6: bool) -> mdns_sd::Result<Self> {
        let info = record(port)?;
        let daemon = ServiceDaemon::new()?;
        // The HTTP server always binds IPv4. Follow non-loopback interfaces
        // automatically, but only advertise IPv6 if its listener also bound.
        let service = Self {
            daemon,
            fullname: info.get_fullname().to_owned(),
        };
        if !ipv6 {
            service.daemon.disable_interface(IfKind::IPv6)?;
        }
        service.daemon.register(info)?;
        Ok(service)
    }
}

impl Drop for Publication {
    fn drop(&mut self) {
        // Commands run in order. Shutdown alone does not send goodbye records.
        if let Err(error) = self.daemon.unregister(&self.fullname) {
            eprintln!("LabelPrinter 撤销局域网发布失败：{error}");
        }
        if let Ok(done) = self.daemon.shutdown() {
            let _ = done.recv_timeout(Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertises_only_the_bound_web_and_mcp_endpoints() {
        let info = record(31987).unwrap();
        assert_eq!(
            info.get_fullname(),
            "LabelPrinter._labelprinter._tcp.local."
        );
        let host = info.get_hostname();
        let id = host
            .strip_prefix("labelprinter-")
            .unwrap()
            .strip_suffix(".local.")
            .unwrap();
        uuid::Uuid::parse_str(id).unwrap();
        assert_ne!(host, record(31987).unwrap().get_hostname());
        assert_eq!(info.get_port(), 31987);
        assert_eq!(info.get_properties().iter().count(), 2);
        assert_eq!(info.get_property_val_str("path"), Some("/"));
        assert_eq!(info.get_property_val_str("mcp"), Some("/mcp"));
        assert!(info.is_addr_auto());
    }
}
