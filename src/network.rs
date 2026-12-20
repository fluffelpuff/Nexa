//! Instance-local network policy. Trusted hosts implement the protocols and must
//! enforce the effective policy at the actual transport, including DNS and redirects.
use crate::{network_contract::NetOp, Result, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkMode {
    Full,
    Restricted,
    Disabled,
}
impl NetworkMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "full" => Ok(Self::Full),
            "restricted" => Ok(Self::Restricted),
            "disabled" => Ok(Self::Disabled),
            _ => Err("invalid network mode".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Restricted => "restricted",
            Self::Disabled => "disabled",
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
enum Host {
    Ip(IpAddr),
    Domain(String),
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct Endpoint {
    scheme: String,
    host: Host,
    port: u16,
}
#[derive(Clone, Debug, Eq, PartialEq)]
enum HostRule {
    Exact(Host),
    Wildcard(String),
    Cidr(IpAddr, u8),
}
#[derive(Clone, Debug, Eq, PartialEq)]
struct Rule {
    scheme: String,
    host: HostRule,
    first: u16,
    last: u16,
}
fn domain(s: &str) -> Result<String> {
    if s.is_empty() || s.len() > 253 || s.ends_with('.') || !s.is_ascii() {
        return Err("invalid network hostname".into());
    }
    for label in s.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        {
            return Err("invalid network hostname".into());
        }
    }
    // Reject noncanonical numeric hosts (WHATWG accepts alternate IPv4 forms).
    let last = s.rsplit('.').next().unwrap_or(s);
    if last.bytes().all(|c| c.is_ascii_digit()) || last.to_ascii_lowercase().starts_with("0x") {
        return Err("ambiguous numeric hostname".into());
    }
    Ok(s.to_ascii_lowercase())
}
fn host(s: &str) -> Result<Host> {
    if let Ok(ip) = s.parse::<IpAddr>() {
        return Ok(Host::Ip(ip));
    }
    Ok(Host::Domain(domain(s)?))
}
fn scheme(s: &str) -> bool {
    matches!(
        s,
        "http" | "https" | "ws" | "wss" | "tcp" | "udp" | "tls" | "ssh" | "webrtc" | "dns"
    )
}
fn port(s: &str) -> Result<u16> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err("invalid network port".into());
    }
    let p = s.parse::<u16>().map_err(|_| "invalid network port")?;
    if p == 0 {
        return Err("invalid network port".into());
    }
    Ok(p)
}
fn authority(s: &str) -> Result<(&str, Option<&str>)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (addr, suffix) = rest.split_once(']').ok_or("invalid IPv6 authority")?;
        if !addr.contains(':') {
            return Err("invalid IPv6 authority".into());
        }
        if suffix.is_empty() {
            return Ok((addr, None));
        }
        Ok((
            addr,
            Some(suffix.strip_prefix(':').ok_or("invalid authority")?),
        ))
    } else {
        if s.contains('[') || s.contains(']') {
            return Err("invalid authority".into());
        }
        if let Some((name, p)) = s.rsplit_once(':') {
            if name.contains(':') {
                return Err("IPv6 must use brackets".into());
            }
            Ok((name, Some(p)))
        } else {
            Ok((s, None))
        }
    }
}
fn clean(s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > crate::limits::MAX_PATH
        || s.bytes().any(|b| b <= 32 || b >= 127 || b == b'\\')
    {
        return Err("invalid network target".into());
    }
    Ok(())
}
fn url_endpoint(url: &str, websocket: bool) -> Result<Endpoint> {
    clean(url)?;
    let (scheme, rest) = url.split_once("://").ok_or("absolute HTTP URL required")?;
    let default = match (websocket, scheme) {
        (false, "http") | (true, "ws") => 80,
        (false, "https") | (true, "wss") => 443,
        _ => {
            return Err((if websocket {
                "WS or WSS required"
            } else {
                "HTTP or HTTPS required"
            })
            .into())
        }
    };
    let a = rest
        .split(['/', '?', '#'])
        .next()
        .ok_or("missing URL authority")?;
    if a.contains('@') || a.contains('%') || url.contains('#') {
        return Err("credentials, escaped authority and fragments are forbidden".into());
    }
    let (name, p) = authority(a)?;
    Ok(Endpoint {
        scheme: scheme.into(),
        host: host(name)?,
        port: p.map(port).transpose()?.unwrap_or(default),
    })
}
fn text(v: &Value) -> Result<&str> {
    match v {
        Value::String(s) => Ok(s),
        _ => Err("expected network text".into()),
    }
}
fn endpoint(op: NetOp, args: &[Value]) -> Result<Endpoint> {
    crate::contracts::check_args(&op.signature().args, args)?;
    match op {
        NetOp::FetchRequest => {
            let method = text(&args[0])?;
            if !matches!(
                method,
                "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
            ) {
                return Err("unsupported HTTP method".into());
            }
            url_endpoint(text(&args[1])?, false)
        }
        NetOp::FetchGetText => url_endpoint(text(&args[0])?, false),
        NetOp::WebSocketConnect => url_endpoint(text(&args[0])?, true),
        NetOp::DnsResolve => Ok(Endpoint {
            scheme: "dns".into(),
            host: host(text(&args[0])?)?,
            port: 53,
        }),
        NetOp::TcpConnect | NetOp::UdpConnect | NetOp::TlsConnect | NetOp::SshConnect => {
            let label = if op.is_webrtc() {
                "WebRTC"
            } else if op.is_ssh() {
                "SSH"
            } else if op.is_websocket() {
                "WebSocket"
            } else if op.is_tls() {
                "TLS"
            } else if op.is_udp() {
                "UDP"
            } else {
                "TCP"
            };
            let Value::Int(p) = &args[1] else {
                return Err(format!("expected {label} port"));
            };
            let p = u16::try_from(*p).map_err(|_| format!("invalid {label} port"))?;
            if p == 0 {
                return Err(format!("invalid {label} port"));
            }
            Ok(Endpoint {
                scheme: op.feature().into(),
                host: host(text(&args[0])?)?,
                port: p,
            })
        }
        _ => Err("network operation requires a live connection".into()),
    }
}
impl Rule {
    fn parse(s: &str) -> Result<Self> {
        clean(s)?;
        let (scheme_name, rest) = s.split_once("://").ok_or("expected protocol://host:port")?;
        if !scheme(scheme_name) {
            return Err("unsupported network protocol".into());
        }
        let (name, p) = authority(rest)?;
        let p = p.ok_or("network permission requires port")?;
        let (first, last) = if let Some((a, b)) = p.split_once('-') {
            (port(a)?, port(b)?)
        } else {
            let n = port(p)?;
            (n, n)
        };
        if first > last {
            return Err("invalid network port range".into());
        }
        let host = if let Some(name) = name.strip_prefix("*.") {
            HostRule::Wildcard(domain(name)?)
        } else if let Some((ip, prefix)) = name.split_once('/') {
            let ip = ip.parse::<IpAddr>().map_err(|_| "invalid CIDR address")?;
            let bits = prefix.parse::<u8>().map_err(|_| "invalid CIDR prefix")?;
            if bits > (if ip.is_ipv4() { 32 } else { 128 }) {
                return Err("invalid CIDR prefix".into());
            }
            HostRule::Cidr(ip, bits)
        } else {
            HostRule::Exact(host(name)?)
        };
        Ok(Self {
            scheme: scheme_name.into(),
            host,
            first,
            last,
        })
    }
    fn matches(&self, ep: &Endpoint) -> bool {
        if self.scheme != ep.scheme || ep.port < self.first || ep.port > self.last {
            return false;
        }
        match (&self.host, &ep.host) {
            (HostRule::Exact(a), b) => a == b,
            (HostRule::Wildcard(suffix), Host::Domain(s)) => s
                .strip_suffix(suffix)
                .is_some_and(|p| p.len() > 1 && p.ends_with('.')),
            (HostRule::Cidr(IpAddr::V4(a), n), Host::Ip(IpAddr::V4(b))) => {
                *n == 0 || (u32::from(*a) >> (32 - *n)) == (u32::from(*b) >> (32 - *n))
            }
            (HostRule::Cidr(IpAddr::V6(a), n), Host::Ip(IpAddr::V6(b))) => {
                *n == 0 || (u128::from(*a) >> (128 - *n)) == (u128::from(*b) >> (128 - *n))
            }
            _ => false,
        }
    }
}
fn connection_protocol(endpoint: &Endpoint) -> &str {
    if matches!(endpoint.scheme.as_str(), "ws" | "wss") {
        "websocket"
    } else {
        endpoint.scheme.as_str()
    }
}
/// Only the VM creates these entries. The token is the unique sequence of the connect request.
struct Connection {
    endpoint: Endpoint,
    scope: u64,
    restricted: bool,
    resolved: Option<IpAddr>,
    unverified_peer: bool,
    parent: Option<i64>,
}
/// Provider modes: bit 0 synchronous, bit 1 asynchronous. Missing functions are unavailable.
pub struct Network {
    mode: NetworkMode,
    rules: BTreeMap<String, Rule>,
    providers: BTreeMap<NetOp, u8>,
    epoch: u64,
    connections: BTreeMap<i64, Connection>,
}
impl Default for Network {
    fn default() -> Self {
        Self {
            mode: NetworkMode::Restricted,
            rules: BTreeMap::new(),
            providers: BTreeMap::new(),
            epoch: 0,
            connections: BTreeMap::new(),
        }
    }
}
impl Network {
    pub fn mode(&self) -> NetworkMode {
        self.mode
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    fn invalidate(&mut self) -> Result<()> {
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or("network policy epoch exhausted")?;
        Ok(())
    }
    pub fn set_mode(&mut self, mode: NetworkMode) -> Result<()> {
        if mode != self.mode {
            self.invalidate()?;
            self.mode = mode;
            self.prune_denied();
        }
        Ok(())
    }
    pub fn allow(&mut self, spec: &str) -> Result<()> {
        let rule = Rule::parse(spec)?;
        self.rules.insert(spec.into(), rule);
        Ok(())
    }
    pub fn revoke(&mut self, spec: &str) -> Result<()> {
        if self.rules.contains_key(spec) {
            self.invalidate()?;
            self.rules.remove(spec);
            self.prune_denied();
        }
        Ok(())
    }
    pub fn clear(&mut self) -> Result<()> {
        if !self.rules.is_empty() {
            self.invalidate()?;
            self.rules.clear();
            self.prune_denied();
        }
        Ok(())
    }
    pub fn permissions(&self) -> impl Iterator<Item = &str> {
        self.rules.keys().map(String::as_str)
    }
    /// Trusted provider check for a resolved numeric endpoint. A domain grant
    /// is not a numeric address grant; use the same matcher as guest dispatch.
    pub fn permits_address(&self, scheme: &str, address: IpAddr, port: u16) -> bool {
        let ep = Endpoint {
            scheme: scheme.into(),
            host: Host::Ip(address),
            port,
        };
        self.rules.values().any(|rule| rule.matches(&ep))
    }
    pub fn register(&mut self, op: NetOp, modes: u8) -> Result<()> {
        if modes > 3 {
            return Err("invalid network provider modes".into());
        }
        self.invalidate()?;
        if op.is_connection() {
            self.invalidate_protocol(op.feature());
        }
        if modes == 0 {
            self.providers.remove(&op);
        } else {
            self.providers.insert(op, modes);
        }
        Ok(())
    }
    pub fn invalidate_pending(&mut self) -> Result<()> {
        self.invalidate()
    }
    pub(crate) fn invalidate_connections(&mut self) {
        self.connections.clear();
    }
    pub(crate) fn invalidate_protocol(&mut self, protocol: &str) {
        self.connections
            .retain(|_, c| connection_protocol(&c.endpoint) != protocol);
    }
    pub(crate) fn connection_protocol(&self, token: i64) -> Option<&str> {
        self.connections
            .get(&token)
            .map(|c| connection_protocol(&c.endpoint))
    }
    fn prune_denied(&mut self) {
        let mode = self.mode;
        let rules = &self.rules;
        self.connections.retain(|_, c| {
            mode != NetworkMode::Disabled
                && (!(c.restricted || mode == NetworkMode::Restricted)
                    || Self::connection_permitted(rules, c))
        });
        self.prune_ssh_children();
    }
    fn connection_permitted(rules: &BTreeMap<String, Rule>, connection: &Connection) -> bool {
        !connection.unverified_peer
            && rules.values().any(|r| r.matches(&connection.endpoint))
            && connection.resolved.is_none_or(|ip| {
                let endpoint = Endpoint {
                    scheme: connection.endpoint.scheme.clone(),
                    host: Host::Ip(ip),
                    port: connection.endpoint.port,
                };
                rules.values().any(|r| r.matches(&endpoint))
            })
    }
    pub(crate) fn restrict_connections(&mut self) {
        for c in self.connections.values_mut() {
            c.restricted = true;
        }
        self.prune_denied();
    }
    pub(crate) fn confirm_connection(&mut self, token: i64, peer: &str) -> Result<()> {
        let label = if self.connection_protocol(token) == Some("webrtc") {
            "WebRTC"
        } else if self.connection_protocol(token) == Some("ssh") {
            "SSH"
        } else if self.connection_protocol(token) == Some("websocket") {
            "WebSocket"
        } else if self.connection_protocol(token) == Some("tls") {
            "TLS"
        } else if self.connection_protocol(token) == Some("udp") {
            "UDP"
        } else {
            "TCP"
        };
        if peer.is_empty()
            && matches!(
                self.connection_protocol(token),
                Some("websocket" | "webrtc")
            )
        {
            let c = self
                .connections
                .get_mut(&token)
                .ok_or(format!("closed {label} connection"))?;
            if c.restricted || self.mode == NetworkMode::Restricted || c.resolved.is_some() {
                return Err(format!("unverified {label} peer not permitted"));
            }
            c.unverified_peer = true;
            return Ok(());
        }
        if self.connection_protocol(token) == Some("webrtc") {
            return Err("WebRTC requires an empty endpoint marker".into());
        }
        let address: IpAddr = peer
            .parse()
            .map_err(|_| format!("{label} provider did not return a numeric peer address"))?;
        let c = self
            .connections
            .get_mut(&token)
            .ok_or_else(|| format!("closed or revoked {label} connection"))?;
        if matches!(&c.endpoint.host, Host::Ip(ip) if *ip != address) {
            return Err(format!(
                "{label} peer differs from requested numeric address"
            ));
        }
        let restricted = c.restricted || self.mode == NetworkMode::Restricted;
        if restricted {
            let endpoint = Endpoint {
                scheme: c.endpoint.scheme.clone(),
                host: Host::Ip(address),
                port: c.endpoint.port,
            };
            if !self.rules.values().any(|r| r.matches(&endpoint)) {
                return Err(format!("resolved {label} destination not permitted"));
            }
        }
        if c.resolved.is_some_and(|old| old != address) {
            return Err(format!("{label} peer identity changed"));
        }
        c.resolved = Some(address);
        Ok(())
    }
    pub(crate) fn connection_memory(&self) -> usize {
        self.connections.values().fold(0usize, |n, c| {
            n.saturating_add(
                256 + match &c.endpoint.host {
                    Host::Ip(_) => 0,
                    Host::Domain(s) => s.len(),
                },
            )
        })
    }
    pub(crate) fn parent_token(&self, token: i64) -> Option<i64> {
        self.connections.get(&token)?.parent
    }
    fn prune_ssh_children(&mut self) {
        if !self.connections.values().any(|c| c.parent.is_some()) {
            return;
        }
        let parents: BTreeSet<_> = self
            .connections
            .iter()
            .filter(|(_, c)| c.parent.is_none())
            .map(|(token, _)| *token)
            .collect();
        self.connections
            .retain(|_, c| c.parent.is_none_or(|p| parents.contains(&p)));
    }
    pub(crate) fn retain_connections(&mut self, live: &BTreeSet<i64>) {
        self.connections.retain(|token, _| live.contains(token));
        self.prune_ssh_children();
    }
    pub(crate) fn connection_scope(&self, token: i64) -> Option<u64> {
        self.connections.get(&token).map(|c| c.scope)
    }
    pub(crate) fn connection_restricted(&self, token: i64) -> Option<bool> {
        self.connections
            .get(&token)
            .map(|c| c.restricted || self.mode == NetworkMode::Restricted)
    }
    pub(crate) fn close_connection(&mut self, token: i64) {
        self.connections.remove(&token);
        self.connections.retain(|_, c| c.parent != Some(token));
    }
    /// Resolve a checked guest reference to its provider token before serialization.
    /// The caller verifies the reference arena identity and current V-Stack.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_connection(
        &mut self,
        op: NetOp,
        mut args: Vec<Value>,
        token: i64,
        scope: u64,
        awaited: bool,
        restricted: bool,
        parent: Option<i64>,
    ) -> Result<Vec<Value>> {
        let label = if op.is_webrtc() {
            "WebRTC"
        } else if op.is_ssh() {
            "SSH"
        } else if op.is_websocket() {
            "WebSocket"
        } else if op.is_tls() {
            "TLS"
        } else if op.is_udp() {
            "UDP"
        } else {
            "TCP"
        };
        if !op.is_connection() || !self.supports_mode(op, awaited) {
            return Err(format!("{label} provider unavailable for call mode"));
        }
        crate::contracts::check_args(&op.signature().args, &args)?;
        let mut restricted = restricted || self.mode == NetworkMode::Restricted;
        if op.is_webrtc() && restricted {
            return Err("restricted WebRTC requires verifiable ICE destinations".into());
        }
        if op == NetOp::WebRtcCreatePeer {
            if self.connections.contains_key(&token) {
                return Err("WebRTC duplicate identity".into());
            }
            // No single network endpoint exists before ICE negotiation. This internal
            // marker is never a grant; WebRTC is allowed only in full mode.
            let endpoint = Endpoint {
                scheme: "webrtc".into(),
                host: Host::Domain("unverified".into()),
                port: 0,
            };
            self.connections.insert(
                token,
                Connection {
                    endpoint,
                    scope,
                    restricted: false,
                    resolved: None,
                    unverified_peer: false,
                    parent: None,
                },
            );
        } else if op == NetOp::WebRtcOpenDataChannel {
            if text(&args[1])?.len() > crate::limits::FORMAT_COUNT {
                return Err("WebRTC label limit".into());
            }
            let parent = parent.ok_or("missing WebRTC peer")?;
            let c = self.connections.get(&parent).ok_or("closed WebRTC peer")?;
            if c.scope != scope
                || c.parent.is_some()
                || connection_protocol(&c.endpoint) != "webrtc"
                || !c.unverified_peer
                || c.restricted
            {
                return Err("invalid WebRTC peer context".into());
            }
            if self.connections.contains_key(&token) {
                return Err("WebRTC duplicate identity".into());
            }
            let child = Connection {
                endpoint: c.endpoint.clone(),
                scope,
                restricted: false,
                resolved: None,
                unverified_peer: false,
                parent: Some(parent),
            };
            self.connections.insert(token, child);
            args[0] = Value::Int(parent);
        } else if op == NetOp::SshOpenChannel {
            let command = text(&args[1])?;
            if command.is_empty() || command.contains('\0') {
                return Err("invalid SSH command".into());
            }
            let parent = parent.ok_or("missing SSH session")?;
            let c = self.connections.get(&parent).ok_or("closed SSH session")?;
            if c.scope != scope
                || c.parent.is_some()
                || connection_protocol(&c.endpoint) != "ssh"
                || c.resolved.is_none()
            {
                return Err("invalid SSH session context".into());
            }
            restricted |= c.restricted;
            if restricted && !Self::connection_permitted(&self.rules, c) {
                return Err("network target not permitted".into());
            }
            if self.connections.contains_key(&token) {
                return Err("SSH duplicate identity".into());
            }
            let child = Connection {
                endpoint: c.endpoint.clone(),
                scope,
                restricted,
                resolved: c.resolved,
                unverified_peer: false,
                parent: Some(parent),
            };
            self.connections.insert(token, child);
            args[0] = Value::Int(parent);
        } else if op.is_connect() {
            let ep = endpoint(op, &args)?;
            if op == NetOp::SshConnect {
                let user = text(&args[2])?;
                let password = text(&args[3])?;
                if user.is_empty() || user.contains('\0') || password.contains('\0') {
                    return Err("invalid SSH authentication parameters".into());
                }
                let fingerprint = text(&args[4])?;
                if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err("SSH SHA-256 host key fingerprint required (64 hex digits)".into());
                }
            }
            if restricted && !self.rules.values().any(|r| r.matches(&ep)) {
                return Err("network target not permitted".into());
            }
            if self.connections.contains_key(&token) {
                return Err((if op.is_ssh() {
                    "SSH duplicate identity"
                } else if op.is_websocket() {
                    "WebSocket duplicate identity"
                } else if op.is_tls() {
                    "TLS duplicate identity"
                } else if op.is_udp() {
                    "UDP socket duplicate identity"
                } else {
                    "TCP duplicate identity"
                })
                .into());
            }
            self.connections.insert(
                token,
                Connection {
                    endpoint: ep,
                    scope,
                    restricted,
                    resolved: None,
                    unverified_peer: false,
                    parent: None,
                },
            );
        } else {
            let c = self
                .connections
                .get(&token)
                .ok_or(format!("closed or revoked {label} connection"))?;
            if connection_protocol(&c.endpoint) != op.feature() {
                return Err("network connection protocol mismatch".into());
            }
            if op.is_ssh() && (c.parent.is_some() != (op != NetOp::SshClose)) {
                return Err("SSH reference kind mismatch".into());
            }
            if op.is_webrtc()
                && (c.parent.is_some()
                    != matches!(
                        op,
                        NetOp::WebRtcSend | NetOp::WebRtcReceive | NetOp::WebRtcCloseChannel
                    ))
            {
                return Err("WebRTC reference kind mismatch".into());
            }
            if c.scope != scope {
                return Err(format!(
                    "{label} connection belongs to another execution context"
                ));
            }
            restricted |= c.restricted;
            if c.resolved.is_none() && !c.unverified_peer {
                return Err(format!("{label} connection not established"));
            }
            if restricted && !Self::connection_permitted(&self.rules, c) {
                return Err("network target not permitted".into());
            }
            match op {
                NetOp::TcpReceive
                | NetOp::UdpReceive
                | NetOp::TlsReceive
                | NetOp::WebSocketReceive
                | NetOp::SshReceive
                | NetOp::SshReceiveError
                | NetOp::WebRtcReceive
                    if !matches!(&args[1], Value::Int(n) if (1..=crate::limits::FORMAT_COUNT as i64).contains(n)) =>
                {
                    return Err((if op.is_webrtc() {
                        "invalid WebRTC receive length"
                    } else if op.is_ssh() {
                        "invalid SSH receive length"
                    } else if op.is_websocket() {
                        "invalid WebSocket receive length"
                    } else if op.is_tls() {
                        "invalid TLS receive length"
                    } else if op.is_udp() {
                        "invalid UDP receive length"
                    } else {
                        "invalid TCP receive length"
                    })
                    .into())
                }
                NetOp::WebRtcSetAnswer if !matches!(&args[1], Value::String(s) if !s.is_empty() && s.len() <= crate::limits::FORMAT_COUNT) => {
                    return Err("invalid WebRTC answer length".into())
                }
                NetOp::WebRtcSend | NetOp::SshSend if !matches!(&args[1], Value::Sequence(_, bytes) if bytes.len() <= crate::limits::FORMAT_COUNT) => {
                    return Err((if op.is_webrtc() {
                        "WebRTC send limit"
                    } else {
                        "SSH send limit"
                    })
                    .into())
                }
                NetOp::TcpShutdown if !matches!(&args[1], Value::String(s) if matches!(s.as_ref(), "read" | "write" | "both")) => {
                    return Err("invalid TCP shutdown direction".into())
                }
                _ => {}
            }
            args.remove(0);
        }
        let mut wire = vec![
            Value::Bool(restricted),
            Value::Bool(awaited),
            Value::Int(token),
        ];
        wire.extend(args);
        Ok(wire)
    }
    pub fn supports_mode(&self, op: NetOp, awaited: bool) -> bool {
        self.supports(op)
            && (self.providers.get(&op).copied().unwrap_or(0) & (if awaited { 2 } else { 1 })) != 0
    }
    pub fn supports(&self, op: NetOp) -> bool {
        op.build_enabled()
            && (!op.is_webrtc() || self.mode == NetworkMode::Full)
            && self.mode != NetworkMode::Disabled
            && self.providers.contains_key(&op)
    }
    pub fn prepare(
        &self,
        op: NetOp,
        args: Vec<Value>,
        awaited: bool,
        restricted: bool,
    ) -> Result<Vec<Value>> {
        if !self.supports_mode(op, awaited) {
            return Err("network provider unavailable for call mode".into());
        }
        if op.is_connection() {
            return Err((if op.is_ssh() {
                "SSH operation requires VM connection dispatch"
            } else if op.is_websocket() {
                "WebSocket operation requires VM connection dispatch"
            } else if op.is_tls() {
                "TLS operation requires VM connection dispatch"
            } else if op.is_udp() {
                "UDP operation requires VM connection dispatch"
            } else {
                "TCP operation requires VM connection dispatch"
            })
            .into());
        }
        let ep = endpoint(op, &args)?;
        let restricted = restricted || self.mode == NetworkMode::Restricted;
        if restricted && !self.rules.values().any(|r| r.matches(&ep)) {
            return Err("network target not permitted".into());
        }
        // Prepend trusted routing metadata. Providers never receive this flag from guest code.
        let mut wire = vec![Value::Bool(restricted), Value::Bool(awaited)];
        wire.extend(args);
        Ok(wire)
    }
    pub fn validate_response(op: NetOp, value: &Value) -> Result<()> {
        if op.wire_result().as_ref() != Some(&value.ty()) {
            return Err("network response type mismatch".into());
        }
        if op == NetOp::FetchRequest {
            let Value::Tuple(_, fields) = value else {
                return Err("invalid HTTP reply".into());
            };
            if !matches!(fields.first(), Some(Value::Int(status)) if (100..=599).contains(status)) {
                return Err("invalid HTTP status".into());
            }
        }
        if op == NetOp::WebRtcCreateOffer
            && !matches!(value, Value::String(s) if !s.is_empty() && s.len() <= crate::limits::FORMAT_COUNT)
        {
            return Err("invalid WebRTC offer length".into());
        }
        if op == NetOp::WebRtcSetAnswer && value != &Value::Bool(true) {
            return Err("WebRTC answer failed".into());
        }
        if op == NetOp::SshExitStatus
            && !matches!(value, Value::Int(n) if (0..=i64::from(u32::MAX)).contains(n))
        {
            return Err("invalid SSH exit status".into());
        }
        if op == NetOp::SshSendEof && value != &Value::Bool(true) {
            return Err("SSH EOF failed".into());
        }
        if op == NetOp::WebSocketReceive {
            let Value::Tuple(_, fields) = value else {
                return Err("invalid WebSocket message".into());
            };
            if let [Value::Bool(true), Value::Sequence(_, bytes)] = fields.as_ref() {
                let bytes = bytes
                    .iter()
                    .map(|b| match b {
                        Value::Byte(n) => Ok(*n),
                        _ => Err("invalid WebSocket byte"),
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                std::str::from_utf8(&bytes).map_err(|_| "invalid WebSocket UTF-8")?;
            }
        }
        if op == NetOp::DnsResolve {
            let Value::Sequence(_, ips) = value else {
                return Err("invalid DNS reply".into());
            };
            let mut seen = BTreeSet::new();
            for v in ips.iter() {
                let ip = text(v)?
                    .parse::<IpAddr>()
                    .map_err(|_| "invalid DNS address")?;
                if !seen.insert(ip) {
                    return Err("duplicate DNS address".into());
                }
            }
        }
        Ok(())
    }
}
