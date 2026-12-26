//! Opening slskd's listen port on the home router, so other Soulseek users
//! can connect to us.
//!
//! Soulseek peers reach each other directly. When neither side can accept a
//! connection, a transfer never starts; when only we cannot, every peer has to
//! wait for us to call it, and many uploads stay queued or fail. slskd itself
//! does not talk to the router (no UPnP, no NAT-PMP), so this module does:
//!
//! 1. UPnP IGD: an SSDP search on the local network, the router's description,
//!    then `AddPortMapping` (TCP, the listen port to this machine) through its
//!    WANIPConnection / WANPPPConnection service.
//! 2. NAT-PMP (RFC 6886), when no UPnP router answered: asked of the usual
//!    router address of this machine's network (`a.b.c.1`).
//!
//! The mapping has a lease and is renewed in the background; it is removed
//! when the module stops slskd. Everything runs in its own task: slskd starts
//! without waiting, and a router that does not answer only ends in a status
//! (and a line in the log), never in an error.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

/// How long the SSDP search listens for routers.
pub const UPNP_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(3);
/// The longest one request to the router may take.
pub const ROUTER_REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
/// The lease asked for; the mapping is renewed well before it ends.
pub const MAPPING_LEASE: Duration = Duration::from_secs(60 * 60);
/// How often a live mapping is renewed.
pub const MAPPING_RENEW_EVERY: Duration = Duration::from_secs(20 * 60);
/// After a failure (no router, port taken), the next try.
pub const MAPPING_RETRY_AFTER: Duration = Duration::from_secs(10 * 60);
/// NAT-PMP: tries and the first wait (doubled each time, RFC 6886 starts at 250 ms).
const NATPMP_TRIES: u32 = 3;
const NATPMP_FIRST_WAIT: Duration = Duration::from_millis(250);
const NATPMP_PORT: u16 = 5351;
/// The name the mapping has in the router's list.
const MAPPING_DESCRIPTION: &str = "Aura Engine (Soulseek)";

const SSDP_ADDR: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
const SSDP_TARGETS: &[&str] = &[
    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
];
/// UPnP's error for "this external port already goes to another address".
const UPNP_CONFLICT: &str = "718";
/// UPnP's error for "only leases of 0 (permanent) here".
const UPNP_ONLY_PERMANENT: &str = "725";

/// Where opening the port stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortMapState {
    /// Off in the settings.
    Off,
    /// Asking the router.
    Pending,
    /// The router forwards the port to this machine.
    Mapped {
        /// "UPnP" or "NAT-PMP".
        via: &'static str,
        /// The router's public address, when it told.
        external_ip: Option<String>,
        /// The router's public address is itself private (a second router or
        /// the provider's CGNAT in front): peers still cannot reach us.
        behind_another_nat: bool,
    },
    /// No router answered UPnP or NAT-PMP (or both are off in the router).
    NoRouter,
    /// The router has this port forwarded to another device.
    PortTaken(String),
    /// The router answered with an error.
    Failed(String),
}

impl PortMapState {
    pub fn is_mapped(&self) -> bool {
        matches!(self, PortMapState::Mapped { .. })
    }
}

impl fmt::Display for PortMapState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PortMapState::Off => f.write_str("port forwarding off"),
            PortMapState::Pending => f.write_str("asking the router to open the port"),
            PortMapState::Mapped { via, external_ip, behind_another_nat } => {
                write!(f, "port open on the router ({via}")?;
                if let Some(ip) = external_ip {
                    write!(f, ", public address {ip}")?;
                }
                f.write_str(")")?;
                if *behind_another_nat {
                    f.write_str("; but that address is private: another router or the provider's NAT is in front")?;
                }
                Ok(())
            }
            PortMapState::NoRouter => f.write_str("the router did not answer (UPnP and NAT-PMP off or not supported)"),
            PortMapState::PortTaken(m) => write!(f, "the port is taken on the router: {m}"),
            PortMapState::Failed(m) => write!(f, "the router refused: {m}"),
        }
    }
}

/// A live mapping, to renew or remove.
#[derive(Debug, Clone)]
enum Mapping {
    Upnp { control_url: String, service: String },
    NatPmp { gateway: Ipv4Addr },
}

