// Native SSH client transport. No protocol parsing or OS access in the VM core.
use super::*;
use nexa::{network::Network, Type};
use ssh2::{Channel, HashType, Session};
use std::{collections::BTreeMap, io::{Read, Write}, net::{Shutdown, TcpStream}, sync::{Arc, Mutex}};

struct Connection { socket: TcpStream, session: Session, gate: Mutex<()> }
impl Drop for Connection { fn drop(&mut self) { let _ = self.socket.shutdown(Shutdown::Both); } }
struct ChannelEntry { parent: i64, connection: Arc<Connection>, channel: Mutex<Channel> }
#[derive(Default)]
struct Entries { pending: BTreeMap<i64, TcpStream>, connections: BTreeMap<i64, Arc<Connection>>, channels: BTreeMap<i64, Arc<ChannelEntry>> }
#[derive(Clone, Default)]
pub(super) struct Sockets(Arc<Mutex<Entries>>);
fn error(e: impl std::fmt::Display) -> String { format!("SSH transport: {e}") }
fn policy(permissions: &[String]) -> Result<Network> {
    let mut policy = Network::default(); for grant in permissions { policy.allow(grant)?; } Ok(policy)
}
fn permitted_socket(socket: &TcpStream, policy: &Network) -> bool {
    socket.peer_addr().is_ok_and(|a| policy.permits_address("ssh", a.ip(), a.port()))
}
fn permitted(connection: &Connection, policy: &Network) -> bool { permitted_socket(&connection.socket, policy) }
struct PendingConnect<'a> { sockets: &'a Sockets, token: i64 }
impl Drop for PendingConnect<'_> {
    fn drop(&mut self) {
        if let Some(socket) = self.sockets.0.lock().unwrap_or_else(|e| e.into_inner()).pending.remove(&self.token) {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}
fn peer_reply(op: NetOp, token: i64, connection: &Connection) -> Result<Value> {
    Value::make(op.wire_result().ok_or("missing SSH reply type")?, vec![Value::Int(token), Value::text(&connection.socket.peer_addr().map_err(error)?.ip().to_string())?])
}
fn fingerprint_matches(expected: &str, hash: Option<&[u8]>) -> bool {
    expected.len() == 64 && expected.bytes().all(|b| b.is_ascii_hexdigit()) && hash.is_some_and(|hash| {
        hash.len() == 32 && hash.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join("").eq_ignore_ascii_case(expected)
    })
}
impl Sockets {
    pub(super) fn prune(&self, vm: &Vm) {
        let live: BTreeMap<_,_> = vm.live_ssh_connections().into_iter().collect();
        let policy = policy(&vm.list_network_permissions());
        let removed = {
            let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
            entries.pending.retain(|token, socket| {
                let keep = live.get(token).is_some_and(|restricted| !*restricted || policy.as_ref().is_ok_and(|p| permitted_socket(socket, p)));
                if !keep { let _ = socket.shutdown(Shutdown::Both); } keep
            });
            entries.connections.retain(|token, connection| {
                let keep = live.get(token).is_some_and(|restricted| !*restricted || policy.as_ref().is_ok_and(|p| permitted(connection, p)));
                if !keep { let _ = connection.socket.shutdown(Shutdown::Both); } keep
            });
            let dead: Vec<_> = entries.channels.iter().filter(|(token, channel)| !entries.connections.contains_key(&channel.parent) || !live.get(token).is_some_and(|restricted| !*restricted || policy.as_ref().is_ok_and(|p| permitted(&channel.connection, p)))).map(|(token, _)| *token).collect();
            dead.into_iter().filter_map(|token| entries.channels.remove(&token)).collect::<Vec<_>>()
        };
        // Channel destruction may enter the library's session lock. Do not hold
        // the provider registry lock or block the VM scheduler during that cleanup.
        if !removed.is_empty() { let _ = thread::Builder::new().name("nexa-ssh-release".into()).spawn(move || drop(removed)); }
    }
    pub(super) fn close_all(&self) {
        let old = { let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
            for socket in entries.pending.values() { let _ = socket.shutdown(Shutdown::Both); }
            for connection in entries.connections.values() { let _ = connection.socket.shutdown(Shutdown::Both); }
            std::mem::take(&mut *entries)
        };
        drop(old);
    }
    #[allow(clippy::too_many_arguments)]
    async fn connect(&self, token: i64, host: &str, port: u16, user: &str, password: &str, fingerprint: &str, restricted: bool, permissions: &[String]) -> Result<Value> {
        if port == 0 || user.is_empty() || user.contains('\0') || password.contains('\0') || (fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit())) { return Err("invalid SSH connection parameters".into()); }
        let policy = policy(permissions)?;
        let socket = tokio::time::timeout(TIMEOUT, async {
            let addresses = tokio::net::lookup_host((host, port)).await.map_err(error)?;
            for address in addresses {
                if restricted && !policy.permits_address("ssh", address.ip(), address.port()) { continue; }
                if let Ok(socket) = tokio::net::TcpStream::connect(address).await { return Ok(socket); }
            }
            Err::<tokio::net::TcpStream, String>("SSH destination not permitted or connection failed".into())
        }).await.map_err(|_| "SSH connection timed out")??;
        let socket = socket.into_std().map_err(error)?;
        socket.set_nonblocking(false).map_err(error)?;
        socket.set_read_timeout(Some(TIMEOUT)).map_err(error)?;
        socket.set_write_timeout(Some(TIMEOUT)).map_err(error)?;
        {
            let mut entries = self.0.lock().map_err(|_| "SSH provider lock failed")?;
            if entries.pending.contains_key(&token) || entries.connections.contains_key(&token) || entries.channels.contains_key(&token) { return Err("duplicate SSH token".into()); }
            entries.pending.insert(token, socket.try_clone().map_err(error)?);
        }
        let _pending = PendingConnect { sockets: self, token };
        let mut session = Session::new().map_err(error)?;
        session.set_tcp_stream(socket.try_clone().map_err(error)?);
        session.set_timeout(TIMEOUT.as_millis() as u32);
        session.handshake().map_err(error)?;
        // Check the independently provisioned server fingerprint before any credentials are sent.
        if !fingerprint_matches(fingerprint, session.host_key_hash(HashType::Sha256)) { return Err("SSH host key fingerprint mismatch".into()); }
        if !self.0.lock().map_err(|_| "SSH provider lock failed")?.pending.contains_key(&token) { return Err("SSH connect cancelled".into()); }
        session.userauth_password(user, password).map_err(|_| "SSH authentication failed")?;
        if !session.authenticated() { return Err("SSH authentication failed".into()); }
        let connection = Arc::new(Connection { socket, session, gate: Mutex::new(()) });
        let reply = peer_reply(NetOp::SshConnect, token, &connection)?;
        let mut entries = self.0.lock().map_err(|_| "SSH provider lock failed")?;
        if entries.pending.remove(&token).is_none() { return Err("SSH connect cancelled".into()); }
        entries.connections.insert(token, connection); Ok(reply)
    }
    fn connection(&self, token: i64) -> Result<Arc<Connection>> {
        self.0.lock().map_err(|_| "SSH provider lock failed")?.connections.get(&token).cloned().ok_or_else(|| "closed SSH connection".into())
    }
    pub(super) async fn service(&self, op: NetOp, args: &[Value], permissions: &[String]) -> Result<Value> {
        let [Value::Bool(restricted), Value::Bool(_), Value::Int(token), rest @ ..] = args else { return Err("invalid SSH provider request".into()); };
        if *token <= 0 { return Err("invalid SSH token".into()); }
        if op == NetOp::SshConnect {
            let [Value::String(host), Value::Int(port), Value::String(user), Value::String(password), Value::String(fingerprint)] = rest else { return Err("invalid SSH connect request".into()); };
            return self.connect(*token, host, u16::try_from(*port).map_err(|_| "invalid SSH port")?, user, password, fingerprint, *restricted, permissions).await;
        }
        if op == NetOp::SshOpenChannel {
            let [Value::Int(parent), Value::String(command)] = rest else { return Err("invalid SSH channel request".into()); };
            if command.is_empty() || command.contains('\0') { return Err("invalid SSH command".into()); }
            let connection = self.connection(*parent)?;
            if *restricted && !permitted(&connection, &policy(permissions)?) { return Err("resolved SSH destination not permitted".into()); }
            let _gate = connection.gate.try_lock().map_err(|_| "SSH operation already pending")?;
            let mut channel = connection.session.channel_session().map_err(error)?;
            channel.exec(command).map_err(error)?;
            let reply = peer_reply(op, *token, &connection)?;
            let mut entries = self.0.lock().map_err(|_| "SSH provider lock failed")?;
            if !entries.connections.contains_key(parent) || entries.connections.contains_key(token) || entries.channels.contains_key(token) { return Err("closed SSH session or duplicate token".into()); }
            entries.channels.insert(*token, Arc::new(ChannelEntry { parent: *parent, connection: connection.clone(), channel: Mutex::new(channel) }));
            return Ok(reply);
        }
        if op == NetOp::SshClose {
            if !rest.is_empty() { return Err("invalid SSH close request".into()); }
            let connection = self.connection(*token)?;
            if *restricted && !permitted(&connection, &policy(permissions)?) { return Err("resolved SSH destination not permitted".into()); }
            let _ = connection.socket.shutdown(Shutdown::Both);
            let mut entries = self.0.lock().map_err(|_| "SSH provider lock failed")?;
            entries.connections.remove(token);
            entries.channels.retain(|_, c| c.parent != *token);
            return Ok(Value::Bool(true));
        }
        let entry = self.0.lock().map_err(|_| "SSH provider lock failed")?.channels.get(token).cloned().ok_or("closed SSH channel")?;
        if *restricted && !permitted(&entry.connection, &policy(permissions)?) { return Err("resolved SSH destination not permitted".into()); }
        let _gate = entry.connection.gate.try_lock().map_err(|_| "SSH operation already pending")?;
        let mut channel = entry.channel.try_lock().map_err(|_| "SSH channel operation already pending")?;
        match (op, rest) {
            (NetOp::SshSend, [Value::Sequence(_, bytes)]) => {
                let bytes = bytes.iter().map(|v| match v { Value::Byte(n) => Ok(*n), _ => Err("invalid SSH byte".to_owned()) }).collect::<Result<Vec<_>>>()?;
                if bytes.len() > nexa::limits::FORMAT_COUNT { return Err("SSH send limit".into()); }
                Ok(Value::Int(channel.write(&bytes).map_err(error)? as i64))
            },
            (NetOp::SshReceive | NetOp::SshReceiveError, [Value::Int(max)]) if (1..=nexa::limits::FORMAT_COUNT as i64).contains(max) => {
                let mut bytes = vec![0; *max as usize];
                let n = if op == NetOp::SshReceiveError { channel.stderr().read(&mut bytes) } else { channel.read(&mut bytes) }.map_err(error)?;
                bytes.truncate(n);
                Value::make(Type::Slice(Arc::new(Type::Byte)), bytes.into_iter().map(Value::Byte).collect())
            },
            (NetOp::SshSendEof, []) => { channel.send_eof().map_err(error)?; Ok(Value::Bool(true)) },
            (NetOp::SshExitStatus, []) => { channel.wait_close().map_err(error)?; Ok(Value::Int(i64::from(channel.exit_status().map_err(error)? as u32))) },
            (NetOp::SshCloseChannel, []) => {
                channel.close().map_err(error)?;
                self.0.lock().map_err(|_| "SSH provider lock failed")?.channels.remove(token);
                Ok(Value::Bool(true))
            },
            _ => Err("invalid SSH provider request".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ssh_fingerprint_requires_exact_sha256() {
        assert!(fingerprint_matches(&"ab".repeat(32), Some(&[0xab;32])));
        assert!(fingerprint_matches(&"AB".repeat(32), Some(&[0xab;32])));
        assert!(!fingerprint_matches(&"ab".repeat(32), Some(&[0xac;32])));
        assert!(!fingerprint_matches("", None));
    }
    #[test]
    fn ssh_rejects_ungranted_peer_before_connecting() {
        let sockets = Sockets::default(); let rt = runtime().unwrap();
        let args = vec![Value::Bool(true), Value::Bool(false), Value::Int(1), Value::text("127.0.0.1").unwrap(), Value::Int(22), Value::text("user").unwrap(), Value::text("password").unwrap(), Value::text(&"ab".repeat(32)).unwrap()];
        assert!(rt.block_on(sockets.service(NetOp::SshConnect, &args, &["ssh://127.0.0.2:22".into()])).is_err());
    }
}
