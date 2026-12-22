// Native client-initiated WebRTC. The persistent transport runtime belongs to the
// host driver, not to the VM or to an individual synchronous/awaited request.
use super::*;
use nexa::Type;
use std::{collections::{BTreeMap, BTreeSet, VecDeque}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use ::webrtc::{
    api::{APIBuilder, setting_engine::SettingEngine},
    data::data_channel::DataChannel,
    data_channel::{RTCDataChannel, data_channel_state::RTCDataChannelState},
    peer_connection::{RTCPeerConnection, configuration::RTCConfiguration,
        peer_connection_state::RTCPeerConnectionState, sdp::session_description::RTCSessionDescription},
};

use nexa::limits::{NETWORK_MESSAGE_BYTES, NETWORK_QUEUE_ENTRIES};
/// The largest message of a peer that announces no other size.
const LIMIT: usize = 65_535;

fn error(e: impl std::fmt::Display) -> String { format!("WebRTC transport: {e}") }

#[derive(Default)]
struct Phase { offered: bool, answered: bool }
struct Peer { pc: RTCPeerConnection, phase: AsyncMutex<Phase>, closed: AtomicBool }
#[derive(Default)]
struct Inbox { raw: Option<Arc<DataChannel>>, queue: VecDeque<Vec<u8>>, size: usize }
struct Channel {
    parent: i64,
    dc: Arc<RTCDataChannel>,
    closed: AtomicBool,
    inbox: Mutex<Inbox>,
    wake: Notify,
    send_gate: AsyncMutex<()>,
    receive_gate: AsyncMutex<()>,
}
impl Channel {
    fn mark_closed(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let mut inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
        inbox.queue.clear(); inbox.size = 0;
        self.wake.notify_one();
    }
    async fn close(&self) -> Result<()> {
        self.mark_closed();
        self.dc.close().await.map_err(error)
    }
    async fn raw(&self) -> Result<Arc<DataChannel>> {
        loop {
            if self.closed.load(Ordering::SeqCst) || matches!(self.dc.ready_state(), RTCDataChannelState::Closing | RTCDataChannelState::Closed) { return Err("closed WebRTC channel".into()); }
            if let Some(raw) = self.inbox.lock().map_err(|_| "WebRTC inbox lock failed")?.raw.clone() { return Ok(raw); }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    async fn read_loop(self: Arc<Self>, raw: Arc<DataChannel>) {
        // A detached channel preserves complete messages above the callback API's
        // 16 KiB receive limit. The extra byte detects oversized messages.
        let mut buffer = vec![0u8; LIMIT + 1];
        loop {
            if self.closed.load(Ordering::SeqCst) { break; }
            let before = raw.messages_received();
            let Ok((n, is_text)) = raw.read_data_channel(&mut buffer).await else { break; };
            // The library returns (0,false) for both EOF and empty binary data;
            // its message counter changes only for the latter.
            if is_text || n > LIMIT || (n == 0 && raw.messages_received() == before) { break; }
            let accepted = {
                let mut inbox = self.inbox.lock().unwrap_or_else(|e| e.into_inner());
                if self.closed.load(Ordering::SeqCst) || inbox.size + n > NETWORK_MESSAGE_BYTES || inbox.queue.len() >= NETWORK_QUEUE_ENTRIES { false }
                else { inbox.queue.push_back(buffer[..n].to_vec()); inbox.size += n; true }
            };
            if !accepted { break; }
            self.wake.notify_one();
        }
        let _ = self.close().await;
    }
}

#[derive(Default)]
struct Entries {
    live: BTreeSet<i64>,
    peers: BTreeMap<i64, Arc<Peer>>,
    channels: BTreeMap<i64, Arc<Channel>>,
    stopped: bool,
}
#[derive(Default)]
struct Removed { peers: Vec<Arc<Peer>>, channels: Vec<Arc<Channel>> }
impl Removed {
    fn is_empty(&self) -> bool { self.peers.is_empty() && self.channels.is_empty() }
    async fn close(self) {
        // Each revoked transport is closed independently. One pending close
        // must not delay the start of cleanup for other revoked resources.
        let mut jobs = tokio::task::JoinSet::new();
        for peer in self.peers { jobs.spawn(async move { let _ = peer.pc.close().await; }); }
        for channel in self.channels { jobs.spawn(async move { let _ = channel.close().await; }); }
        while jobs.join_next().await.is_some() {}
    }
}
impl Entries {
    fn reserve(&self, token: i64) -> Result<()> {
        if self.stopped || !self.live.contains(&token) { return Err("WebRTC request revoked".into()); }
        if token <= 0 || self.peers.contains_key(&token) || self.channels.contains_key(&token) { return Err("WebRTC duplicate token".into()); }
        Ok(())
    }
    fn peer(&self, token: i64) -> Result<Arc<Peer>> {
        if self.stopped || !self.live.contains(&token) { return Err("WebRTC peer revoked".into()); }
        self.peers.get(&token).filter(|p| !p.closed.load(Ordering::SeqCst)).cloned().ok_or_else(|| "closed WebRTC peer".into())
    }
    fn channel(&self, token: i64) -> Result<Arc<Channel>> {
        if self.stopped || !self.live.contains(&token) { return Err("WebRTC channel revoked".into()); }
        let channel = self.channels.get(&token).ok_or("closed WebRTC channel")?;
        self.peer(channel.parent)?;
        Ok(channel.clone())
    }
    fn remove(&mut self, token: i64, removed: &mut Removed) {
        if let Some(peer) = self.peers.remove(&token) {
            peer.closed.store(true, Ordering::SeqCst);
            let children: Vec<_> = self.channels.iter().filter(|(_, c)| c.parent == token).map(|(id, _)| *id).collect();
            for id in children { self.remove(id, removed); }
            removed.peers.push(peer);
        }
        if let Some(channel) = self.channels.remove(&token) { channel.mark_closed(); removed.channels.push(channel); }
    }
    fn prune(&mut self) -> Removed {
        let dead: Vec<_> = self.peers.keys().chain(self.channels.keys()).filter(|id| !self.live.contains(*id)).copied().collect();
        let mut removed = Removed::default();
        for id in dead { self.remove(id, &mut removed); }
        removed
    }
}

type State = Arc<Mutex<Entries>>;
fn remove(state: &State, token: i64) -> Removed {
    let mut removed = Removed::default();
    state.lock().unwrap_or_else(|e| e.into_inner()).remove(token, &mut removed);
    removed
}
fn release(state: &State, token: i64) {
    let removed = remove(state, token);
    if !removed.is_empty() {
        tokio::spawn(async move { let _ = tokio::time::timeout(TIMEOUT, removed.close()).await; });
    }
}

struct Worker { handle: tokio::runtime::Handle, stop: Option<oneshot::Sender<()>>, thread: Option<JoinHandle<()>> }
impl Worker {
    fn start(state: State) -> Result<Self> {
        let (ready, rx) = mpsc::sync_channel(1);
        let (stop, stopped) = oneshot::channel();
        let thread = thread::Builder::new().name("nexa-webrtc".into()).spawn(move || {
            let rt = match runtime() { Ok(rt) => rt, Err(e) => { let _ = ready.send(Err(e)); return; } };
            if ready.send(Ok(rt.handle().clone())).is_err() { return; }
            rt.block_on(async {
                let _ = stopped.await;
                let removed = {
                    let mut entries = state.lock().unwrap_or_else(|e| e.into_inner());
                    entries.stopped = true; entries.live.clear(); entries.prune()
                };
                let _ = tokio::time::timeout(TIMEOUT, removed.close()).await;
            });
            rt.shutdown_timeout(TIMEOUT);
        }).map_err(error)?;
        let handle = rx.recv().map_err(error)??;
        Ok(Self { handle, stop: Some(stop), thread: Some(thread) })
    }
    fn shutdown(&mut self) {
        if let Some(stop) = self.stop.take() { let _ = stop.send(()); }
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}
impl Drop for Worker { fn drop(&mut self) { self.shutdown(); } }
#[derive(Default)]
struct Inner { state: State, worker: Mutex<Option<Worker>> }
#[derive(Clone, Default)]
pub(super) struct Sockets(Arc<Inner>);
impl Sockets {
    fn handle(&self) -> Result<tokio::runtime::Handle> {
        let mut worker = self.0.worker.lock().map_err(|_| "WebRTC worker lock failed")?;
        if self.0.state.lock().map_err(|_| "WebRTC provider lock failed")?.stopped { return Err("WebRTC provider stopped".into()); }
        if worker.is_none() { *worker = Some(Worker::start(self.0.state.clone())?); }
        Ok(worker.as_ref().ok_or("WebRTC worker unavailable")?.handle.clone())
    }
    pub(super) fn prune(&self, vm: &Vm) {
        let live = vm.live_webrtc_connections().into_iter().filter(|(_, restricted)| !restricted).map(|(token, _)| token).collect();
        self.retain(live);
    }
    fn retain(&self, live: BTreeSet<i64>) {
        let removed = {
            let mut entries = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            if entries.stopped { return; }
            entries.live = live; entries.prune()
        };
        if !removed.is_empty() {
            if let Some(worker) = self.0.worker.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                worker.handle.spawn(async move { let _ = tokio::time::timeout(TIMEOUT, removed.close()).await; });
            }
        }
    }
    pub(super) fn close_all(&self) {
        let mut worker = self.0.worker.lock().unwrap_or_else(|e| e.into_inner());
        { let mut entries = self.0.state.lock().unwrap_or_else(|e| e.into_inner()); entries.stopped = true; entries.live.clear(); }
        if let Some(mut worker) = worker.take() { worker.shutdown(); }
    }
    pub(super) async fn service(&self, op: NetOp, args: &[Value]) -> Result<Value> {
        let [Value::Bool(restricted), Value::Bool(_), Value::Int(token), ..] = args else { return Err("invalid WebRTC provider request".into()); };
        if *restricted || !op.is_webrtc() || *token <= 0 { return Err("invalid or restricted WebRTC provider request".into()); }
        let token = *token;
        if !self.0.state.lock().map_err(|_| "WebRTC provider lock failed")?.live.contains(&token) { return Err("WebRTC request revoked".into()); }
        let args = args.to_vec();
        let state = self.0.state.clone();
        let (mut tx, rx) = oneshot::channel();
        self.handle()?.spawn(async move {
            let result = tokio::select! {
                biased;
                _ = tx.closed() => { release(&state, token); return; },
                result = tokio::time::timeout(TIMEOUT, dispatch(&state, op, token, &args[3..])) => result.unwrap_or_else(|_| Err("WebRTC operation timed out".into())),
            };
            // A cancelled or failed transport may have changed its protocol state.
            // Fail closed rather than continue using an ambiguous negotiation/stream.
            if result.is_err() { release(&state, token); }
            if tx.send(result).is_err() { release(&state, token); }
        });
        rx.await.map_err(|_| "WebRTC worker terminated".to_owned())?
    }
}

fn peer_reply(op: NetOp, token: i64) -> Result<Value> {
    Value::make(op.wire_result().ok_or("missing WebRTC reply type")?, vec![Value::Int(token), Value::text("")?])
}
async fn new_peer() -> Result<RTCPeerConnection> {
    let mut settings = SettingEngine::default();
    settings.detach_data_channels();
    #[cfg(test)]
    settings.set_include_loopback_candidate(true);
    // No implicit external STUN/TURN service or media tracks are configured.
    APIBuilder::new().with_setting_engine(settings).build().new_peer_connection(RTCConfiguration::default()).await.map_err(error)
}

async fn dispatch(state: &State, op: NetOp, token: i64, args: &[Value]) -> Result<Value> {
    match (op, args) {
        (NetOp::WebRtcCreatePeer, []) => {
            state.lock().map_err(|_| "WebRTC provider lock failed")?.reserve(token)?;
            let pc = new_peer().await?;
            pc.on_data_channel(Box::new(|dc| Box::pin(async move {
                // Reject remotely initiated channels; only guest-opened channels exist.
                tokio::spawn(async move { let _ = dc.close().await; });
            })));
            let weak = Arc::downgrade(state);
            pc.on_peer_connection_state_change(Box::new(move |status| {
                let weak = weak.clone();
                Box::pin(async move {
                    if matches!(status, RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed) {
                        if let Some(state) = weak.upgrade() { release(&state, token); }
                    }
                })
            }));
            let peer = Arc::new(Peer { pc, phase: AsyncMutex::new(Phase::default()), closed: AtomicBool::new(false) });
            let inserted = {
                let mut entries = state.lock().map_err(|_| "WebRTC provider lock failed")?;
                if entries.reserve(token).is_ok() { entries.peers.insert(token, peer.clone()); true } else { false }
            };
            if !inserted { let _ = peer.pc.close().await; return Err("WebRTC peer creation revoked".into()); }
            peer_reply(op, token)
        },
        (NetOp::WebRtcOpenDataChannel, [Value::Int(parent), Value::String(label)]) => {
            let peer = {
                let entries = state.lock().map_err(|_| "WebRTC provider lock failed")?;
                entries.reserve(token)?; entries.peer(*parent)?
            };
            let phase = peer.phase.lock().await;
            if phase.offered || peer.closed.load(Ordering::SeqCst) { return Err("WebRTC channels must be created before the offer".into()); }
            let dc = peer.pc.create_data_channel(label, None).await.map_err(error)?;
            let channel = Arc::new(Channel { parent: *parent, dc, closed: AtomicBool::new(false), inbox: Mutex::new(Inbox::default()), wake: Notify::new(), send_gate: AsyncMutex::new(()), receive_gate: AsyncMutex::new(()) });
            let weak = Arc::downgrade(&channel);
            channel.dc.on_open(Box::new(move || Box::pin(async move {
                if let Some(channel) = weak.upgrade() {
                    match channel.dc.detach().await {
                        Ok(raw) => {
                            if channel.closed.load(Ordering::SeqCst) { let _ = raw.close().await; return; }
                            channel.inbox.lock().unwrap_or_else(|e| e.into_inner()).raw = Some(raw.clone());
                            tokio::spawn(channel.read_loop(raw));
                        },
                        Err(_) => { let _ = channel.close().await; },
                    }
                }
            })));
            let weak = Arc::downgrade(&channel);
            channel.dc.on_close(Box::new(move || { let weak = weak.clone(); Box::pin(async move { if let Some(channel) = weak.upgrade() { channel.mark_closed(); } }) }));
            let weak = Arc::downgrade(&channel);
            channel.dc.on_error(Box::new(move |_| { let weak = weak.clone(); Box::pin(async move { if let Some(channel) = weak.upgrade() { channel.mark_closed(); } }) }));
            let inserted = {
                let mut entries = state.lock().map_err(|_| "WebRTC provider lock failed")?;
                if entries.reserve(token).is_ok() && entries.peer(*parent).is_ok_and(|p| Arc::ptr_eq(&p, &peer)) { entries.channels.insert(token, channel.clone()); true } else { false }
            };
            if !inserted { let _ = channel.close().await; return Err("WebRTC channel creation revoked".into()); }
            peer_reply(op, token)
        },
        (NetOp::WebRtcCreateOffer, []) => {
            let peer = state.lock().map_err(|_| "WebRTC provider lock failed")?.peer(token)?;
            let mut phase = peer.phase.lock().await;
            let has_channel = state.lock().map_err(|_| "WebRTC provider lock failed")?.channels.values().any(|c| c.parent == token && !c.closed.load(Ordering::SeqCst));
            if phase.offered || !has_channel || peer.closed.load(Ordering::SeqCst) { return Err("WebRTC offer requires a new peer with a data channel".into()); }
            phase.offered = true;
            let offer = peer.pc.create_offer(None).await.map_err(error)?;
            let mut gathered = peer.pc.gathering_complete_promise().await;
            peer.pc.set_local_description(offer).await.map_err(error)?;
            let _ = gathered.recv().await;
            let sdp = peer.pc.local_description().await.ok_or("missing WebRTC offer")?.sdp;
            if peer.closed.load(Ordering::SeqCst) || sdp.is_empty() { return Err("invalid or revoked WebRTC offer".into()); }
            Value::text(&sdp)
        },
        (NetOp::WebRtcSetAnswer, [Value::String(sdp)]) if !sdp.is_empty() => {
            let peer = state.lock().map_err(|_| "WebRTC provider lock failed")?.peer(token)?;
            let mut phase = peer.phase.lock().await;
            if !phase.offered || phase.answered || peer.closed.load(Ordering::SeqCst) { return Err("unexpected WebRTC answer".into()); }
            let answer = RTCSessionDescription::answer(sdp.to_string()).map_err(error)?;
            peer.pc.set_remote_description(answer).await.map_err(error)?;
            if peer.closed.load(Ordering::SeqCst) { return Err("WebRTC peer closed".into()); }
            phase.answered = true;
            Ok(Value::Bool(true))
        },
        (NetOp::WebRtcSend, [Value::Sequence(_, bytes)]) => {
            let channel = state.lock().map_err(|_| "WebRTC provider lock failed")?.channel(token)?;
            let _gate = channel.send_gate.lock().await;
            let raw = channel.raw().await?;
            let bytes = bytes.iter().map(|v| match v { Value::Byte(n) => Ok(*n), _ => Err("invalid WebRTC byte".to_owned()) }).collect::<Result<Vec<_>>>()?;
            if channel.closed.load(Ordering::SeqCst) || raw.buffered_amount().saturating_add(bytes.len()) > NETWORK_MESSAGE_BYTES { return Err("WebRTC channel closed or send buffer limit".into()); }
            let expected = bytes.len();
            let n = raw.write(&bytes.into()).await.map_err(error)?;
            if n != expected || channel.closed.load(Ordering::SeqCst) { return Err("incomplete or revoked WebRTC send".into()); }
            Ok(Value::Int(n as i64))
        },
        (NetOp::WebRtcReceive, [Value::Int(max)]) if *max > 0 => {
            let channel = state.lock().map_err(|_| "WebRTC provider lock failed")?.channel(token)?;
            let _gate = channel.receive_gate.lock().await;
            channel.raw().await?;
            loop {
                if channel.closed.load(Ordering::SeqCst) { return Err("WebRTC channel closed".into()); }
                let message = {
                    let mut inbox = channel.inbox.lock().map_err(|_| "WebRTC inbox lock failed")?;
                    let message = inbox.queue.pop_front();
                    if let Some(bytes) = &message { inbox.size -= bytes.len(); }
                    message
                };
                if let Some(bytes) = message {
                    if bytes.len() > *max as usize || channel.closed.load(Ordering::SeqCst) { return Err("WebRTC message exceeds requested length or channel revoked".into()); }
                    return Value::make(Type::Slice(Arc::new(Type::Byte)), bytes.into_iter().map(Value::Byte).collect());
                }
                channel.wake.notified().await;
            }
        },
        (NetOp::WebRtcClosePeer, []) => {
            state.lock().map_err(|_| "WebRTC provider lock failed")?.peer(token)?;
            remove(state, token).close().await;
            Ok(Value::Bool(true))
        },
        (NetOp::WebRtcCloseChannel, []) => {
            state.lock().map_err(|_| "WebRTC provider lock failed")?.channel(token)?;
            remove(state, token).close().await;
            Ok(Value::Bool(true))
        },
        _ => Err("invalid WebRTC provider request".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(token: i64, awaited: bool, rest: Vec<Value>) -> Vec<Value> {
        let mut args = vec![Value::Bool(false), Value::Bool(awaited), Value::Int(token)];
        args.extend(rest); args
    }
    fn binary(bytes: &[u8]) -> Value {
        Value::make(Type::Slice(Arc::new(Type::Byte)), bytes.iter().copied().map(Value::Byte).collect()).unwrap()
    }

    #[test]
    fn native_webrtc_rejects_restricted_and_revoked_requests() {
        let sockets = Sockets::default();
        sockets.retain([1].into_iter().collect());
        let rt = runtime().unwrap();
        assert!(rt.block_on(sockets.service(NetOp::WebRtcCreatePeer, &[Value::Bool(true), Value::Bool(false), Value::Int(1)])).is_err());
        assert!(rt.block_on(sockets.service(NetOp::WebRtcCreatePeer, &request(2, false, vec![]))).is_err());
        assert!(sockets.0.worker.lock().unwrap().is_none());
    }

    #[test]
    fn native_webrtc_peer_revocation_removes_child() {
        let sockets = Sockets::default();
        sockets.retain([1, 2].into_iter().collect());
        let rt = runtime().unwrap();
        assert_eq!(rt.block_on(sockets.service(NetOp::WebRtcCreatePeer, &request(1, false, vec![]))).unwrap(), peer_reply(NetOp::WebRtcCreatePeer, 1).unwrap());
        assert_eq!(rt.block_on(sockets.service(NetOp::WebRtcOpenDataChannel, &request(2, true, vec![Value::Int(1), Value::text("data").unwrap()]))).unwrap(), peer_reply(NetOp::WebRtcOpenDataChannel, 2).unwrap());
        let peer = sockets.0.state.lock().unwrap().peer(1).unwrap();
        let channel = sockets.0.state.lock().unwrap().channel(2).unwrap();
        sockets.retain([2].into_iter().collect());
        assert!(peer.closed.load(Ordering::SeqCst));
        assert!(channel.closed.load(Ordering::SeqCst));
        assert!(sockets.0.state.lock().unwrap().channels.is_empty());
        assert!(rt.block_on(sockets.service(NetOp::WebRtcReceive, &request(2, true, vec![Value::Int(1)]))).is_err());
        sockets.close_all();
    }

    // The answering peer is only a local test fixture; no server or answering
    // interface is registered with the Nexa VM.
    #[test]
    fn native_webrtc_binary_exchange_across_requests() {
        let sockets = Sockets::default();
        sockets.retain([1, 2].into_iter().collect());
        let rt = runtime().unwrap();
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(60), async {
                let remote = new_peer().await.unwrap();
                remote.on_data_channel(Box::new(|dc| Box::pin(async move {
                    let weak = Arc::downgrade(&dc);
                    dc.on_open(Box::new(move || Box::pin(async move {
                        if let Some(dc) = weak.upgrade() {
                            let raw = dc.detach().await.unwrap();
                            tokio::spawn(async move {
                                let mut buffer = vec![0u8; LIMIT + 1];
                                loop {
                                    let before = raw.messages_received();
                                    let Ok((n, text)) = raw.read_data_channel(&mut buffer).await else { break; };
                                    if text || (n == 0 && raw.messages_received() == before) { break; }
                                    if raw.write(&buffer[..n].to_vec().into()).await.is_err() { break; }
                                }
                            });
                        }
                    })));
                })));
                sockets.service(NetOp::WebRtcCreatePeer, &request(1, false, vec![])).await.unwrap();
                sockets.service(NetOp::WebRtcOpenDataChannel, &request(2, true, vec![Value::Int(1), Value::text("binary").unwrap()])).await.unwrap();
                let Value::String(offer) = sockets.service(NetOp::WebRtcCreateOffer, &request(1, true, vec![])).await.unwrap() else { panic!("missing offer") };
                remote.set_remote_description(RTCSessionDescription::offer(offer.to_string()).unwrap()).await.unwrap();
                let answer = remote.create_answer(None).await.unwrap();
                let mut gathered = remote.gathering_complete_promise().await;
                remote.set_local_description(answer).await.unwrap();
                let _ = gathered.recv().await;
                let answer = remote.local_description().await.unwrap().sdp;
                assert_eq!(sockets.service(NetOp::WebRtcSetAnswer, &request(1, false, vec![Value::text(&answer).unwrap()])).await.unwrap(), Value::Bool(true));
                // Above the normal on_message callback's receive limit. Preserve
                // both byte values and the message boundary, including empties.
                let payload = binary(&vec![0xa5; 20000]);
                assert_eq!(sockets.service(NetOp::WebRtcSend, &request(2, false, vec![payload.clone()])).await.unwrap(), Value::Int(20000));
                assert_eq!(sockets.service(NetOp::WebRtcReceive, &request(2, true, vec![Value::Int(LIMIT as i64)])).await.unwrap(), payload);
                let empty = binary(&[]);
                assert_eq!(sockets.service(NetOp::WebRtcSend, &request(2, true, vec![empty.clone()])).await.unwrap(), Value::Int(0));
                assert_eq!(sockets.service(NetOp::WebRtcReceive, &request(2, false, vec![Value::Int(1)])).await.unwrap(), empty);
                assert_eq!(sockets.service(NetOp::WebRtcCloseChannel, &request(2, false, vec![])).await.unwrap(), Value::Bool(true));
                assert_eq!(sockets.service(NetOp::WebRtcClosePeer, &request(1, true, vec![])).await.unwrap(), Value::Bool(true));
                remote.close().await.unwrap();
            }).await.expect("native WebRTC exchange timed out");
        });
        sockets.close_all();
    }
}