/// A port kept open on the router while this lives. Dropping it stops the
/// renewals (the router forgets the mapping when its lease ends);
/// [`PortMap::release`] removes it at once.
pub struct PortMap {
    port: u16,
    state: Arc<Mutex<PortMapState>>,
    mapping: Arc<Mutex<Option<Mapping>>>,
    task: Option<JoinHandle<()>>,
}

impl PortMap {
    /// Starts opening `port` (TCP) in the background. `on_change` is called
    /// with every new state (for a log).
    pub fn spawn(port: u16, on_change: impl Fn(&PortMapState) + Send + Sync + 'static) -> Self {
        let state = Arc::new(Mutex::new(PortMapState::Pending));
        let mapping: Arc<Mutex<Option<Mapping>>> = Arc::new(Mutex::new(None));
        let (st, mp) = (state.clone(), mapping.clone());
        let task = tokio::spawn(async move {
            let set = |s: PortMapState| {
                let mut cur = st.lock().unwrap();
                if *cur != s {
                    on_change(&s);
                    *cur = s;
                }
            };
            on_change(&PortMapState::Pending);
            loop {
                let (s, m) = map_port(port).await;
                let ok = s.is_mapped();
                *mp.lock().unwrap() = m;
                set(s);
                tokio::time::sleep(if ok { MAPPING_RENEW_EVERY } else { MAPPING_RETRY_AFTER }).await;
            }
        });
        Self { port, state, mapping, task: Some(task) }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn state(&self) -> PortMapState {
        self.state.lock().unwrap().clone()
    }

    /// Stops the renewals and removes the mapping from the router.
    pub async fn release(mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
        let m = self.mapping.lock().unwrap().take();
        if let Some(m) = m {
            let _ = tokio::time::timeout(ROUTER_REQUEST_TIMEOUT, unmap(&m, self.port)).await;
        }
    }
}

impl Drop for PortMap {
    fn drop(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
    }
}

/// One try: UPnP first, then NAT-PMP.
async fn map_port(port: u16) -> (PortMapState, Option<Mapping>) {
    let upnp = upnp_map(port).await;
    match upnp {
        Ok((state, m)) => return (state, Some(m)),
        Err(UpnpError::Taken(m)) => return (PortMapState::PortTaken(m), None),
        Err(UpnpError::Refused(m)) => {
            // A router that speaks UPnP and said no: NAT-PMP may still work.
            if let Some(r) = natpmp_try(port).await {
                return r;
            }
            return (PortMapState::Failed(m), None);
        }
        Err(UpnpError::NoRouter) => {}
    }
    match natpmp_try(port).await {
        Some(r) => r,
        None => (PortMapState::NoRouter, None),
    }
}

async fn natpmp_try(port: u16) -> Option<(PortMapState, Option<Mapping>)> {
    let local = local_ipv4(SocketAddr::from(([1, 1, 1, 1], 80))).await?;
    let gateway = usual_gateway(local);
    match natpmp_map(gateway, port, MAPPING_LEASE.as_secs() as u32).await {
        Ok(external_port) if external_port == port => {
            let external_ip = natpmp_external_ip(gateway).await;
            let behind = external_ip.is_some_and(|ip| is_private_v4(ip));
            Some((
                PortMapState::Mapped { via: "NAT-PMP", external_ip: external_ip.map(|i| i.to_string()), behind_another_nat: behind },
                Some(Mapping::NatPmp { gateway }),
            ))
        }
        Ok(other) => {
            // Soulseek tells peers our listen port, so another outside port is no use.
            let _ = natpmp_map(gateway, port, 0).await;
            Some((PortMapState::PortTaken(format!("the router offered outside port {other} instead of {port}")), None))
        }
        Err(NatPmpError::NoAnswer) => None,
        Err(NatPmpError::Code(c)) => Some((PortMapState::Failed(format!("NAT-PMP result {c}")), None)),
    }
}

async fn unmap(m: &Mapping, port: u16) {
    match m {
        Mapping::Upnp { control_url, service, .. } => {
            let body = format!(
                "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>TCP</NewProtocol>"
            );
            let _ = soap(control_url, service, "DeletePortMapping", &body).await;
        }
        Mapping::NatPmp { gateway } => {
            let _ = natpmp_map(*gateway, port, 0).await;
        }
    }
}

// ---------------------------------------------------------------- addresses

/// This machine's address on the way to `to` (no packet is sent).
async fn local_ipv4(to: SocketAddr) -> Option<Ipv4Addr> {
    let s = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    s.connect(to).await.ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

/// The address home routers usually have on `local`'s network.
fn usual_gateway(local: Ipv4Addr) -> Ipv4Addr {
    let o = local.octets();
    Ipv4Addr::new(o[0], o[1], o[2], 1)
}

/// RFC 1918 and the provider's shared space (100.64/10, RFC 6598).
pub(crate) fn is_private_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private() || ip.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]))
}

