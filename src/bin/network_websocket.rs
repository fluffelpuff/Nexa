// Native WebSocket transport; protocol framing and TLS are handled by tungstenite.
use super::*;
use nexa::{network::Network, Type};
use rustls::{ClientConfig, RootCertStore};
use std::{collections::BTreeMap, io::{self, Read, Write}, net::{Shutdown, TcpStream}, sync::{Arc, Mutex}, time::Instant};
use tungstenite::{client::IntoClientRequest, protocol::WebSocketConfig, stream::MaybeTlsStream, Connector, Message, WebSocket};

// Per-operation deadline, including the TLS and HTTP upgrade handshake.
struct Transport { socket: TcpStream, deadline: Arc<Mutex<Instant>> }
impl Transport {
    fn remaining(&self) -> io::Result<Duration> {
        let deadline = *self.deadline.lock().map_err(|_| io::Error::other("WebSocket deadline lock"))?;
        deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "WebSocket operation timed out"))
    }
}
impl Read for Transport { fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> { self.socket.set_read_timeout(Some(self.remaining()?))?; self.socket.read(buf) } }
impl Write for Transport {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> { self.socket.set_write_timeout(Some(self.remaining()?))?; self.socket.write(buf) }
    fn flush(&mut self) -> io::Result<()> { self.socket.set_write_timeout(Some(self.remaining()?))?; self.socket.flush() }
}
struct Session { socket: TcpStream, scheme: String, deadline: Arc<Mutex<Instant>>, websocket: Mutex<WebSocket<MaybeTlsStream<Transport>>> }
impl Drop for Session { fn drop(&mut self) { let _ = self.socket.shutdown(Shutdown::Both); } }
#[derive(Clone, Default)]
pub(super) struct Sockets(Arc<Mutex<BTreeMap<i64, Arc<Session>>>>);
fn error(e: impl std::fmt::Display) -> String { format!("WebSocket transport: {e}") }
fn policy(permissions: &[String]) -> Result<Network> {
    let mut policy = Network::default(); for grant in permissions { policy.allow(grant)?; } Ok(policy)
}
fn permitted(session: &Session, policy: &Network) -> bool {
    session.socket.peer_addr().is_ok_and(|a| policy.permits_address(&session.scheme, a.ip(), a.port()))
}
fn payload(is_text: bool, bytes: &[u8]) -> Result<Value> {
    let bytes = Value::make(Type::Slice(Arc::new(Type::Byte)), bytes.iter().map(|b| Value::Byte(*b)).collect())?;
    Value::make(NetOp::WebSocketReceive.wire_result().ok_or("missing WebSocket reply type")?, vec![Value::Bool(is_text), bytes])
}
impl Sockets {
    pub(super) fn prune(&self, vm: &Vm) {
        let live: BTreeMap<_,_> = vm.live_websocket_connections().into_iter().collect();
        let policy = policy(&vm.list_network_permissions());
        self.0.lock().unwrap_or_else(|e| e.into_inner()).retain(|token, session| {
            let keep = live.get(token).is_some_and(|restricted| !*restricted || policy.as_ref().is_ok_and(|p| permitted(session, p)));
            if !keep { let _ = session.socket.shutdown(Shutdown::Both); } keep
        });
    }
    pub(super) fn close_all(&self) {
        let mut sessions = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for session in sessions.values() { let _ = session.socket.shutdown(Shutdown::Both); } sessions.clear();
    }
    async fn connect(&self, token: i64, url: &str, restricted: bool, permissions: &[String]) -> Result<Value> {
        let policy = policy(permissions)?;
        let request = url.into_client_request().map_err(error)?;
        let uri = request.uri();
        let scheme = match uri.scheme_str() { Some("ws") => "ws", Some("wss") => "wss", _ => return Err("invalid WebSocket URL scheme".into()) };
        let host = uri.host().ok_or("missing WebSocket host")?.trim_matches(['[', ']']).to_owned();
        let port = uri.port_u16().unwrap_or(if scheme == "wss" { 443 } else { 80 });
        let end = Instant::now() + TIMEOUT;
        // Use the authorized numeric address for the actual TCP connection, never a second DNS lookup.
        let socket = tokio::time::timeout(TIMEOUT, async {
            let addresses = tokio::net::lookup_host((host.as_str(), port)).await.map_err(error)?;
            for address in addresses {
                if restricted && !policy.permits_address(scheme, address.ip(), address.port()) { continue; }
                if let Ok(socket) = tokio::net::TcpStream::connect(address).await { return Ok(socket); }
            }
            Err::<tokio::net::TcpStream, String>("WebSocket destination not permitted or connection failed".into())
        }).await.map_err(|_| "WebSocket connection timed out")??;
        let socket = socket.into_std().map_err(error)?; socket.set_nonblocking(false).map_err(error)?;
        let peer = Value::text(&socket.peer_addr().map_err(error)?.ip().to_string())?;
        let transport_socket = socket.try_clone().map_err(error)?;
        let deadline = Arc::new(Mutex::new(end));
        let transport = Transport { socket: transport_socket, deadline: deadline.clone() };
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        // rustls deprecates its ring provider for lacking post-quantum key exchange.
        // Nexa keeps ring: the other provider builds an additional C library.
        #[allow(deprecated)]
        let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions().map_err(error)?.with_root_certificates(roots).with_no_client_auth();
        let limits = WebSocketConfig::default().write_buffer_size(0).max_write_buffer_size(131072).max_message_size(Some(nexa::limits::FORMAT_COUNT)).max_frame_size(Some(nexa::limits::FORMAT_COUNT));
        // This performs only a single upgrade, not the redirect-following connect helper.
        let (websocket, _) = tungstenite::client_tls_with_config(request, transport, Some(limits), Some(Connector::Rustls(Arc::new(config)))).map_err(|_| "WebSocket handshake failed")?;
        let reply = Value::make(NetOp::WebSocketConnect.wire_result().ok_or("missing WebSocket reply type")?, vec![Value::Int(token), peer])?;
        let mut sessions = self.0.lock().map_err(|_| "WebSocket provider lock failed")?;
        if sessions.contains_key(&token) { return Err("duplicate WebSocket provider token".into()); }
        sessions.insert(token, Arc::new(Session { socket, scheme: scheme.into(), deadline, websocket: Mutex::new(websocket) })); Ok(reply)
    }
    pub(super) async fn service(&self, op: NetOp, args: &[Value], permissions: &[String]) -> Result<Value> {
        let [Value::Bool(restricted), Value::Bool(_), Value::Int(token), rest @ ..] = args else { return Err("invalid WebSocket provider request".into()); };
        if *token <= 0 { return Err("invalid WebSocket token".into()); }
        if op == NetOp::WebSocketConnect {
            let [Value::String(url)] = rest else { return Err("invalid WebSocket connect request".into()); };
            return self.connect(*token, url, *restricted, permissions).await;
        }
        let session = self.0.lock().map_err(|_| "WebSocket provider lock failed")?.get(token).cloned().ok_or("closed WebSocket provider connection")?;
        if *restricted && !permitted(&session, &policy(permissions)?) { return Err("resolved WebSocket destination not permitted".into()); }
        let result = (|| {
            let mut socket = session.websocket.try_lock().map_err(|_| "WebSocket operation already pending")?;
            *session.deadline.lock().map_err(|_| "WebSocket deadline lock failed")? = Instant::now() + TIMEOUT;
            match (op, rest) {
                (NetOp::WebSocketSend, [Value::Sequence(_, bytes)]) => {
                    let bytes = bytes.iter().map(|v| match v { Value::Byte(n) => Ok(*n), _ => Err("invalid WebSocket byte".to_owned()) }).collect::<Result<Vec<_>>>()?;
                    if bytes.len() > nexa::limits::FORMAT_COUNT { return Err("WebSocket send limit".into()); }
                    let size = bytes.len() as i64; socket.send(Message::Binary(bytes.into())).map_err(error)?; Ok(Value::Int(size))
                },
                (NetOp::WebSocketSendText, [Value::String(text)]) => {
                    if text.len() > nexa::limits::FORMAT_COUNT { return Err("WebSocket send limit".into()); }
                    socket.send(Message::Text(text.to_string().into())).map_err(error)?; Ok(Value::Int(text.len() as i64))
                },
                (NetOp::WebSocketReceive, [Value::Int(max)]) if (1..=nexa::limits::FORMAT_COUNT as i64).contains(max) => loop {
                    match socket.read().map_err(error)? {
                        Message::Text(text) => { if text.len() > *max as usize { return Err("WebSocket message exceeds requested length".into()); } return payload(true, text.as_bytes()); },
                        Message::Binary(bytes) => { if bytes.len() > *max as usize { return Err("WebSocket message exceeds requested length".into()); } return payload(false, &bytes); },
                        Message::Ping(_) | Message::Pong(_) => { socket.flush().map_err(error)?; },
                        Message::Close(_) => { let _ = socket.flush(); return Err("WebSocket connection closed".into()); },
                        _ => return Err("unexpected WebSocket message".into()),
                    }
                },
                (NetOp::WebSocketClose, []) => { socket.close(None).map_err(error)?; socket.flush().map_err(error)?; Ok(Value::Bool(true)) },
                _ => Err("invalid WebSocket provider request".into()),
            }
        })();
        if result.is_err() || op == NetOp::WebSocketClose {
            let _ = session.socket.shutdown(Shutdown::Both);
            self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(token);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn websocket_loopback_preserves_messages() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port=listener.local_addr().unwrap().port();
        let server=thread::spawn(move || {
            let (socket,_)=listener.accept().unwrap();
            socket.set_read_timeout(Some(TIMEOUT)).unwrap();socket.set_write_timeout(Some(TIMEOUT)).unwrap();
            let mut socket=tungstenite::accept(socket).unwrap();
            assert_eq!(socket.read().unwrap(),Message::Binary(vec![42].into()));
            assert_eq!(socket.read().unwrap(),Message::Text("ä".into()));
            socket.send(Message::Text("ä".into())).unwrap();
            socket.send(Message::Binary(vec![42].into())).unwrap();
            let _=socket.read();
        });
        let sockets=Sockets::default();let runtime=runtime().unwrap();
        let permissions=[format!("ws://127.0.0.1:{port}")];
        let call=|op, rest:Vec<Value>| { let mut args=vec![Value::Bool(true),Value::Bool(true),Value::Int(1)];args.extend(rest);runtime.block_on(sockets.service(op,&args,&permissions)).unwrap() };
        let url=Value::text(&format!("ws://127.0.0.1:{port}/")).unwrap();
        call(NetOp::WebSocketConnect,vec![url]);
        let bytes=Value::make(Type::Slice(Arc::new(Type::Byte)),vec![Value::Byte(42)]).unwrap();
        assert_eq!(call(NetOp::WebSocketSend,vec![bytes]),Value::Int(1));
        assert_eq!(call(NetOp::WebSocketSendText,vec![Value::text("ä").unwrap()]),Value::Int(2));
        assert_eq!(call(NetOp::WebSocketReceive,vec![Value::Int(2)]),payload(true,"ä".as_bytes()).unwrap());
        assert_eq!(call(NetOp::WebSocketReceive,vec![Value::Int(2)]),payload(false,&[42]).unwrap());
        assert_eq!(call(NetOp::WebSocketClose,vec![]),Value::Bool(true));
        server.join().unwrap();
    }
}
