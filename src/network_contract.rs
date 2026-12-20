//! Stable provider contracts for client operations. No OS I/O here.
use crate::{Id, Signature, Type};
use std::sync::Arc;
const BASE: u128 = 0x4e45584153544400_0000000000005100;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u8)]
pub enum NetOp {
    FetchRequest,
    FetchGetText,
    DnsResolve,
    TcpConnect,
    TcpSend,
    TcpReceive,
    TcpShutdown,
    TcpClose,
    TcpLocalAddress,
    TcpRemoteAddress,
    UdpConnect,
    UdpSend,
    UdpReceive,
    UdpClose,
    UdpLocalAddress,
    UdpRemoteAddress,
    TlsConnect,
    TlsSend,
    TlsReceive,
    TlsClose,
    TlsLocalAddress,
    TlsRemoteAddress,
    WebSocketConnect,
    WebSocketSend,
    WebSocketReceive,
    WebSocketClose,
    WebSocketSendText,
    SshConnect,
    SshOpenChannel,
    SshSend,
    SshReceive,
    SshReceiveError,
    SshSendEof,
    SshExitStatus,
    SshCloseChannel,
    SshClose,
    WebRtcCreatePeer,
    WebRtcOpenDataChannel,
    WebRtcCreateOffer,
    WebRtcSetAnswer,
    WebRtcSend,
    WebRtcReceive,
    WebRtcCloseChannel,
    WebRtcClosePeer,
}
pub const OPERATIONS: [NetOp; 44] = [
    NetOp::FetchRequest,
    NetOp::FetchGetText,
    NetOp::DnsResolve,
    NetOp::TcpConnect,
    NetOp::TcpSend,
    NetOp::TcpReceive,
    NetOp::TcpShutdown,
    NetOp::TcpClose,
    NetOp::TcpLocalAddress,
    NetOp::TcpRemoteAddress,
    NetOp::UdpConnect,
    NetOp::UdpSend,
    NetOp::UdpReceive,
    NetOp::UdpClose,
    NetOp::UdpLocalAddress,
    NetOp::UdpRemoteAddress,
    NetOp::TlsConnect,
    NetOp::TlsSend,
    NetOp::TlsReceive,
    NetOp::TlsClose,
    NetOp::TlsLocalAddress,
    NetOp::TlsRemoteAddress,
    NetOp::WebSocketConnect,
    NetOp::WebSocketSend,
    NetOp::WebSocketReceive,
    NetOp::WebSocketClose,
    NetOp::WebSocketSendText,
    NetOp::SshConnect,
    NetOp::SshOpenChannel,
    NetOp::SshSend,
    NetOp::SshReceive,
    NetOp::SshReceiveError,
    NetOp::SshSendEof,
    NetOp::SshExitStatus,
    NetOp::SshCloseChannel,
    NetOp::SshClose,
    NetOp::WebRtcCreatePeer,
    NetOp::WebRtcOpenDataChannel,
    NetOp::WebRtcCreateOffer,
    NetOp::WebRtcSetAnswer,
    NetOp::WebRtcSend,
    NetOp::WebRtcReceive,
    NetOp::WebRtcCloseChannel,
    NetOp::WebRtcClosePeer,
];
impl NetOp {
    pub fn id(self) -> Id {
        Id::new(BASE + self as u128).expect("fixed network ID")
    }
    pub fn from_id(id: Id) -> Option<Self> {
        id.get()
            .checked_sub(BASE)
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| OPERATIONS.get(n).copied())
    }
    pub fn path(self) -> &'static str {
        match self {
            Self::FetchRequest | Self::FetchGetText => "std/fetch",
            Self::DnsResolve => "std/dns",
            Self::UdpConnect
            | Self::UdpSend
            | Self::UdpReceive
            | Self::UdpClose
            | Self::UdpLocalAddress
            | Self::UdpRemoteAddress => "std/udp",
            Self::TlsConnect
            | Self::TlsSend
            | Self::TlsReceive
            | Self::TlsClose
            | Self::TlsLocalAddress
            | Self::TlsRemoteAddress => "std/tls",
            Self::WebSocketConnect
            | Self::WebSocketSend
            | Self::WebSocketReceive
            | Self::WebSocketClose
            | Self::WebSocketSendText => "std/websocket",
            Self::SshConnect
            | Self::SshOpenChannel
            | Self::SshSend
            | Self::SshReceive
            | Self::SshReceiveError
            | Self::SshSendEof
            | Self::SshExitStatus
            | Self::SshCloseChannel
            | Self::SshClose => "std/ssh",
            Self::WebRtcCreatePeer
            | Self::WebRtcOpenDataChannel
            | Self::WebRtcCreateOffer
            | Self::WebRtcSetAnswer
            | Self::WebRtcSend
            | Self::WebRtcReceive
            | Self::WebRtcCloseChannel
            | Self::WebRtcClosePeer => "std/webrtc",
            _ => "std/tcp",
        }
    }
    pub fn feature(self) -> &'static str {
        self.path().strip_prefix("std/").expect("standard path")
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::FetchRequest => "Request",
            Self::FetchGetText => "GetText",
            Self::DnsResolve => "Resolve",
            Self::TcpConnect
            | Self::UdpConnect
            | Self::TlsConnect
            | Self::WebSocketConnect
            | Self::SshConnect => "Connect",
            Self::TcpSend | Self::UdpSend | Self::TlsSend | Self::WebSocketSend | Self::SshSend => {
                "Send"
            }
            Self::WebSocketSendText => "SendText",
            Self::TcpReceive
            | Self::UdpReceive
            | Self::TlsReceive
            | Self::WebSocketReceive
            | Self::SshReceive => "Receive",
            Self::TcpShutdown => "Shutdown",
            Self::TcpClose
            | Self::UdpClose
            | Self::TlsClose
            | Self::WebSocketClose
            | Self::SshClose => "Close",
            Self::SshOpenChannel => "OpenChannel",
            Self::SshReceiveError => "ReceiveError",
            Self::SshSendEof => "SendEof",
            Self::SshExitStatus => "ExitStatus",
            Self::SshCloseChannel => "CloseChannel",
            Self::TcpLocalAddress | Self::UdpLocalAddress | Self::TlsLocalAddress => "LocalAddress",
            Self::TcpRemoteAddress | Self::UdpRemoteAddress | Self::TlsRemoteAddress => {
                "RemoteAddress"
            }
            Self::WebRtcCreatePeer => "CreatePeer",
            Self::WebRtcOpenDataChannel => "OpenDataChannel",
            Self::WebRtcCreateOffer => "CreateOffer",
            Self::WebRtcSetAnswer => "SetAnswer",
            Self::WebRtcSend => "Send",
            Self::WebRtcReceive => "Receive",
            Self::WebRtcCloseChannel => "CloseChannel",
            Self::WebRtcClosePeer => "ClosePeer",
        }
    }
    pub fn policy(self) -> &'static str {
        match self {
            Self::FetchRequest => "fetch.request",
            Self::FetchGetText => "fetch.get.text",
            Self::DnsResolve => "dns.resolve",
            Self::TcpConnect => "tcp.connect",
            Self::TcpSend => "tcp.send",
            Self::TcpReceive => "tcp.receive",
            Self::TcpShutdown => "tcp.shutdown",
            Self::TcpClose => "tcp.close",
            Self::TcpLocalAddress => "tcp.local.address",
            Self::TcpRemoteAddress => "tcp.remote.address",
            Self::UdpConnect => "udp.connect",
            Self::TlsConnect => "tls.connect",
            Self::UdpSend => "udp.send",
            Self::TlsSend => "tls.send",
            Self::UdpReceive => "udp.receive",
            Self::TlsReceive => "tls.receive",
            Self::UdpClose => "udp.close",
            Self::TlsClose => "tls.close",
            Self::UdpLocalAddress => "udp.local.address",
            Self::TlsLocalAddress => "tls.local.address",
            Self::UdpRemoteAddress => "udp.remote.address",
            Self::TlsRemoteAddress => "tls.remote.address",
            Self::WebSocketConnect => "websocket.connect",
            Self::WebSocketSend => "websocket.send",
            Self::WebSocketReceive => "websocket.receive",
            Self::WebSocketClose => "websocket.close",
            Self::WebSocketSendText => "websocket.send.text",
            Self::SshConnect => "ssh.connect",
            Self::SshOpenChannel => "ssh.open.channel",
            Self::SshSend => "ssh.send",
            Self::SshReceive => "ssh.receive",
            Self::SshReceiveError => "ssh.receive.error",
            Self::SshSendEof => "ssh.send.eof",
            Self::SshExitStatus => "ssh.exit.status",
            Self::SshCloseChannel => "ssh.close.channel",
            Self::SshClose => "ssh.close",
            Self::WebRtcCreatePeer => "webrtc.create.peer",
            Self::WebRtcOpenDataChannel => "webrtc.open.data.channel",
            Self::WebRtcCreateOffer => "webrtc.create.offer",
            Self::WebRtcSetAnswer => "webrtc.set.answer",
            Self::WebRtcSend => "webrtc.send",
            Self::WebRtcReceive => "webrtc.receive",
            Self::WebRtcCloseChannel => "webrtc.close.channel",
            Self::WebRtcClosePeer => "webrtc.close.peer",
        }
    }
    pub fn named(path: &str, name: &str) -> Option<Self> {
        OPERATIONS
            .into_iter()
            .find(|op| op.path() == path && op.name() == name)
    }
    pub fn build_enabled(self) -> bool {
        !cfg!(feature = "without-network")
            && match self {
                Self::FetchRequest | Self::FetchGetText => !cfg!(feature = "without-fetch"),
                Self::DnsResolve => !cfg!(feature = "without-dns"),
                _ if self.is_webrtc() => !cfg!(any(
                    feature = "without-webrtc",
                    feature = "without-reference"
                )),
                _ if self.is_ssh() => {
                    !cfg!(any(feature = "without-ssh", feature = "without-reference"))
                }
                _ if self.is_websocket() => !cfg!(any(
                    feature = "without-websocket",
                    feature = "without-reference"
                )),
                _ if self.is_tls() => {
                    !cfg!(any(feature = "without-tls", feature = "without-reference"))
                }
                _ if self.is_udp() => {
                    !cfg!(any(feature = "without-udp", feature = "without-reference"))
                }
                _ => !cfg!(any(feature = "without-tcp", feature = "without-reference")),
            }
    }
    pub fn is_tcp(self) -> bool {
        self.path() == "std/tcp"
    }
    pub fn is_udp(self) -> bool {
        self.path() == "std/udp"
    }
    pub fn is_tls(self) -> bool {
        self.path() == "std/tls"
    }
    pub fn is_websocket(self) -> bool {
        self.path() == "std/websocket"
    }
    pub fn is_webrtc(self) -> bool {
        self.path() == "std/webrtc"
    }
    pub fn is_ssh(self) -> bool {
        self.path() == "std/ssh"
    }
    pub fn is_connection(self) -> bool {
        self.is_tcp()
            || self.is_udp()
            || self.is_tls()
            || self.is_websocket()
            || self.is_ssh()
            || self.is_webrtc()
    }
    pub fn is_connect(self) -> bool {
        matches!(
            self,
            Self::TcpConnect
                | Self::UdpConnect
                | Self::TlsConnect
                | Self::WebSocketConnect
                | Self::SshConnect
                | Self::SshOpenChannel
                | Self::WebRtcCreatePeer
                | Self::WebRtcOpenDataChannel
        )
    }
    pub fn reference_type(self) -> crate::ReferenceType {
        if matches!(
            self,
            Self::WebRtcCreatePeer
                | Self::WebRtcCreateOffer
                | Self::WebRtcSetAnswer
                | Self::WebRtcClosePeer
        ) {
            crate::ReferenceType::WebRtcPeerConnection
        } else if self.is_webrtc() {
            crate::ReferenceType::WebRtcDataChannel
        } else if matches!(self, Self::SshConnect | Self::SshClose) {
            crate::ReferenceType::SshConnection
        } else if self.is_ssh() {
            crate::ReferenceType::SshChannel
        } else if self.is_websocket() {
            crate::ReferenceType::WebSocketConnection
        } else if self.is_tls() {
            crate::ReferenceType::TlsConnection
        } else if self.is_udp() {
            crate::ReferenceType::UdpSocket
        } else {
            crate::ReferenceType::TcpConnection
        }
    }
    /// The transport uses only serializable tokens. Guest signatures never expose these tokens.
    pub fn wire_result(self) -> Option<Type> {
        if self.is_connect() {
            Some(Type::Tuple(vec![Type::Int, Type::String].into()))
        } else {
            self.signature().result
        }
    }
    pub fn signature(self) -> Signature {
        let bytes = || Type::Slice(Arc::new(Type::Byte));
        let headers = || Type::Map(Arc::new(Type::String), Arc::new(Type::String));
        let connection = || Type::Reference(self.reference_type());
        let (args, result) = match self {
            Self::FetchRequest => (
                vec![Type::String, Type::String, headers(), bytes()],
                Type::Tuple(vec![Type::Int, headers(), bytes()].into()),
            ),
            Self::FetchGetText => (vec![Type::String], Type::String),
            Self::DnsResolve => (vec![Type::String], Type::Slice(Arc::new(Type::String))),
            Self::WebRtcCreatePeer => (vec![], connection()),
            Self::WebRtcOpenDataChannel => (
                vec![
                    Type::Reference(crate::ReferenceType::WebRtcPeerConnection),
                    Type::String,
                ],
                connection(),
            ),
            Self::WebRtcCreateOffer => (vec![connection()], Type::String),
            Self::WebRtcSetAnswer => (vec![connection(), Type::String], Type::Bool),
            Self::WebRtcSend => (vec![connection(), bytes()], Type::Int),
            Self::WebRtcReceive => (vec![connection(), Type::Int], bytes()),
            Self::WebRtcCloseChannel | Self::WebRtcClosePeer => (vec![connection()], Type::Bool),
            Self::SshConnect => (
                vec![
                    Type::String,
                    Type::Int,
                    Type::String,
                    Type::String,
                    Type::String,
                ],
                connection(),
            ),
            Self::SshOpenChannel => (
                vec![
                    Type::Reference(crate::ReferenceType::SshConnection),
                    Type::String,
                ],
                connection(),
            ),
            Self::SshSend => (vec![connection(), bytes()], Type::Int),
            Self::SshReceive | Self::SshReceiveError => (vec![connection(), Type::Int], bytes()),
            Self::SshSendEof | Self::SshCloseChannel | Self::SshClose => {
                (vec![connection()], Type::Bool)
            }
            Self::SshExitStatus => (vec![connection()], Type::Int),
            Self::WebSocketConnect => (vec![Type::String], connection()),
            Self::WebSocketSendText => (vec![connection(), Type::String], Type::Int),
            Self::WebSocketReceive => (
                vec![connection(), Type::Int],
                Type::Tuple(vec![Type::Bool, bytes()].into()),
            ),
            Self::TcpConnect | Self::UdpConnect | Self::TlsConnect => {
                (vec![Type::String, Type::Int], connection())
            }
            Self::TcpSend | Self::UdpSend | Self::TlsSend | Self::WebSocketSend => {
                (vec![connection(), bytes()], Type::Int)
            }
            Self::TcpReceive | Self::UdpReceive | Self::TlsReceive => {
                (vec![connection(), Type::Int], bytes())
            }
            Self::TcpShutdown => (vec![connection(), Type::String], Type::Bool),
            Self::TcpClose | Self::UdpClose | Self::TlsClose | Self::WebSocketClose => {
                (vec![connection()], Type::Bool)
            }
            Self::TcpLocalAddress
            | Self::TcpRemoteAddress
            | Self::UdpLocalAddress
            | Self::UdpRemoteAddress
            | Self::TlsLocalAddress
            | Self::TlsRemoteAddress => (vec![connection()], Type::String),
        };
        Signature {
            args,
            result: Some(result),
        }
    }
}