// ---------------------------------------------------------------- UPnP

enum UpnpError {
    NoRouter,
    Taken(String),
    Refused(String),
}

/// A router's WAN connection service, from its description.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct IgdService {
    pub service_type: String,
    pub control_url: String,
}

fn http() -> Option<reqwest::Client> {
    reqwest::Client::builder().no_proxy().timeout(ROUTER_REQUEST_TIMEOUT).build().ok()
}

async fn upnp_map(port: u16) -> Result<(PortMapState, Mapping), UpnpError> {
    let locations = ssdp_search().await;
    if locations.is_empty() {
        return Err(UpnpError::NoRouter);
    }
    let client = http().ok_or(UpnpError::NoRouter)?;
    let mut last_refusal: Option<UpnpError> = None;
    for loc in locations {
        let Ok(resp) = client.get(&loc).send().await else { continue };
        let Ok(xml) = resp.text().await else { continue };
        let Some(svc) = find_wan_service(&xml, &loc) else { continue };
        let Some(router) = host_port(&svc.control_url) else { continue };
        let Some(local) = local_ipv4(router).await else { continue };
        match upnp_add(&svc, port, local).await {
            Ok(()) => {
                let ip = upnp_external_ip(&svc).await;
                let behind = ip.as_deref().and_then(|s| s.parse::<Ipv4Addr>().ok()).is_some_and(is_private_v4);
                return Ok((
                    PortMapState::Mapped { via: "UPnP", external_ip: ip, behind_another_nat: behind },
                    Mapping::Upnp { control_url: svc.control_url, service: svc.service_type },
                ));
            }
            Err(e) => last_refusal = Some(e),
        }
    }
    Err(last_refusal.unwrap_or(UpnpError::NoRouter))
}

/// Adds the mapping (a permanent one when the router takes no lease; it is
/// removed on stop all the same).
async fn upnp_add(svc: &IgdService, port: u16, local: Ipv4Addr) -> Result<(), UpnpError> {
    let body = |lease: u64| {
        format!(
            "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>TCP</NewProtocol>\
             <NewInternalPort>{port}</NewInternalPort><NewInternalClient>{local}</NewInternalClient>\
             <NewEnabled>1</NewEnabled><NewPortMappingDescription>{MAPPING_DESCRIPTION}</NewPortMappingDescription>\
             <NewLeaseDuration>{lease}</NewLeaseDuration>"
        )
    };
    let refused = |e: String| UpnpError::Refused(e);
    match soap(&svc.control_url, &svc.service_type, "AddPortMapping", &body(MAPPING_LEASE.as_secs())).await {
        Ok(_) => Ok(()),
        Err(SoapError::Upnp(code, _)) if code == UPNP_ONLY_PERMANENT => {
            soap(&svc.control_url, &svc.service_type, "AddPortMapping", &body(0)).await.map_err(|e| refused(e.to_string()))?;
            Ok(())
        }
        Err(SoapError::Upnp(code, desc)) if code == UPNP_CONFLICT => {
            // Ours from an earlier run (another lease): then it is fine.
            let q = format!("<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>TCP</NewProtocol>");
            match soap(&svc.control_url, &svc.service_type, "GetSpecificPortMappingEntry", &q).await {
                Ok(xml) if xml_value(&xml, "NewInternalClient").as_deref() == Some(&local.to_string()) => Ok(()),
                Ok(xml) => Err(UpnpError::Taken(format!(
                    "TCP {port} goes to {}",
                    xml_value(&xml, "NewInternalClient").unwrap_or_else(|| "another device".into())
                ))),
                Err(_) => Err(UpnpError::Taken(format!("TCP {port}: {desc}"))),
            }
        }
        Err(e) => Err(refused(e.to_string())),
    }
}

