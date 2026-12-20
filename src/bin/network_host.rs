//! Native client network providers. Transport stays outside the VM core.
#[cfg(not(feature = "without-network"))]
mod enabled {
    use super::super::execution_host::ExecutionHost;
    use nexa::{
        network_contract::NetOp,
        vm::{Execution, HostRequest, Vm},
        Result, Value,
    };
    use std::{
        sync::mpsc::{self, Receiver, TryRecvError},
        thread::{self, JoinHandle},
        time::Duration,
    };
    use tokio::sync::oneshot;

    const TIMEOUT: Duration = Duration::from_secs(30);

    pub(crate) fn register(vm: &mut Vm) -> Result<()> {
        for op in nexa::network_contract::OPERATIONS {
            if op.build_enabled() {
                vm.register_network_provider(op, 3)?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn response(
        request: &HostRequest,
        permissions: &[String],
        sockets: &tcp::Sockets,
        udp_sockets: &udp::Sockets,
        tls_sockets: &tls::Sockets,
        websocket_sockets: &websocket::Sockets,
        ssh_sockets: &ssh::Sockets,
        webrtc_sockets: &webrtc::Sockets,
    ) -> Result<Option<Value>> {
        let op = NetOp::from_id(request.function).ok_or("unknown native network operation")?;
        if !op.build_enabled() {
            return Err("native network provider disabled by build profile".into());
        }
        match op {
            #[cfg(not(any(feature = "without-network", feature = "without-dns")))]
            NetOp::DnsResolve => {
                use std::collections::BTreeSet;
                let [Value::Bool(_), Value::Bool(_), Value::String(host)] = request.args.as_slice()
                else {
                    return Err("invalid DNS provider request".into());
                };
                let ips: BTreeSet<_> =
                    tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((host.as_ref(), 0)))
                        .await
                        .map_err(|_| "DNS resolution timed out")?
                        .map_err(|e| format!("DNS resolution: {e}"))?
                        .map(|addr| addr.ip())
                        .collect();
                let values = ips
                    .into_iter()
                    .map(|ip| Value::text(&ip.to_string()))
                    .collect::<Result<Vec<_>>>()?;
                Ok(Some(Value::make(
                    op.signature().result.ok_or("missing DNS result type")?,
                    values,
                )?))
            }
            #[cfg(not(any(feature = "without-network", feature = "without-fetch")))]
            NetOp::FetchRequest | NetOp::FetchGetText => {
                fetch::service(op, &request.args, permissions)
                    .await
                    .map(Some)
            }
            #[cfg(not(any(feature = "without-tcp", feature = "without-reference")))]
            op if op.is_tcp() => sockets
                .service(op, &request.args, permissions)
                .await
                .map(Some),
            #[cfg(not(any(feature = "without-udp", feature = "without-reference")))]
            op if op.is_udp() => udp_sockets
                .service(op, &request.args, permissions)
                .await
                .map(Some),
            #[cfg(not(any(feature = "without-tls", feature = "without-reference")))]
            op if op.is_tls() => tls_sockets
                .service(op, &request.args, permissions)
                .await
                .map(Some),
            #[cfg(not(any(feature = "without-websocket", feature = "without-reference")))]
            op if op.is_websocket() => websocket_sockets
                .service(op, &request.args, permissions)
                .await
                .map(Some),
            #[cfg(not(any(feature = "without-ssh", feature = "without-reference")))]
            op if op.is_ssh() => ssh_sockets
                .service(op, &request.args, permissions)
                .await
                .map(Some),
            #[cfg(not(any(feature = "without-webrtc", feature = "without-reference")))]
            op if op.is_webrtc() => webrtc_sockets.service(op, &request.args).await.map(Some),
            #[allow(unreachable_patterns)]
            _ => Err("native network provider disabled by build profile".into()),
        }
    }

    fn runtime() -> Result<tokio::runtime::Runtime> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("network runtime: {e}"))
    }

    // Keep in-flight provider work separate from the VM scheduler. The same driver
    // is used by the native console and NDI. A synchronous request is serviced
    // immediately; an awaited request never blocks the event loop.
    struct Job {
        sequence: u64,
        cancel: Option<oneshot::Sender<()>>,
        result: Receiver<Result<Option<Value>>>,
        thread: JoinHandle<()>,
        abandoned: bool,
    }
    #[derive(Default)]
    pub(crate) struct Driver {
        jobs: Vec<Job>,
        sockets: tcp::Sockets,
        udp_sockets: udp::Sockets,
        tls_sockets: tls::Sockets,
        websocket_sockets: websocket::Sockets,
        ssh_sockets: ssh::Sockets,
        webrtc_sockets: webrtc::Sockets,
    }
    impl Driver {
        pub(crate) fn start(
            &mut self,
            vm: &mut dyn ExecutionHost,
            request: &HostRequest,
        ) -> Result<Option<Execution>> {
            let result = (|| {
                let Some(Value::Bool(awaited)) = request.args.get(1) else {
                    return Err("invalid native network request mode".into());
                };
                self.prune(vm.vm());
                let permissions = vm.vm().list_network_permissions();
                if !awaited {
                    return vm.resume(
                        request.sequence,
                        runtime()?.block_on(response(
                            request,
                            &permissions,
                            &self.sockets,
                            &self.udp_sockets,
                            &self.tls_sockets,
                            &self.websocket_sockets,
                            &self.ssh_sockets,
                            &self.webrtc_sockets,
                        ))?,
                    );
                }
                let (cancel, cancelled) = oneshot::channel();
                let (tx, rx) = mpsc::sync_channel(1);
                let owned = request.clone();
                let sockets = self.sockets.clone();
                let udp_sockets = self.udp_sockets.clone();
                let tls_sockets = self.tls_sockets.clone();
                let websocket_sockets = self.websocket_sockets.clone();
                let ssh_sockets = self.ssh_sockets.clone();
                let webrtc_sockets = self.webrtc_sockets.clone();
                let thread = thread::Builder::new().name("nexa-network".into()).spawn(move || {
                let result = runtime().and_then(|rt| rt.block_on(async {
                    tokio::select! {
                        biased;
                        _ = cancelled => Err("network request cancelled".into()),
                        result = response(&owned, &permissions, &sockets, &udp_sockets, &tls_sockets, &websocket_sockets, &ssh_sockets, &webrtc_sockets) => result,
                    }
                }));
                let _ = tx.send(result);
            }).map_err(|e| format!("network worker: {e}"))?;
                self.jobs.push(Job {
                    sequence: request.sequence,
                    cancel: Some(cancel),
                    result: rx,
                    thread,
                    abandoned: false,
                });
                Ok(None)
            })();
            if result.is_err() && vm.vm().pending_requests().contains(&request.sequence) {
                vm.reject(request.sequence)?;
            }
            self.sockets.prune(vm.vm());
            self.udp_sockets.prune(vm.vm());
            self.tls_sockets.prune(vm.vm());
            self.websocket_sockets.prune(vm.vm());
            self.ssh_sockets.prune(vm.vm());
            self.webrtc_sockets.prune(vm.vm());
            result
        }
        pub(crate) fn has_pending(&self) -> bool {
            self.jobs.iter().any(|j| !j.abandoned)
        }
        pub(crate) fn prune(&mut self, vm: &Vm) {
            self.sockets.prune(vm);
            self.udp_sockets.prune(vm);
            self.tls_sockets.prune(vm);
            self.websocket_sockets.prune(vm);
            self.ssh_sockets.prune(vm);
            self.webrtc_sockets.prune(vm);
            let live = vm.pending_requests();
            for job in &mut self.jobs {
                if !live.contains(&job.sequence) {
                    job.abandoned = true;
                }
                if job.abandoned || !vm.network_request_active(job.sequence) {
                    if let Some(cancel) = job.cancel.take() {
                        let _ = cancel.send(());
                    }
                }
            }
            // Do not release capacity until the abandoned worker really terminated.
            self.jobs
                .retain(|job| !(job.abandoned && job.thread.is_finished()));
        }
        pub(crate) fn poll(&mut self, vm: &mut dyn ExecutionHost) -> Result<Option<Execution>> {
            self.prune(vm.vm());
            for i in 0..self.jobs.len() {
                let job = &self.jobs[i];
                if job.abandoned
                    || !vm.vm().can_resume_network(job.sequence)
                    || !vm.can_resume_provider(job.sequence)
                {
                    continue;
                }
                let response = match job.result.try_recv() {
                    Ok(result) => result,
                    Err(TryRecvError::Empty) => continue,
                    Err(TryRecvError::Disconnected) => Err("network worker terminated".into()),
                };
                let job = self.jobs.remove(i);
                let sequence = job.sequence;
                let result = response.and_then(|value| vm.resume(sequence, value));
                if result.is_err() && vm.vm().pending_requests().contains(&sequence) {
                    vm.reject(sequence)?;
                }
                self.sockets.prune(vm.vm());
                self.udp_sockets.prune(vm.vm());
                self.tls_sockets.prune(vm.vm());
                self.websocket_sockets.prune(vm.vm());
                self.ssh_sockets.prune(vm.vm());
                self.webrtc_sockets.prune(vm.vm());
                return result;
            }
            Ok(None)
        }
    }
    impl Drop for Driver {
        fn drop(&mut self) {
            for job in &mut self.jobs {
                if let Some(cancel) = job.cancel.take() {
                    let _ = cancel.send(());
                }
            }
            self.sockets.close_all();
            self.udp_sockets.close_all();
            self.tls_sockets.close_all();
            self.websocket_sockets.close_all();
            self.ssh_sockets.close_all();
            self.webrtc_sockets.close_all();
        }
    }