async fn upnp_external_ip(svc: &IgdService) -> Option<String> {
    let xml = soap(&svc.control_url, &svc.service_type, "GetExternalIPAddress", "").await.ok()?;
    xml_value(&xml, "NewExternalIPAddress").filter(|s| !s.is_empty())
}

/// The LOCATION of every router that answered the SSDP search. Asked from
/// the address on the way to the internet as well as from any: on a machine
/// with a second network card (a Wi-Fi with no network, 169.254.x.x) Windows
/// may send the unbound search out of that one, and the router on the wire
/// never hears it (a MikroTik with UPnP on, 12.12).
async fn ssdp_search() -> Vec<String> {
    let mut binds: Vec<Ipv4Addr> = Vec::new();
    if let Some(ip) = local_ipv4(SocketAddr::from(([1, 1, 1, 1], 80))).await {
        binds.push(ip);
    }
    binds.push(Ipv4Addr::UNSPECIFIED);
    let mut socks = Vec::new();
    for ip in binds {
        let Ok(sock) = UdpSocket::bind(SocketAddr::from((ip, 0))).await else { continue };
        for st in SSDP_TARGETS {
            let msg = format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n"
            );
            let _ = sock.send_to(msg.as_bytes(), SSDP_ADDR).await;
        }
        socks.push(sock);
    }
    let mut out: Vec<String> = Vec::new();
    let mut buf = [0u8; 2048];
    let deadline = tokio::time::Instant::now() + UPNP_DISCOVERY_TIMEOUT;
    // In turn: the answers wait in each socket, and a read past the deadline
    // still takes what is there (tokio's timeout polls the read first).
    for sock in &socks {
        while let Ok(Ok((n, _))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
            if let Some(loc) = ssdp_location(&String::from_utf8_lossy(&buf[..n])) {
                if !out.contains(&loc) {
                    out.push(loc);
                }
            }
        }
    }
    out
}

/// The LOCATION header of an SSDP answer.
pub(crate) fn ssdp_location(answer: &str) -> Option<String> {
    answer.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case("location").then(|| v.trim().to_string()).filter(|v| v.starts_with("http://"))
    })
}

/// `host:port` of an `http://` URL.
fn host_port(url: &str) -> Option<SocketAddr> {
    let rest = url.strip_prefix("http://")?;
    let auth = rest.split('/').next()?;
    let (h, p) = match auth.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (auth, 80),
    };
    Some(SocketAddr::new(h.parse().ok()?, p))
}

/// The WAN connection service in a router's description, its control URL
/// made absolute against `location`.
pub(crate) fn find_wan_service(xml: &str, location: &str) -> Option<IgdService> {
    let base = xml_value(xml, "URLBase").filter(|b| b.starts_with("http://")).unwrap_or_else(|| {
        let rest = location.strip_prefix("http://").unwrap_or(location);
        format!("http://{}", rest.split('/').next().unwrap_or(rest))
    });
    let base = base.trim_end_matches('/').to_string();
    // WANIPConnection first (most routers), WANPPPConnection for PPPoE ones.
    for kind in ["WANIPConnection", "WANPPPConnection"] {
        for block in xml.split("<service>").skip(1) {
            let block = block.split("</service>").next().unwrap_or(block);
            let Some(st) = xml_value(block, "serviceType") else { continue };
            if !st.contains(&format!(":{kind}:")) {
                continue;
            }
            let Some(ctl) = xml_value(block, "controlURL") else { continue };
            let control_url = if ctl.starts_with("http://") {
                ctl
            } else if ctl.starts_with('/') {
                format!("{base}{ctl}")
            } else {
                format!("{base}/{ctl}")
            };
            return Some(IgdService { service_type: st, control_url });
        }
    }
    None
}

/// The text of the first `<tag>` (any namespace prefix).
pub(crate) fn xml_value(xml: &str, tag: &str) -> Option<String> {
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let end = rest.find('>')?;
        let name = &rest[..end];
        let head = name.split_whitespace().next().unwrap_or(name).trim_end_matches('/');
        let local = head.rsplit(':').next().unwrap_or(head);
        if !name.starts_with('/') && local == tag {
            if name.ends_with('/') {
                return Some(String::new());
            }
            let body = &rest[end + 1..];
            let close = body.find("</")?;
            return Some(unescape(body[..close].trim()));
        }
    }
    None
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[derive(Debug)]
enum SoapError {
    Net(String),
    /// UPnP errorCode and errorDescription.
    Upnp(String, String),
}

impl fmt::Display for SoapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SoapError::Net(m) => f.write_str(m),
            SoapError::Upnp(c, d) => write!(f, "UPnP error {c} {d}"),
        }
    }
}

async fn soap(control_url: &str, service: &str, action: &str, args: &str) -> Result<String, SoapError> {
    let client = http().ok_or_else(|| SoapError::Net("no HTTP client".into()))?;
    let body = format!(
        "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{args}\
         </u:{action}></s:Body></s:Envelope>"
    );
    let resp = client
        .post(control_url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{service}#{action}\""))
        .body(body)
        .send()
        .await
        .map_err(|e| SoapError::Net(e.to_string()))?;
    let ok = resp.status().is_success();
    let text = resp.text().await.map_err(|e| SoapError::Net(e.to_string()))?;
    if ok {
        Ok(text)
    } else {
        Err(SoapError::Upnp(
            xml_value(&text, "errorCode").unwrap_or_else(|| "?".into()),
            xml_value(&text, "errorDescription").unwrap_or_default(),
        ))
    }
}

// ---------------------------------------------------------------- NAT-PMP

enum NatPmpError {
    NoAnswer,
    Code(u16),
}

/// Asks `gateway` to map TCP `port` for `lifetime` seconds (0 removes it).
/// Ok: the outside port the router gave.
async fn natpmp_map(gateway: Ipv4Addr, port: u16, lifetime: u32) -> Result<u16, NatPmpError> {
    let mut req = [0u8; 12];
    req[1] = 2; // map TCP
    req[4..6].copy_from_slice(&port.to_be_bytes());
    req[6..8].copy_from_slice(&if lifetime == 0 { 0 } else { port }.to_be_bytes());
    req[8..12].copy_from_slice(&lifetime.to_be_bytes());
    let resp = natpmp_ask(gateway, &req, 16).await.ok_or(NatPmpError::NoAnswer)?;
    parse_natpmp_map(&resp)
}

#[cfg(test)]
pub(crate) fn parse_natpmp_map_answer(resp: &[u8]) -> Result<u16, u16> {
    match parse_natpmp_map(resp) {
        Ok(p) => Ok(p),
        Err(NatPmpError::Code(c)) => Err(c),
        Err(NatPmpError::NoAnswer) => Err(u16::MAX),
    }
}

fn parse_natpmp_map(resp: &[u8]) -> Result<u16, NatPmpError> {
    if resp.len() < 16 || resp[0] != 0 || resp[1] != 130 {
        return Err(NatPmpError::NoAnswer);
    }
    let code = u16::from_be_bytes([resp[2], resp[3]]);
    if code != 0 {
        return Err(NatPmpError::Code(code));
    }
    Ok(u16::from_be_bytes([resp[10], resp[11]]))
}

async fn natpmp_external_ip(gateway: Ipv4Addr) -> Option<Ipv4Addr> {
    let resp = natpmp_ask(gateway, &[0, 0], 12).await?;
    (resp.len() >= 12 && resp[1] == 128 && resp[2..4] == [0, 0]).then(|| Ipv4Addr::new(resp[8], resp[9], resp[10], resp[11]))
}

async fn natpmp_ask(gateway: Ipv4Addr, req: &[u8], want: usize) -> Option<Vec<u8>> {
    let sock = UdpSocket::bind("0.0.0.0:0").await.ok()?;
    sock.connect(SocketAddrV4::new(gateway, NATPMP_PORT)).await.ok()?;
    let mut wait = NATPMP_FIRST_WAIT;
    let mut buf = [0u8; 64];
    for _ in 0..NATPMP_TRIES {
        sock.send(req).await.ok()?;
        if let Ok(Ok(n)) = tokio::time::timeout(wait, sock.recv(&mut buf)).await {
            if n >= want {
                return Some(buf[..n].to_vec());
            }
        }
        wait *= 2;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0"><device><deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType>
<serviceList><service><serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType><controlURL>/ctl/L3F</controlURL></service></serviceList>
<deviceList><device><deviceList><device><serviceList>
<service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><serviceId>urn:upnp-org:serviceId:WANIPConn1</serviceId><controlURL>/ctl/IPConn</controlURL></service>
</serviceList></device></deviceList></device></deviceList></device></root>"#;

    #[test]
    fn finds_the_wan_service_and_makes_its_url_absolute() {
        let s = find_wan_service(DESC, "http://192.168.1.1:5000/rootDesc.xml").unwrap();
        assert_eq!(s.service_type, "urn:schemas-upnp-org:service:WANIPConnection:1");
        assert_eq!(s.control_url, "http://192.168.1.1:5000/ctl/IPConn");
        let with_base = DESC.replace("<device>", "<URLBase>http://10.0.0.1:80/</URLBase><device>");
        assert_eq!(find_wan_service(&with_base, "http://x:1/d.xml").unwrap().control_url, "http://10.0.0.1:80/ctl/IPConn");
    }

    #[test]
    fn ppp_routers_too() {
        let ppp = DESC.replace("WANIPConnection", "WANPPPConnection");
        assert!(find_wan_service(&ppp, "http://192.168.0.1/d.xml").unwrap().service_type.contains("WANPPPConnection"));
        assert!(find_wan_service("<root/>", "http://192.168.0.1/d.xml").is_none());
    }

    #[test]
    fn reads_soap_answers_and_errors() {
        let ok = r#"<s:Envelope><s:Body><u:GetExternalIPAddressResponse xmlns:u="x"><NewExternalIPAddress>203.0.113.7</NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>"#;
        assert_eq!(xml_value(ok, "NewExternalIPAddress").as_deref(), Some("203.0.113.7"));
        let err = r#"<s:Fault><detail><UPnPError xmlns="urn:schemas-upnp-org:control-1-0"><errorCode>718</errorCode><errorDescription>ConflictInMappingEntry</errorDescription></UPnPError></detail></s:Fault>"#;
        assert_eq!(xml_value(err, "errorCode").as_deref(), Some("718"));
        assert_eq!(xml_value(err, "errorDescription").as_deref(), Some("ConflictInMappingEntry"));
    }

    #[test]
    fn ssdp_location_header() {
        let a = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nLocation: http://192.168.1.1:1900/igd.xml\r\nST: x\r\n\r\n";
        assert_eq!(ssdp_location(a).as_deref(), Some("http://192.168.1.1:1900/igd.xml"));
        assert_eq!(ssdp_location("HTTP/1.1 200 OK\r\n\r\n"), None);
    }

    #[test]
    fn natpmp_answer() {
        let mut ok = [0u8; 16];
        ok[1] = 130;
        ok[10..12].copy_from_slice(&50300u16.to_be_bytes());
        assert_eq!(parse_natpmp_map_answer(&ok), Ok(50300));
        let mut refused = ok;
        refused[3] = 2; // not authorized
        assert_eq!(parse_natpmp_map_answer(&refused), Err(2));
    }

    #[test]
    fn private_addresses_include_cgnat() {
        assert!(is_private_v4(Ipv4Addr::new(192, 168, 1, 5)));
        assert!(is_private_v4(Ipv4Addr::new(100, 72, 0, 1)));
        assert!(!is_private_v4(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_private_v4(Ipv4Addr::new(203, 0, 113, 7)));
        assert_eq!(usual_gateway(Ipv4Addr::new(192, 168, 31, 77)), Ipv4Addr::new(192, 168, 31, 1));
    }

    #[test]
    fn status_text() {
        let s = PortMapState::Mapped { via: "UPnP", external_ip: Some("203.0.113.7".into()), behind_another_nat: false };
        assert_eq!(s.to_string(), "port open on the router (UPnP, public address 203.0.113.7)");
        assert!(s.is_mapped());
    }
}