    #[cfg(not(any(feature = "without-webrtc", feature = "without-reference")))]
    mod webrtc {
        include!("network_webrtc.rs");
    }
    #[cfg(any(feature = "without-webrtc", feature = "without-reference"))]
    mod webrtc {
        use super::*;
        #[derive(Clone, Default)]
        pub(super) struct Sockets;
        impl Sockets {
            pub(super) fn prune(&self, _: &Vm) {}
            pub(super) fn close_all(&self) {}
        }
    }

    #[cfg(not(any(feature = "without-ssh", feature = "without-reference")))]
    mod ssh {
        include!("network_ssh.rs");
    }
    #[cfg(any(feature = "without-ssh", feature = "without-reference"))]
    mod ssh {
        use super::*;
        #[derive(Clone, Default)]
        pub(super) struct Sockets;
        impl Sockets {
            pub(super) fn prune(&self, _: &Vm) {}
            pub(super) fn close_all(&self) {}
        }
    }

    #[cfg(not(any(feature = "without-websocket", feature = "without-reference")))]
    mod websocket {
        include!("network_websocket.rs");
    }
    #[cfg(any(feature = "without-websocket", feature = "without-reference"))]
    mod websocket {
        use super::*;
        #[derive(Clone, Default)]
        pub(super) struct Sockets;
        impl Sockets {
            pub(super) fn prune(&self, _: &Vm) {}
            pub(super) fn close_all(&self) {}
        }
    }

    #[cfg(not(any(feature = "without-tls", feature = "without-reference")))]
    mod tls {
        use super::*;
        use nexa::{network::Network, Type};
        use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, RootCertStore};
        use std::{
            collections::BTreeMap,
            io::{self, Read, Write},
            net::{Shutdown, TcpStream},
            sync::{Arc, Mutex},
        };
        use tokio::sync::Mutex as AsyncMutex;

        struct Session {
            socket: TcpStream,
            connection: AsyncMutex<ClientConnection>,
        }
        impl Drop for Session {
            fn drop(&mut self) {
                let _ = self.socket.shutdown(Shutdown::Both);
            }
        }
        #[derive(Clone, Default)]
        pub(super) struct Sockets(Arc<Mutex<BTreeMap<i64, Arc<Session>>>>);
        fn error(e: impl std::fmt::Display) -> String {
            format!("TLS transport: {e}")
        }
        fn policy(permissions: &[String]) -> Result<Network> {
            let mut policy = Network::default();
            for rule in permissions {
                policy.allow(rule)?;
            }
            Ok(policy)
        }
        fn permitted(socket: &TcpStream, policy: &Network) -> bool {
            socket
                .peer_addr()
                .is_ok_and(|a| policy.permits_address("tls", a.ip(), a.port()))
        }
        // Re-register the persistent nonblocking descriptor on the current worker
        // runtime. TLS state itself persists across synchronous/awaited requests.
        struct Transport<'a>(&'a tokio::net::TcpStream);
        impl Read for Transport<'_> {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                self.0.try_read(b)
            }
        }
        impl Write for Transport<'_> {
            fn write(&mut self, b: &[u8]) -> io::Result<usize> {
                self.0.try_write(b)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        async fn flush(c: &mut ClientConnection, s: &tokio::net::TcpStream) -> Result<()> {
            while c.wants_write() {
                s.writable().await.map_err(error)?;
                match c.write_tls(&mut Transport(s)) {
                    Ok(0) => return Err("TLS transport closed while writing".into()),
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(error(e)),
                }
            }
            Ok(())
        }
        async fn read_record(c: &mut ClientConnection, s: &tokio::net::TcpStream) -> Result<()> {
            loop {
                s.readable().await.map_err(error)?;
                match c.read_tls(&mut Transport(s)) {
                    Ok(0) => return Err("TLS transport closed without close_notify".into()),
                    Ok(_) => {
                        c.process_new_packets().map_err(error)?;
                        return flush(c, s).await;
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(error(e)),
                }
            }
        }
        impl Sockets {
            pub(super) fn prune(&self, vm: &Vm) {
                let live: BTreeMap<_, _> = vm.live_tls_connections().into_iter().collect();
                let policy = policy(&vm.list_network_permissions());
                self.0
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|token, session| {
                        let keep = live.get(token).is_some_and(|restricted| {
                            !*restricted
                                || policy.as_ref().is_ok_and(|p| permitted(&session.socket, p))
                        });
                        if !keep {
                            let _ = session.socket.shutdown(Shutdown::Both);
                        }
                        keep
                    });
            }
            pub(super) fn close_all(&self) {
                let mut sessions = self.0.lock().unwrap_or_else(|e| e.into_inner());
                for session in sessions.values() {
                    let _ = session.socket.shutdown(Shutdown::Both);
                }
                sessions.clear();
            }
            async fn connect(
                &self,
                token: i64,
                host: &str,
                port: u16,
                restricted: bool,
                permissions: &[String],
            ) -> Result<Value> {
                let policy = policy(permissions)?;
                let roots =
                    RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
                // rustls deprecates its ring provider for lacking post-quantum key exchange.
                // Nexa keeps ring: the other provider builds an additional C library.
                #[allow(deprecated)]
                let config = ClientConfig::builder_with_provider(Arc::new(
                    rustls::crypto::ring::default_provider(),
                ))
                .with_safe_default_protocol_versions()
                .map_err(error)?
                .with_root_certificates(roots)
                .with_no_client_auth();
                let name = ServerName::try_from(host.to_owned()).map_err(error)?;
                let mut connection =
                    ClientConnection::new(Arc::new(config), name).map_err(error)?;
                connection.set_buffer_limit(Some(nexa::limits::FORMAT_COUNT));
                let socket = tokio::time::timeout(TIMEOUT, async {
                    let addresses = tokio::net::lookup_host((host, port)).await.map_err(error)?;
                    for address in addresses {
                        if restricted
                            && !policy.permits_address("tls", address.ip(), address.port())
                        {
                            continue;
                        }
                        if let Ok(s) = tokio::net::TcpStream::connect(address).await {
                            while connection.is_handshaking() {
                                flush(&mut connection, &s).await?;
                                if connection.is_handshaking() {
                                    read_record(&mut connection, &s).await?;
                                }
                            }
                            flush(&mut connection, &s).await?;
                            return Ok(s);
                        }
                    }
                    Err::<tokio::net::TcpStream, String>(
                        "TLS destination not permitted or connection failed".into(),
                    )
                })
                .await
                .map_err(|_| "TLS connection timed out")??;
                let peer = Value::text(&socket.peer_addr().map_err(error)?.ip().to_string())?;
                let socket = socket.into_std().map_err(error)?;
                let reply = Value::make(
                    NetOp::TlsConnect
                        .wire_result()
                        .ok_or("missing TLS result type")?,
                    vec![Value::Int(token), peer],
                )?;
                let mut sessions = self.0.lock().map_err(|_| "TLS provider lock failed")?;
                if sessions.contains_key(&token) {
                    return Err("duplicate TLS provider token".into());
                }
                sessions.insert(
                    token,
                    Arc::new(Session {
                        socket,
                        connection: AsyncMutex::new(connection),
                    }),
                );
                Ok(reply)
            }
            pub(super) async fn service(
                &self,
                op: NetOp,
                args: &[Value],
                permissions: &[String],
            ) -> Result<Value> {
                let [Value::Bool(restricted), Value::Bool(_), Value::Int(token), rest @ ..] = args
                else {
                    return Err("invalid TLS provider request".into());
                };
                if *token <= 0 {
                    return Err("invalid TLS token".into());
                }
                if op == NetOp::TlsConnect {
                    let [Value::String(host), Value::Int(port)] = rest else {
                        return Err("invalid TLS connect request".into());
                    };
                    let port = u16::try_from(*port).map_err(|_| "invalid TLS port")?;
                    if port == 0 {
                        return Err("invalid TLS port".into());
                    }
                    return self
                        .connect(*token, host, port, *restricted, permissions)
                        .await;
                }
                let policy = policy(permissions)?;
                let session = {
                    let mut sessions = self.0.lock().map_err(|_| "TLS provider lock failed")?;
                    let session = sessions
                        .get(token)
                        .cloned()
                        .ok_or("closed TLS provider connection")?;
                    if *restricted && !permitted(&session.socket, &policy) {
                        return Err("resolved TLS destination not permitted".into());
                    }
                    if op == NetOp::TlsClose {
                        if !rest.is_empty() {
                            return Err("invalid TLS close request".into());
                        }
                        sessions.remove(token);
                    }
                    session
                };
                let result = tokio::time::timeout(TIMEOUT, async {
                    let mut c = session.connection.lock().await;
                    let socket =
                        tokio::net::TcpStream::from_std(session.socket.try_clone().map_err(error)?)
                            .map_err(error)?;
                    match (op, rest) {
                        (NetOp::TlsLocalAddress, []) => {
                            Value::text(&socket.local_addr().map_err(error)?.to_string())
                        }
                        (NetOp::TlsRemoteAddress, []) => {
                            Value::text(&socket.peer_addr().map_err(error)?.to_string())
                        }
                        (NetOp::TlsSend, [Value::Sequence(_, bytes)]) => {
                            let bytes = bytes
                                .iter()
                                .map(|v| match v {
                                    Value::Byte(n) => Ok(*n),
                                    _ => Err("invalid TLS byte".to_owned()),
                                })
                                .collect::<Result<Vec<_>>>()?;
                            flush(&mut c, &socket).await?;
                            let n = c.writer().write(&bytes).map_err(error)?;
                            flush(&mut c, &socket).await?;
                            Ok(Value::Int(n as i64))
                        }
                        (NetOp::TlsReceive, [Value::Int(max)])
                            if (1..=nexa::limits::FORMAT_COUNT as i64).contains(max) =>
                        {
                            let mut bytes = vec![0; *max as usize];
                            let n = loop {
                                match c.reader().read(&mut bytes) {
                                    Ok(n) => break n,
                                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                                        read_record(&mut c, &socket).await?
                                    }
                                    Err(e) => return Err(error(e)),
                                }
                            };
                            bytes.truncate(n);
                            Value::make(
                                Type::Slice(Arc::new(Type::Byte)),
                                bytes.into_iter().map(Value::Byte).collect(),
                            )
                        }
                        (NetOp::TlsClose, []) => {
                            c.send_close_notify();
                            flush(&mut c, &socket).await?;
                            Ok(Value::Bool(true))
                        }
                        _ => Err("invalid TLS provider request".into()),
                    }
                })
                .await
                .map_err(|_| "TLS operation timed out".to_owned())
                .and_then(|r| r);
                // A failed TLS operation must not leave a usable ambiguous stream.
                if result.is_err() || op == NetOp::TlsClose {
                    let _ = session.socket.shutdown(Shutdown::Both);
                    self.0
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(token);
                }
                result
            }
        }
        #[cfg(test)]
        mod tests {
            use super::*;
            use std::net::TcpListener;
            #[test]
            fn tls_rejects_plaintext_peer_and_wrong_address_grant() {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                let sockets = Sockets::default();
                let rt = runtime().unwrap();
                let args = [
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::Int(1),
                    Value::text("127.0.0.1").unwrap(),
                    Value::Int(i64::from(port)),
                ];
                assert!(rt
                    .block_on(sockets.service(
                        NetOp::TlsConnect,
                        &args,
                        &[format!("tls://127.0.0.2:{port}")]
                    ))
                    .is_err());
                let worker = thread::spawn(move || {
                    let (mut socket, _) = listener.accept().unwrap();
                    socket
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut hello = [0; 5];
                    socket.read_exact(&mut hello).unwrap();
                    socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
                });
                assert!(rt
                    .block_on(sockets.service(
                        NetOp::TlsConnect,
                        &args,
                        &[format!("tls://127.0.0.1:{port}")]
                    ))
                    .is_err());
                assert!(sockets.0.lock().unwrap().is_empty());
                worker.join().unwrap();
            }
        }
    }
    #[cfg(any(feature = "without-tls", feature = "without-reference"))]
    mod tls {
        use super::*;
        #[derive(Clone, Default)]
        pub(super) struct Sockets;
        impl Sockets {
            pub(super) fn prune(&self, _: &Vm) {}
            pub(super) fn close_all(&self) {}
        }
    }

    #[cfg(not(any(feature = "without-tcp", feature = "without-reference")))]
    mod tcp {
        use super::*;
        use nexa::{network::Network, Type};
        use std::{
            collections::BTreeMap,
            io::ErrorKind,
            net::{Shutdown, TcpStream},
            sync::{Arc, Mutex},
        };

        #[derive(Clone, Default)]
        pub(super) struct Sockets(Arc<Mutex<BTreeMap<i64, TcpStream>>>);
        fn policy(permissions: &[String]) -> Result<Network> {
            let mut policy = Network::default();
            for rule in permissions {
                policy.allow(rule)?;
            }
            Ok(policy)
        }
        fn permitted(socket: &TcpStream, policy: &Network) -> bool {
            socket
                .peer_addr()
                .is_ok_and(|a| policy.permits_address("tcp", a.ip(), a.port()))
        }
        fn socket_error(e: std::io::Error) -> String {
            format!("TCP transport: {e}")
        }
        impl Sockets {
            pub(super) fn prune(&self, vm: &Vm) {
                let live: BTreeMap<_, _> = vm.live_tcp_connections().into_iter().collect();
                let policy = policy(&vm.list_network_permissions());
                let mut sockets = self.0.lock().unwrap_or_else(|e| e.into_inner());
                sockets.retain(|token, socket| {
                    let keep = live.get(token).is_some_and(|restricted| {
                        !*restricted || policy.as_ref().is_ok_and(|p| permitted(socket, p))
                    });
                    if !keep {
                        let _ = socket.shutdown(Shutdown::Both);
                    }
                    keep
                });
            }
            pub(super) fn close_all(&self) {
                let mut sockets = self.0.lock().unwrap_or_else(|e| e.into_inner());
                for socket in sockets.values() {
                    let _ = socket.shutdown(Shutdown::Both);
                }
                sockets.clear();
            }
            async fn connect(
                &self,
                token: i64,
                host: &str,
                port: u16,
                restricted: bool,
                permissions: &[String],
            ) -> Result<Value> {
                let policy = policy(permissions)?;
                let socket = tokio::time::timeout(TIMEOUT, async {
                    let addresses = tokio::net::lookup_host((host, port))
                        .await
                        .map_err(socket_error)?;
                    for address in addresses {
                        if restricted
                            && !policy.permits_address("tcp", address.ip(), address.port())
                        {
                            continue;
                        }
                        if let Ok(socket) = tokio::net::TcpStream::connect(address).await {
                            return Ok(socket);
                        }
                    }
                    Err::<tokio::net::TcpStream, String>(
                        "TCP destination not permitted or connection failed".into(),
                    )
                })
                .await
                .map_err(|_| "TCP connection timed out")??;
                let socket = socket.into_std().map_err(socket_error)?;
                let peer =
                    Value::text(&socket.peer_addr().map_err(socket_error)?.ip().to_string())?;
                let reply = Value::make(
                    NetOp::TcpConnect
                        .wire_result()
                        .ok_or("missing TCP result type")?,
                    vec![Value::Int(token), peer],
                )?;
                let mut sockets = self.0.lock().map_err(|_| "TCP provider lock failed")?;
                if sockets.contains_key(&token) {
                    return Err("duplicate TCP provider token".into());
                }
                sockets.insert(token, socket);
                Ok(reply)
            }
            pub(super) async fn service(
                &self,
                op: NetOp,
                args: &[Value],
                permissions: &[String],
            ) -> Result<Value> {
                let [Value::Bool(restricted), Value::Bool(_), Value::Int(token), rest @ ..] = args
                else {
                    return Err("invalid TCP provider request".into());
                };
                if *token <= 0 {
                    return Err("invalid TCP provider token".into());
                }
                if op == NetOp::TcpConnect {
                    let [Value::String(host), Value::Int(port)] = rest else {
                        return Err("invalid TCP connect request".into());
                    };
                    let port = u16::try_from(*port).map_err(|_| "invalid TCP port")?;
                    if port == 0 {
                        return Err("invalid TCP port".into());
                    }
                    return self
                        .connect(*token, host, port, *restricted, permissions)
                        .await;
                }
                let socket = {
                    let mut sockets = self.0.lock().map_err(|_| "TCP provider lock failed")?;
                    let socket = sockets.get(token).ok_or("closed TCP provider connection")?;
                    if *restricted && !permitted(socket, &policy(permissions)?) {
                        let socket = sockets
                            .remove(token)
                            .ok_or("closed TCP provider connection")?;
                        let _ = socket.shutdown(Shutdown::Both);
                        return Err("resolved TCP destination not permitted".into());
                    }
                    if op == NetOp::TcpClose {
                        if !rest.is_empty() {
                            return Err("invalid TCP close request".into());
                        }
                        let socket = sockets
                            .remove(token)
                            .ok_or("closed TCP provider connection")?;
                        let _ = socket.shutdown(Shutdown::Both);
                        return Ok(Value::Bool(true));
                    }
                    socket.try_clone().map_err(socket_error)?
                };
                match (op, rest) {
                    (NetOp::TcpLocalAddress, []) => {
                        Value::text(&socket.local_addr().map_err(socket_error)?.to_string())
                    }
                    (NetOp::TcpRemoteAddress, []) => {
                        Value::text(&socket.peer_addr().map_err(socket_error)?.to_string())
                    }
                    (NetOp::TcpShutdown, [Value::String(direction)]) => {
                        let how = match direction.as_ref() {
                            "read" => Shutdown::Read,
                            "write" => Shutdown::Write,
                            "both" => Shutdown::Both,
                            _ => return Err("invalid TCP shutdown direction".into()),
                        };
                        socket.shutdown(how).map_err(socket_error)?;
                        Ok(Value::Bool(true))
                    }
                    (NetOp::TcpSend, [Value::Sequence(_, bytes)]) => {
                        let bytes = bytes
                            .iter()
                            .map(|v| match v {
                                Value::Byte(n) => Ok(*n),
                                _ => Err("invalid TCP byte".to_owned()),
                            })
                            .collect::<Result<Vec<_>>>()?;
                        if bytes.is_empty() {
                            return Ok(Value::Int(0));
                        }
                        // Each request uses the existing worker runtime; the persistent
                        // descriptor is a nonblocking OS socket owned by this host.
                        let socket =
                            tokio::net::TcpStream::from_std(socket).map_err(socket_error)?;
                        let n = tokio::time::timeout(TIMEOUT, async {
                            loop {
                                socket.writable().await.map_err(socket_error)?;
                                match socket.try_write(&bytes) {
                                    Ok(n) => return Ok(n),
                                    Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
                                    Err(e) => return Err(socket_error(e)),
                                }
                            }
                        })
                        .await
                        .map_err(|_| "TCP send timed out")??;
                        Ok(Value::Int(n as i64))
                    }
                    (NetOp::TcpReceive, [Value::Int(max)])
                        if (1..=nexa::limits::FORMAT_COUNT as i64).contains(max) =>
                    {
                        let socket =
                            tokio::net::TcpStream::from_std(socket).map_err(socket_error)?;
                        let mut bytes = vec![0; *max as usize];
                        let n = tokio::time::timeout(TIMEOUT, async {
                            loop {
                                socket.readable().await.map_err(socket_error)?;
                                match socket.try_read(&mut bytes) {
                                    Ok(n) => return Ok(n),
                                    Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
                                    Err(e) => return Err(socket_error(e)),
                                }
                            }
                        })
                        .await
                        .map_err(|_| "TCP receive timed out")??;
                        bytes.truncate(n);
                        Value::make(
                            Type::Slice(Arc::new(Type::Byte)),
                            bytes.into_iter().map(Value::Byte).collect(),
                        )
                    }
                    _ => Err("invalid TCP provider request".into()),
                }
            }
        }

        #[cfg(test)]
        mod tests {
            use super::*;
            use std::{
                io::{Read, Write},
                net::TcpListener,
            };
            #[test]
            fn tcp_client_binary_exchange_and_close() {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                let worker = thread::spawn(move || {
                    let (mut socket, _) = listener.accept().unwrap();
                    socket
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut input = [0; 3];
                    socket.read_exact(&mut input).unwrap();
                    assert_eq!(input, [0, 1, 255]);
                    socket.write_all(&[7]).unwrap();
                    let mut end = [0];
                    assert_eq!(socket.read(&mut end).unwrap(), 0);
                });
                let grants = [format!("tcp://127.0.0.1:{port}")];
                let sockets = Sockets::default();
                let rt = runtime().unwrap();
                let call = |op, tail: Vec<Value>| {
                    let mut args = vec![Value::Bool(true), Value::Bool(false), Value::Int(1)];
                    args.extend(tail);
                    rt.block_on(sockets.service(op, &args, &grants))
                };
                assert_eq!(
                    call(
                        NetOp::TcpConnect,
                        vec![
                            Value::text("127.0.0.1").unwrap(),
                            Value::Int(i64::from(port))
                        ]
                    )
                    .unwrap(),
                    Value::make(
                        NetOp::TcpConnect.wire_result().unwrap(),
                        vec![Value::Int(1), Value::text("127.0.0.1").unwrap()]
                    )
                    .unwrap()
                );
                let ty = Type::Slice(Arc::new(Type::Byte));
                let mut bytes = vec![Value::Byte(0), Value::Byte(1), Value::Byte(255)];
                while !bytes.is_empty() {
                    let Value::Int(n) = call(
                        NetOp::TcpSend,
                        vec![Value::make(ty.clone(), bytes.clone()).unwrap()],
                    )
                    .unwrap() else {
                        panic!("expected send count")
                    };
                    assert!(n > 0);
                    bytes.drain(..n as usize);
                }
                assert_eq!(
                    call(NetOp::TcpReceive, vec![Value::Int(3)]).unwrap(),
                    Value::make(ty, vec![Value::Byte(7)]).unwrap()
                );
                assert_eq!(call(NetOp::TcpClose, vec![]).unwrap(), Value::Bool(true));
                assert!(call(NetOp::TcpRemoteAddress, vec![]).is_err());
                worker.join().unwrap();
            }
        }
    }
    #[cfg(any(feature = "without-tcp", feature = "without-reference"))]
    mod tcp {
        use super::*;
        #[derive(Clone, Default)]
        pub(super) struct Sockets;
        impl Sockets {
            pub(super) fn prune(&self, _: &Vm) {}
            pub(super) fn close_all(&self) {}
        }
    }

    #[cfg(not(any(feature = "without-udp", feature = "without-reference")))]
    mod udp {
        use super::*;
        use nexa::{network::Network, Type};
        use std::{
            collections::BTreeMap,
            net::UdpSocket,
            sync::{Arc, Mutex},
        };
        #[derive(Clone, Default)]
        pub(super) struct Sockets(Arc<Mutex<BTreeMap<i64, UdpSocket>>>);
        fn policy(permissions: &[String]) -> Result<Network> {
            let mut policy = Network::default();
            for rule in permissions {
                policy.allow(rule)?;
            }
            Ok(policy)
        }
        fn permitted(socket: &UdpSocket, policy: &Network) -> bool {
            socket
                .peer_addr()
                .is_ok_and(|a| policy.permits_address("udp", a.ip(), a.port()))
        }
        fn socket_error(e: std::io::Error) -> String {
            format!("UDP transport: {e}")
        }
        impl Sockets {
            pub(super) fn prune(&self, vm: &Vm) {
                let live: BTreeMap<_, _> = vm.live_udp_connections().into_iter().collect();
                let policy = policy(&vm.list_network_permissions());
                let mut sockets = self.0.lock().unwrap_or_else(|e| e.into_inner());
                sockets.retain(|token, socket| {
                    live.get(token).is_some_and(|restricted| {
                        !*restricted || policy.as_ref().is_ok_and(|p| permitted(socket, p))
                    })
                });
            }
            pub(super) fn close_all(&self) {
                self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
            }
            async fn connect(
                &self,
                token: i64,
                host: &str,
                port: u16,
                restricted: bool,
                permissions: &[String],
            ) -> Result<Value> {
                let policy = policy(permissions)?;
                let socket = tokio::time::timeout(TIMEOUT, async {
                    let addresses = tokio::net::lookup_host((host, port))
                        .await
                        .map_err(socket_error)?;
                    for address in addresses {
                        if restricted
                            && !policy.permits_address("udp", address.ip(), address.port())
                        {
                            continue;
                        }
                        let local = if address.is_ipv4() {
                            "0.0.0.0:0"
                        } else {
                            "[::]:0"
                        };
                        if let Ok(socket) = tokio::net::UdpSocket::bind(local).await {
                            if socket.connect(address).await.is_ok() {
                                return Ok(socket);
                            }
                        }
                    }
                    Err::<tokio::net::UdpSocket, String>(
                        "UDP destination not permitted or connect failed".into(),
                    )
                })
                .await
                .map_err(|_| "UDP connect timed out")??;
                let socket = socket.into_std().map_err(socket_error)?;
                let peer =
                    Value::text(&socket.peer_addr().map_err(socket_error)?.ip().to_string())?;
                let reply = Value::make(
                    NetOp::UdpConnect
                        .wire_result()
                        .ok_or("missing UDP result type")?,
                    vec![Value::Int(token), peer],
                )?;
                let mut sockets = self.0.lock().map_err(|_| "UDP provider lock failed")?;
                if sockets.contains_key(&token) {
                    return Err("duplicate UDP provider token".into());
                }
                sockets.insert(token, socket);
                Ok(reply)
            }
            pub(super) async fn service(
                &self,
                op: NetOp,
                args: &[Value],
                permissions: &[String],
            ) -> Result<Value> {
                let [Value::Bool(restricted), Value::Bool(_), Value::Int(token), rest @ ..] = args
                else {
                    return Err("invalid UDP provider request".into());
                };
                if *token <= 0 {
                    return Err("invalid UDP provider token".into());
                }
                if op == NetOp::UdpConnect {
                    let [Value::String(host), Value::Int(port)] = rest else {
                        return Err("invalid UDP connect request".into());
                    };
                    let port = u16::try_from(*port).map_err(|_| "invalid UDP port")?;
                    if port == 0 {
                        return Err("invalid UDP port".into());
                    }
                    return self
                        .connect(*token, host, port, *restricted, permissions)
                        .await;
                }
                let socket = {
                    let mut sockets = self.0.lock().map_err(|_| "UDP provider lock failed")?;
                    let socket = sockets.get(token).ok_or("closed UDP provider socket")?;
                    if *restricted && !permitted(socket, &policy(permissions)?) {
                        sockets.remove(token);
                        return Err("resolved UDP destination not permitted".into());
                    }
                    if op == NetOp::UdpClose {
                        if !rest.is_empty() {
                            return Err("invalid UDP close request".into());
                        }
                        sockets.remove(token);
                        return Ok(Value::Bool(true));
                    }
                    socket.try_clone().map_err(socket_error)?
                };
                match (op, rest) {
                    (NetOp::UdpLocalAddress, []) => {
                        Value::text(&socket.local_addr().map_err(socket_error)?.to_string())
                    }
                    (NetOp::UdpRemoteAddress, []) => {
                        Value::text(&socket.peer_addr().map_err(socket_error)?.to_string())
                    }
                    (NetOp::UdpSend, [Value::Sequence(_, bytes)]) => {
                        let bytes = bytes
                            .iter()
                            .map(|v| match v {
                                Value::Byte(n) => Ok(*n),
                                _ => Err("invalid UDP byte".to_owned()),
                            })
                            .collect::<Result<Vec<_>>>()?;
                        let socket =
                            tokio::net::UdpSocket::from_std(socket).map_err(socket_error)?;
                        let n = tokio::time::timeout(TIMEOUT, socket.send(&bytes))
                            .await
                            .map_err(|_| "UDP send timed out")?
                            .map_err(socket_error)?;
                        if n != bytes.len() {
                            return Err("partial UDP datagram send".into());
                        }
                        Ok(Value::Int(n as i64))
                    }
                    (NetOp::UdpReceive, [Value::Int(max)])
                        if (1..=nexa::limits::FORMAT_COUNT as i64).contains(max) =>
                    {
                        let socket =
                            tokio::net::UdpSocket::from_std(socket).map_err(socket_error)?;
                        // A spare byte distinguishes an oversized datagram from an exact fit.
                        let mut bytes = vec![0; *max as usize + 1];
                        let n = tokio::time::timeout(TIMEOUT, socket.recv(&mut bytes))
                            .await
                            .map_err(|_| "UDP receive timed out")?
                            .map_err(socket_error)?;
                        if n > *max as usize {
                            return Err("UDP datagram exceeds requested length".into());
                        }
                        bytes.truncate(n);
                        Value::make(
                            Type::Slice(Arc::new(Type::Byte)),
                            bytes.into_iter().map(Value::Byte).collect(),
                        )
                    }
                    _ => Err("invalid UDP provider request".into()),
                }
            }
        }
        #[cfg(test)]
        mod tests {
            use super::*;
            #[test]
            fn udp_client_datagrams_and_close() {
                let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let port = peer.local_addr().unwrap().port();
                let worker = thread::spawn(move || {
                    let mut buf = [0; 8];
                    let (n, from) = peer.recv_from(&mut buf).unwrap();
                    assert_eq!(&buf[..n], &[0, 1, 255]);
                    peer.send_to(&[1, 2, 3], from).unwrap();
                    peer.send_to(&[], from).unwrap();
                });
                let grants = [format!("udp://127.0.0.1:{port}")];
                let sockets = Sockets::default();
                let rt = runtime().unwrap();
                let call = |op, tail: Vec<Value>| {
                    let mut args = vec![Value::Bool(true), Value::Bool(false), Value::Int(1)];
                    args.extend(tail);
                    rt.block_on(sockets.service(op, &args, &grants))
                };
                call(
                    NetOp::UdpConnect,
                    vec![
                        Value::text("127.0.0.1").unwrap(),
                        Value::Int(i64::from(port)),
                    ],
                )
                .unwrap();
                let ty = Type::Slice(Arc::new(Type::Byte));
                assert_eq!(
                    call(
                        NetOp::UdpSend,
                        vec![Value::make(
                            ty.clone(),
                            vec![Value::Byte(0), Value::Byte(1), Value::Byte(255)]
                        )
                        .unwrap()]
                    )
                    .unwrap(),
                    Value::Int(3)
                );
                assert!(call(NetOp::UdpReceive, vec![Value::Int(2)]).is_err());
                assert_eq!(
                    call(NetOp::UdpReceive, vec![Value::Int(2)]).unwrap(),
                    Value::make(ty, vec![]).unwrap()
                );
                assert_eq!(call(NetOp::UdpClose, vec![]).unwrap(), Value::Bool(true));
                assert!(call(NetOp::UdpRemoteAddress, vec![]).is_err());
                worker.join().unwrap();
            }
        }
    }
    #[cfg(any(feature = "without-udp", feature = "without-reference"))]
    mod udp {
        use super::*;
        #[derive(Clone, Default)]
        pub(super) struct Sockets;
        impl Sockets {
            pub(super) fn prune(&self, _: &Vm) {}
            pub(super) fn close_all(&self) {}
        }
    }

    #[cfg(all(test, not(feature = "without-dns")))]
    mod driver_tests {
        use super::*;
        use nexa::{
            binary, linker::Program, vm::Limits, Function, Id, Import, Language, Module, Op,
            Signature, Type,
        };
        #[test]
        fn native_dns_sync_and_awaited_driver() {
            let op = NetOp::DnsResolve;
            let entry = Id::symbol("fn", "ResolveAsync");
            let import = Id::symbol("stdlib-import:std/dns:Resolve", "async");
            let sync_entry = Id::symbol("fn", "ResolveSync");
            let sync_import = Id::symbol("stdlib-import:std/dns:Resolve", "");
            let module = Module {
                language: Language::PlusPlus,
                library: false,
                identity: None,
                library_version: None,
                dependency_versions: Default::default(),
                dependencies: vec![],
                function_exports: vec![],
                type_exports: vec![],
                type_imports: vec![],
                execution: Default::default(),
                hosts: vec![],
                states: vec![],
                ui: None,
                imports: vec![
                    Import {
                        id: import,
                        target: op.id(),
                        asynchronous: true,
                        alias: op.path().into(),
                        symbol: op.name().into(),
                        symbol_version: None,
                        signature: op.signature(),
                    },
                    Import {
                        id: sync_import,
                        target: op.id(),
                        asynchronous: false,
                        alias: op.path().into(),
                        symbol: op.name().into(),
                        symbol_version: None,
                        signature: op.signature(),
                    },
                ],
                functions: vec![
                    Function {
                        id: Id::symbol("fn", "Main"),
                        name: "Main".into(),
                        exported: true,
                        owner: None,
                        asynchronous: false,
                        signature: Signature {
                            args: vec![],
                            result: None,
                        },
                        locals: vec![],
                        code: vec![Op::Return],
                    },
                    Function {
                        id: entry,
                        name: "ResolveAsync".into(),
                        exported: true,
                        owner: None,
                        asynchronous: true,
                        signature: op.signature(),
                        locals: vec![Type::String],
                        code: vec![Op::LoadLocal(0), Op::AwaitImport(import), Op::Return],
                    },
                    Function {
                        id: sync_entry,
                        name: "ResolveSync".into(),
                        exported: true,
                        owner: None,
                        asynchronous: false,
                        signature: op.signature(),
                        locals: vec![Type::String],
                        code: vec![Op::LoadLocal(0), Op::CallImport(sync_import), Op::Return],
                    },
                ],
            };
            let mut vm = Vm::new(
                Program::link(&binary::nxbf::encode_module(&module).unwrap(), &[]).unwrap(),
                Limits::default(),
            )
            .unwrap();
            register(&mut vm).unwrap();
            vm.allow_connection("dns://127.0.0.1:53").unwrap();
            let ip = Value::text("127.0.0.1").unwrap();
            let expected = Execution::Completed(Some(
                Value::make(op.signature().result.unwrap(), vec![ip.clone()]).unwrap(),
            ));
            let mut driver = Driver::default();
            let Execution::AwaitingHost(request) = vm.start(sync_entry, &[ip.clone()]).unwrap()
            else {
                panic!("expected DNS request")
            };
            assert_eq!(
                driver.start(&mut vm, &request).unwrap(),
                Some(expected.clone())
            );
            let Execution::AwaitingHost(request) = vm.start(entry, &[ip.clone()]).unwrap() else {
                panic!("expected awaited DNS request")
            };
            assert!(driver.start(&mut vm, &request).unwrap().is_none());
            assert!(vm.can_resume_network(request.sequence));
            assert!(vm.can_poll());
            let start = std::time::Instant::now();
            loop {
                if let Some(result) = driver.poll(&mut vm).unwrap() {
                    assert_eq!(result, expected);
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(5),
                    "native DNS test timed out"
                );
                thread::sleep(Duration::from_millis(5));
            }
            let Execution::AwaitingHost(request) = vm.start(entry, &[ip]).unwrap() else {
                panic!("expected awaited DNS request")
            };
            assert!(driver.start(&mut vm, &request).unwrap().is_none());
            vm.revoke_connection("dns://127.0.0.1:53").unwrap();
            driver.prune(&vm);
            assert!(!driver.has_pending());
            assert!(!vm.network_request_active(request.sequence));
            assert!(driver.poll(&mut vm).unwrap().is_none());
        }
    }

    #[cfg(not(any(feature = "without-network", feature = "without-fetch")))]
    mod fetch {
        use super::*;
        use nexa::limits::MAX_COLLECTION as MAX_BODY;
        use nexa::Type;
        use reqwest::{
            header::{HeaderMap, HeaderName, HeaderValue, LOCATION},
            Client, Method, Url,
        };
        use std::{net::IpAddr, sync::Arc};

        fn target(url: &str) -> Result<Url> {
            let parsed = Url::parse(url).map_err(|_| "invalid HTTP target")?;
            if !matches!(parsed.scheme(), "http" | "https")
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.fragment().is_some()
            {
                return Err("invalid HTTP target".into());
            }
            parsed.host_str().ok_or("missing HTTP host")?;
            Ok(parsed)
        }
        async fn verified_addresses(
            url: &Url,
            permissions: &[String],
        ) -> Result<Vec<std::net::SocketAddr>> {
            let mut policy = nexa::network::Network::default();
            for grant in permissions {
                policy.allow(grant)?;
            }
            let host = url.host_str().ok_or("missing HTTP host")?;
            let port = url.port_or_known_default().ok_or("missing HTTP port")?;
            let addrs = if let Ok(ip) = host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<IpAddr>()
            {
                vec![std::net::SocketAddr::new(ip, port)]
            } else {
                tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((host, port)))
                    .await
                    .map_err(|_| "DNS resolution timed out")?
                    .map_err(|_| "DNS resolution failed")?
                    .collect()
            };
            let allowed: Vec<_> = addrs
                .into_iter()
                .filter(|a| policy.permits_address(url.scheme(), a.ip(), port))
                .collect();
            if allowed.is_empty() {
                return Err("resolved HTTP destination not permitted".into());
            }
            Ok(allowed)
        }
        fn request_headers(entries: &[(Value, Value)]) -> Result<HeaderMap> {
            let mut headers = HeaderMap::new();
            for (key, value) in entries {
                let (Value::String(key), Value::String(value)) = (key, value) else {
                    return Err("invalid HTTP header".into());
                };
                let name = HeaderName::from_bytes(key.as_bytes())
                    .map_err(|_| "invalid HTTP header name")?;
                // The transport, not guest headers, owns destination and framing.
                if matches!(
                    name.as_str(),
                    "host"
                        | "content-length"
                        | "transfer-encoding"
                        | "connection"
                        | "upgrade"
                        | "proxy-authorization"
                        | "proxy-connection"
                        | "te"
                        | "trailer"
                        | "expect"
                ) {
                    return Err("transport-controlled HTTP header".into());
                }
                let value =
                    HeaderValue::from_str(value).map_err(|_| "invalid HTTP header value")?;
                if headers.insert(name, value).is_some() {
                    return Err("duplicate HTTP header".into());
                }
            }
            Ok(headers)
        }
        async fn request(
            method: &str,
            url: &str,
            headers: HeaderMap,
            body: Vec<u8>,
            restricted: bool,
            permissions: &[String],
        ) -> Result<(u16, HeaderMap, Vec<u8>)> {
            if !matches!(
                method,
                "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
            ) {
                return Err("unsupported HTTP method".into());
            }
            if matches!(method, "GET" | "HEAD") && !body.is_empty() {
                return Err("HTTP method does not accept a body".into());
            }
            if body.len() > MAX_BODY {
                return Err("network request exceeds NXBC collection limit".into());
            }
            let url = target(url)?;
            let mut builder = Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(TIMEOUT)
                .timeout(TIMEOUT);
            if restricted {
                let addrs = verified_addresses(&url, permissions).await?;
                if let Some(domain) = url.domain() {
                    // Pin the transport to the approved numeric endpoints while retaining
                    // the original URL host for HTTP authority and TLS verification.
                    builder = builder.resolve_to_addrs(domain, &addrs);
                }
            }
            let client = builder
                .build()
                .map_err(|_| "HTTP client initialization failed")?;
            let mut request = client
                .request(
                    Method::from_bytes(method.as_bytes()).map_err(|_| "invalid HTTP method")?,
                    url,
                )
                .headers(headers);
            if !body.is_empty() {
                request = request.body(body);
            }
            let mut response = request.send().await.map_err(|_| "HTTP request failed")?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308)
                && response.headers().contains_key(LOCATION)
            {
                return Err("HTTP redirects are disabled".into());
            }
            let headers = response.headers().clone();
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| "HTTP response read failed")?
            {
                if chunk.len() > MAX_BODY - bytes.len() {
                    return Err("network response exceeds NXBC collection limit".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok((status, headers, bytes))
        }
        pub(super) async fn service(
            op: NetOp,
            args: &[Value],
            permissions: &[String],
        ) -> Result<Value> {
            match (op, args) {
                (
                    NetOp::FetchGetText,
                    [Value::Bool(restricted), Value::Bool(_), Value::String(url)],
                ) => {
                    let (status, _, bytes) = request(
                        "GET",
                        url,
                        HeaderMap::new(),
                        Vec::new(),
                        *restricted,
                        permissions,
                    )
                    .await?;
                    if !(200..300).contains(&status) {
                        return Err("HTTP request failed".into());
                    }
                    Value::text(
                        std::str::from_utf8(&bytes).map_err(|_| "invalid HTTP UTF-8 response")?,
                    )
                }
                (
                    NetOp::FetchRequest,
                    [Value::Bool(restricted), Value::Bool(_), Value::String(method), Value::String(url), Value::Map(_, entries), Value::Sequence(_, bytes)],
                ) => {
                    let body = bytes
                        .iter()
                        .map(|v| match v {
                            Value::Byte(n) => Ok(*n),
                            _ => Err("invalid HTTP body".to_owned()),
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let (status, headers, body) = request(
                        method,
                        url,
                        request_headers(entries)?,
                        body,
                        *restricted,
                        permissions,
                    )
                    .await?;
                    let mut fields = Vec::new();
                    for name in headers.keys() {
                        let all = headers.get_all(name);
                        let values = all
                            .iter()
                            .map(|v| v.to_str().map_err(|_| "invalid HTTP response header"))
                            .collect::<std::result::Result<Vec<_>, _>>()?;
                        fields.push(Value::text(name.as_str())?);
                        fields.push(Value::text(&values.join(", "))?);
                    }
                    let headers = Value::make(
                        Type::Map(Arc::new(Type::String), Arc::new(Type::String)),
                        fields,
                    )?;
                    let body = Value::make(
                        Type::Slice(Arc::new(Type::Byte)),
                        body.into_iter().map(Value::Byte).collect(),
                    )?;
                    Value::make(
                        op.signature().result.ok_or("missing HTTP result type")?,
                        vec![Value::Int(i64::from(status)), headers, body],
                    )
                }
                _ => Err("invalid HTTP provider request".into()),
            }
        }
        #[cfg(test)]
        mod tests {
            use super::*;
            use std::{
                io::{Read, Write},
                net::TcpListener,
            };
            fn serve(reply: Vec<u8>) -> (String, JoinHandle<()>) {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let url = format!("http://{}/", listener.local_addr().unwrap());
                let worker = thread::spawn(move || {
                    let (mut socket, _) = listener.accept().unwrap();
                    socket
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut input = Vec::new();
                    let mut byte = [0];
                    while !input.ends_with(b"\r\n\r\n") {
                        socket.read_exact(&mut byte).unwrap();
                        input.push(byte[0]);
                    }
                    let _ = socket.write_all(&reply);
                });
                (url, worker)
            }
            #[test]
            fn native_fetch_binary_request() {
                let (url, worker) = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nX-Nexa: yes\r\nConnection: close\r\n\r\n\x00\x01\xff".to_vec());
                let grant = url.trim_end_matches('/').to_owned();
                let args = [
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::text("GET").unwrap(),
                    Value::text(&url).unwrap(),
                    Value::make(
                        Type::Map(Arc::new(Type::String), Arc::new(Type::String)),
                        vec![],
                    )
                    .unwrap(),
                    Value::make(Type::Slice(Arc::new(Type::Byte)), vec![]).unwrap(),
                ];
                let result = runtime()
                    .unwrap()
                    .block_on(service(NetOp::FetchRequest, &args, &[grant]))
                    .unwrap();
                let Value::Tuple(_, fields) = result else {
                    panic!("expected HTTP tuple")
                };
                assert_eq!(fields[0], Value::Int(200));
                assert_eq!(
                    fields[2],
                    Value::make(
                        Type::Slice(Arc::new(Type::Byte)),
                        vec![Value::Byte(0), Value::Byte(1), Value::Byte(255)]
                    )
                    .unwrap()
                );
                worker.join().unwrap();
            }
            #[test]
            fn native_fetch_pins_restricted_domain_to_allowed_address() {
                let (url, worker) = serve(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_vec(),
                );
                let ip_grant = url.trim_end_matches('/').to_owned();
                let domain_url = url.replace("127.0.0.1", "localhost");
                let domain_grant = domain_url.trim_end_matches('/').to_owned();
                let rt = runtime().unwrap();
                let args = [
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::text(&domain_url).unwrap(),
                ];
                assert!(rt
                    .block_on(service(NetOp::FetchGetText, &args, &[domain_grant.clone()]))
                    .unwrap_err()
                    .contains("destination not permitted"));
                assert_eq!(
                    rt.block_on(service(
                        NetOp::FetchGetText,
                        &args,
                        &[domain_grant, ip_grant]
                    ))
                    .unwrap(),
                    Value::text("ok").unwrap()
                );
                worker.join().unwrap();
            }
            #[test]
            fn native_fetch_text_and_bounds() {
                let (url, worker) = serve(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nNexa"
                        .to_vec(),
                );
                let rt = runtime().unwrap();
                let grant = url.trim_end_matches('/').to_owned();
                let args = [
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::text(&url).unwrap(),
                ];
                assert_eq!(
                    rt.block_on(service(NetOp::FetchGetText, &args, &[grant]))
                        .unwrap(),
                    Value::text("Nexa").unwrap()
                );
                worker.join().unwrap();
                let (url, worker) = serve(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
                let grant = url.trim_end_matches('/').to_owned();
                let args = [
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::text(&url).unwrap(),
                ];
                assert!(rt
                    .block_on(service(NetOp::FetchGetText, &args, &[grant]))
                    .unwrap_err()
                    .contains("redirect"));
                worker.join().unwrap();
                let mut reply =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 65536\r\nConnection: close\r\n\r\n"
                        .to_vec();
                reply.extend(vec![b'x'; 65536]);
                let (url, worker) = serve(reply);
                let grant = url.trim_end_matches('/').to_owned();
                let args = [
                    Value::Bool(true),
                    Value::Bool(false),
                    Value::text(&url).unwrap(),
                ];
                assert!(rt
                    .block_on(service(NetOp::FetchGetText, &args, &[grant]))
                    .unwrap_err()
                    .contains("collection limit"));
                worker.join().unwrap();
                let url = target("http://127.0.0.1:8080/").unwrap();
                assert!(rt
                    .block_on(verified_addresses(&url, &["http://127.0.0.2:8080".into()]))
                    .is_err());
                assert_eq!(
                    rt.block_on(verified_addresses(
                        &url,
                        &["http://127.0.0.0/8:8080".into()]
                    ))
                    .unwrap(),
                    vec!["127.0.0.1:8080".parse::<std::net::SocketAddr>().unwrap()]
                );
            }
        }
    }
}

#[cfg(feature = "without-network")]
mod disabled {
    use super::super::execution_host::ExecutionHost;
    use nexa::{
        vm::{Execution, HostRequest, Vm},
        Result,
    };
    pub(crate) fn register(_: &mut Vm) -> Result<()> {
        Ok(())
    }
    #[derive(Default)]
    pub(crate) struct Driver;
    impl Driver {
        pub(crate) fn start(
            &mut self,
            _: &mut dyn ExecutionHost,
            _: &HostRequest,
        ) -> Result<Option<Execution>> {
            Err("network disabled by build profile".into())
        }
        pub(crate) fn has_pending(&self) -> bool {
            false
        }
        pub(crate) fn prune(&mut self, _: &Vm) {}
        pub(crate) fn poll(&mut self, _: &mut dyn ExecutionHost) -> Result<Option<Execution>> {
            Ok(None)
        }
    }
}
#[cfg(feature = "without-network")]
pub(super) use disabled::{register, Driver};
#[cfg(not(feature = "without-network"))]
pub(super) use enabled::{register, Driver};
