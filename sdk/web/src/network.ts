/** Trusted client providers. The guest VM authorizes the target before dispatch. */
import { check, matchValues, readText, textBytes, value, type Value } from './codec.js';
import type { Request } from './registry.js';
import { MAX_PATH, NETWORK_MESSAGE_BYTES, NETWORK_QUEUE_ENTRIES } from './limits.js';
export type NetworkMode = 'full' | 'restricted' | 'disabled';
export type NetworkProtocol = 'fetch' | 'dns' | 'tcp' | 'udp' | 'tls' | 'websocket' | 'ssh' | 'webrtc';
export type HttpHeaders = readonly (readonly [string, string])[];
export interface HttpResponse { status: number; headers: HttpHeaders; body: Uint8Array; }
export interface NetworkContext { readonly restricted: boolean; readonly awaited: boolean; readonly signal: AbortSignal; readonly permissions?: readonly string[]; }
type MaybePromise<T> = T | Promise<T>;
/** The trusted provider must enforce actual destination policy, including DNS and redirects. */
export interface NetworkProvider {
    request?(method: string, url: string, headers: HttpHeaders, body: Uint8Array, context: NetworkContext): MaybePromise<HttpResponse>;
    getText?(url: string, context: NetworkContext): MaybePromise<string>;
    resolve?(host: string, context: NetworkContext): MaybePromise<readonly string[]>;
    /** Connect the VM-issued token, enforcing actual destination grants before transport. Return the numeric peer IP. */
    tcpConnect?(token: bigint, host: string, port: number, context: NetworkContext): MaybePromise<string>;
    tcpSend?(token: bigint, bytes: Uint8Array, context: NetworkContext): MaybePromise<number>;
    tcpReceive?(token: bigint, max: number, context: NetworkContext): MaybePromise<Uint8Array>;
    tcpShutdown?(token: bigint, direction: 'read' | 'write' | 'both', context: NetworkContext): MaybePromise<void>;
    tcpClose?(token: bigint, context: NetworkContext): MaybePromise<void>;
    tcpLocalAddress?(token: bigint, context: NetworkContext): MaybePromise<string>;
    tcpRemoteAddress?(token: bigint, context: NetworkContext): MaybePromise<string>;
    /** Idempotent synchronous release, including cancelled/late connects. Required with tcpConnect. */
    tcpRelease?(token: bigint): void;
    /** Associate the VM token with a fixed UDP peer, enforcing actual destination grants. Return the numeric peer IP; no remote handshake is implied. */
    udpConnect?(token: bigint, host: string, port: number, context: NetworkContext): MaybePromise<string>;
    /** Send exactly one complete datagram. Reject partial sends. */
    udpSend?(token: bigint, bytes: Uint8Array, context: NetworkContext): MaybePromise<number>;
    /** Receive one complete datagram, including empty datagrams; reject oversized datagrams. */
    udpReceive?(token: bigint, max: number, context: NetworkContext): MaybePromise<Uint8Array>;
    udpClose?(token: bigint, context: NetworkContext): MaybePromise<void>;
    udpLocalAddress?(token: bigint, context: NetworkContext): MaybePromise<string>;
    udpRemoteAddress?(token: bigint, context: NetworkContext): MaybePromise<string>;
    /** Idempotent synchronous release, including cancelled/late connects. Required with udpConnect. */
    udpRelease?(token: bigint): void;
    /** Verify TLS server identity and actual destination grants; return numeric peer IP after handshake. */
    tlsConnect?(token: bigint, host: string, port: number, context: NetworkContext): MaybePromise<string>;
    /** Send TLS stream bytes; return actual count. */
    tlsSend?(token: bigint, bytes: Uint8Array, context: NetworkContext): MaybePromise<number>;
    /** Receive at most max stream bytes; empty result denotes clean EOF. */
    tlsReceive?(token: bigint, max: number, context: NetworkContext): MaybePromise<Uint8Array>;
    tlsClose?(token: bigint, context: NetworkContext): MaybePromise<void>;
    tlsLocalAddress?(token: bigint, context: NetworkContext): MaybePromise<string>;
    tlsRemoteAddress?(token: bigint, context: NetworkContext): MaybePromise<string>;
    /** Idempotent synchronous release, including cancelled/late connects. Required with tlsConnect. */
    tlsRelease?(token: bigint): void;
    /** Return the numeric peer; an empty peer is allowed only in full mode. */
    websocketConnect?(token: bigint, url: string, context: NetworkContext): MaybePromise<string>;
    websocketSend?(token: bigint, bytes: Uint8Array, context: NetworkContext): MaybePromise<number>;
    websocketSendText?(token: bigint, text: string, context: NetworkContext): MaybePromise<number>;
    /** One complete message: true for text (UTF-8), false for binary. */
    websocketReceive?(token: bigint, max: number, context: NetworkContext): MaybePromise<readonly [boolean, Uint8Array]>;
    websocketClose?(token: bigint, context: NetworkContext): MaybePromise<void>;
    websocketRelease?(token: bigint): void;
    /** Verify the expected SHA-256 host key fingerprint before authenticating; enforce actual peer grants. */
    sshConnect?(token: bigint, host: string, port: number, username: string, password: string, fingerprint: string, context: NetworkContext): MaybePromise<string>;
    /** Open an exec channel on the existing parent session and return its numeric peer IP. No forwarding. */
    sshOpenChannel?(token: bigint, parent: bigint, command: string, context: NetworkContext): MaybePromise<string>;
    sshSend?(token: bigint, bytes: Uint8Array, context: NetworkContext): MaybePromise<number>;
    sshReceive?(token: bigint, max: number, context: NetworkContext): MaybePromise<Uint8Array>;
    sshReceiveError?(token: bigint, max: number, context: NetworkContext): MaybePromise<Uint8Array>;
    sshSendEof?(token: bigint, context: NetworkContext): MaybePromise<void>;
    sshExitStatus?(token: bigint, context: NetworkContext): MaybePromise<number>;
    sshCloseChannel?(token: bigint, context: NetworkContext): MaybePromise<void>;
    sshClose?(token: bigint, context: NetworkContext): MaybePromise<void>;
    /** Idempotent release for either kind of token, including late completions; session release closes its children. */
    sshRelease?(token: bigint): void;
    /** WebRTC peers have no fixed destination before ICE negotiation. Full mode only. */
    webrtcCreatePeer?(token: bigint, context: NetworkContext): MaybePromise<void>;
    webrtcOpenDataChannel?(token: bigint, parent: bigint, label: string, context: NetworkContext): MaybePromise<void>;
    webrtcCreateOffer?(token: bigint, context: NetworkContext): MaybePromise<string>;
    webrtcSetAnswer?(token: bigint, sdp: string, context: NetworkContext): MaybePromise<void>;
    webrtcSend?(token: bigint, bytes: Uint8Array, context: NetworkContext): MaybePromise<number>;
    webrtcReceive?(token: bigint, max: number, context: NetworkContext): MaybePromise<Uint8Array>;
    webrtcCloseChannel?(token: bigint, context: NetworkContext): MaybePromise<void>;
    webrtcClosePeer?(token: bigint, context: NetworkContext): MaybePromise<void>;
    webrtcRelease?(token: bigint): void;
}
const BASE = 0x4e455841535444000000000000005100n;
const specs = [
    { protocol: 'fetch', method: 'request', args: ['bool','bool','string','string','map[string]string','[]byte'], result: '(int,map[string]string,[]byte)' },
    { protocol: 'fetch', method: 'getText', args: ['bool','bool','string'], result: 'string' },
    { protocol: 'dns', method: 'resolve', args: ['bool','bool','string'], result: '[]string' },
    { protocol: 'tcp', method: 'tcpConnect', args: ['bool','bool','int','string','int'], result: '(int,string)' },
    { protocol: 'tcp', method: 'tcpSend', args: ['bool','bool','int','[]byte'], result: 'int' },
    { protocol: 'tcp', method: 'tcpReceive', args: ['bool','bool','int','int'], result: '[]byte' },
    { protocol: 'tcp', method: 'tcpShutdown', args: ['bool','bool','int','string'], result: 'bool' },
    { protocol: 'tcp', method: 'tcpClose', args: ['bool','bool','int'], result: 'bool' },
    { protocol: 'tcp', method: 'tcpLocalAddress', args: ['bool','bool','int'], result: 'string' },
    { protocol: 'tcp', method: 'tcpRemoteAddress', args: ['bool','bool','int'], result: 'string' },
    { protocol: 'udp', method: 'udpConnect', args: ['bool','bool','int','string','int'], result: '(int,string)' },
    { protocol: 'udp', method: 'udpSend', args: ['bool','bool','int','[]byte'], result: 'int' },
    { protocol: 'udp', method: 'udpReceive', args: ['bool','bool','int','int'], result: '[]byte' },
    { protocol: 'udp', method: 'udpClose', args: ['bool','bool','int'], result: 'bool' },
    { protocol: 'udp', method: 'udpLocalAddress', args: ['bool','bool','int'], result: 'string' },
    { protocol: 'udp', method: 'udpRemoteAddress', args: ['bool','bool','int'], result: 'string' },
    { protocol: 'tls', method: 'tlsConnect', args: ['bool','bool','int','string','int'], result: '(int,string)' },
    { protocol: 'tls', method: 'tlsSend', args: ['bool','bool','int','[]byte'], result: 'int' },
    { protocol: 'tls', method: 'tlsReceive', args: ['bool','bool','int','int'], result: '[]byte' },
    { protocol: 'tls', method: 'tlsClose', args: ['bool','bool','int'], result: 'bool' },
    { protocol: 'tls', method: 'tlsLocalAddress', args: ['bool','bool','int'], result: 'string' },
    { protocol: 'tls', method: 'tlsRemoteAddress', args: ['bool','bool','int'], result: 'string' },
    { protocol: 'websocket', method: 'websocketConnect', args: ['bool','bool','int','string'], result: '(int,string)' },
    { protocol: 'websocket', method: 'websocketSend', args: ['bool','bool','int','[]byte'], result: 'int' },
    { protocol: 'websocket', method: 'websocketReceive', args: ['bool','bool','int','int'], result: '(bool,[]byte)' },
    { protocol: 'websocket', method: 'websocketClose', args: ['bool','bool','int'], result: 'bool' },
    { protocol: 'websocket', method: 'websocketSendText', args: ['bool','bool','int','string'], result: 'int' },
    { protocol: 'ssh', method: 'sshConnect', args: ['bool','bool','int','string','int','string','string','string'], result: '(int,string)' },
    { protocol: 'ssh', method: 'sshOpenChannel', args: ['bool','bool','int','int','string'], result: '(int,string)' },
    { protocol: 'ssh', method: 'sshSend', args: ['bool','bool','int','[]byte'], result: 'int' },
    { protocol: 'ssh', method: 'sshReceive', args: ['bool','bool','int','int'], result: '[]byte' },
    { protocol: 'ssh', method: 'sshReceiveError', args: ['bool','bool','int','int'], result: '[]byte' },
    { protocol: 'ssh', method: 'sshSendEof', args: ['bool','bool','int'], result: 'bool' },
    { protocol: 'ssh', method: 'sshExitStatus', args: ['bool','bool','int'], result: 'int' },
    { protocol: 'ssh', method: 'sshCloseChannel', args: ['bool','bool','int'], result: 'bool' },
    { protocol: 'ssh', method: 'sshClose', args: ['bool','bool','int'], result: 'bool' },
    { protocol: 'webrtc', method: 'webrtcCreatePeer', args: ['bool','bool','int'], result: '(int,string)' },
    { protocol: 'webrtc', method: 'webrtcOpenDataChannel', args: ['bool','bool','int','int','string'], result: '(int,string)' },
    { protocol: 'webrtc', method: 'webrtcCreateOffer', args: ['bool','bool','int'], result: 'string' },
    { protocol: 'webrtc', method: 'webrtcSetAnswer', args: ['bool','bool','int','string'], result: 'bool' },
    { protocol: 'webrtc', method: 'webrtcSend', args: ['bool','bool','int','[]byte'], result: 'int' },
    { protocol: 'webrtc', method: 'webrtcReceive', args: ['bool','bool','int','int'], result: '[]byte' },
    { protocol: 'webrtc', method: 'webrtcCloseChannel', args: ['bool','bool','int'], result: 'bool' },
    { protocol: 'webrtc', method: 'webrtcClosePeer', args: ['bool','bool','int'], result: 'bool' },
] as const;
export function isNetworkRequest(id: bigint): boolean { return id >= BASE && id < BASE + BigInt(specs.length); }
function spec(id: bigint) { check(isNetworkRequest(id), 'unknown network operation'); return specs[Number(id-BASE)]; }
export function networkRequest(r: Request): void {
    const s=spec(r.functionId); matchValues(s.args,r.args);
    if(s.protocol==='webrtc') {
        check(typeof r.args[2].value==='bigint' && r.args[2].value>0n,'invalid WebRTC provider token');
        if(s.method==='webrtcOpenDataChannel') check(typeof r.args[3].value==='bigint' && r.args[3].value>0n && r.args[3].value!==r.args[2].value,'invalid WebRTC parent token');
    }
    if(s.protocol==='ssh') { check(typeof r.args[2].value==='bigint' && r.args[2].value>0n,'invalid SSH provider token'); if(s.method==='sshOpenChannel') check(typeof r.args[3].value==='bigint'&&r.args[3].value>0n&&r.args[3].value!==r.args[2].value,'invalid SSH parent token'); }
    if(s.protocol==='websocket') check(typeof r.args[2].value==='bigint' && r.args[2].value>0n,'invalid WebSocket provider token');
    if(s.protocol==='tcp'||s.protocol==='udp'||s.protocol==='tls') check(typeof r.args[2].value==='bigint' && r.args[2].value>0n,s.protocol==='tls'?'invalid TLS provider token':s.protocol==='udp'?'invalid UDP provider token':'invalid TCP provider token');
}
export function isWebRtcConnect(id: bigint): boolean { return id===BASE+36n || id===BASE+37n; }
export function webrtcToken(r: Request): bigint { networkRequest(r); check(networkProtocol(r.functionId)==='webrtc','not a WebRTC request'); return r.args[2].value as bigint; }
export function webrtcParent(r: Request): bigint | undefined { networkRequest(r); return r.functionId===BASE+37n?r.args[3].value as bigint:undefined; }
export function isSshConnect(id: bigint): boolean { return id===BASE+27n || id===BASE+28n; }
export function sshToken(r: Request): bigint { networkRequest(r); check(networkProtocol(r.functionId)==='ssh','not an SSH request'); return r.args[2].value as bigint; }
export function sshParent(r: Request): bigint | undefined { networkRequest(r); return r.functionId===BASE+28n?r.args[3].value as bigint:undefined; }
export function isTcpConnect(id: bigint): boolean { return id===BASE+3n; }
export function isUdpConnect(id: bigint): boolean { return id===BASE+10n; }
export function udpToken(r: Request): bigint { networkRequest(r); check(networkProtocol(r.functionId)==='udp','not a UDP request'); return r.args[2].value as bigint; }
export function isWebsocketConnect(id: bigint): boolean { return id===BASE+22n; }
export function websocketToken(r: Request): bigint { networkRequest(r); check(networkProtocol(r.functionId)==='websocket','not a WebSocket request'); return r.args[2].value as bigint; }
export function isTlsConnect(id: bigint): boolean { return id===BASE+16n; }
export function tlsToken(r: Request): bigint { networkRequest(r); check(networkProtocol(r.functionId)==='tls','not a TLS request'); return r.args[2].value as bigint; }
export function tcpToken(r: Request): bigint { networkRequest(r); check(networkProtocol(r.functionId)==='tcp','not a TCP request'); return r.args[2].value as bigint; }
export function networkResult(id: bigint,v: Value | undefined): void { matchValues([spec(id).result],v===undefined?[]:[v]); }
export function networkProtocol(id: bigint): NetworkProtocol { return spec(id).protocol; }
export function networkOperations(protocol: NetworkProtocol, provider?: NetworkProvider): readonly { id: bigint; available: boolean }[] {
    if(protocol==='webrtc' && (provider?.webrtcCreatePeer||provider?.webrtcOpenDataChannel)) check(typeof provider.webrtcRelease==='function','WebRTC provider requires release callback');
    if(protocol==='ssh' && (provider?.sshConnect||provider?.sshOpenChannel)) check(typeof provider.sshRelease==='function','SSH provider requires release callback');
    if(protocol==='tcp' && provider?.tcpConnect) check(typeof provider.tcpRelease==='function','TCP provider requires release callback');
    if(protocol==='udp' && provider?.udpConnect) check(typeof provider.udpRelease==='function','UDP provider requires release callback');
    if(protocol==='websocket' && provider?.websocketConnect) check(typeof provider.websocketRelease==='function','WebSocket provider requires release callback');
    if(protocol==='tls' && provider?.tlsConnect) check(typeof provider.tlsRelease==='function','TLS provider requires release callback');
    return specs.flatMap((s,i)=>s.protocol===protocol?[{id:BASE+BigInt(i),available:typeof provider?.[s.method]==='function'}]:[]);
}
export function permissionTarget(target: string): string {
    check(typeof target==='string' && target.length>0 && target.length<=MAX_PATH && !/[\x00-\x20\x7f-\uffff\\]/.test(target),'invalid network target');
    return target;
}
function sortedHeaders(headers: HttpHeaders): [string,string][] {
    const result=headers.map(([k,v]):[string,string]=>[k,v]);
    // HTTP field names are ASCII; do not use locale-sensitive comparison for the wire map.
    check(result.every(([k,v])=>/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(k) && typeof v==='string' && !/[\r\n\0]/.test(v)), 'invalid HTTP header');
    result.sort(([a],[b])=>a<b?-1:a>b?1:0);
    check(result.every(([k],i)=>i===0||k!==result[i-1][0]),'duplicate HTTP header');
    return result;
}
export async function callNetworkProvider(r: Request, provider: NetworkProvider, signal: AbortSignal, permissions?: readonly string[]): Promise<Value> {
    networkRequest(r); const s=spec(r.functionId); const a=r.args.map(v=>v.value);
    const context: NetworkContext={restricted:a[0] as boolean,awaited:a[1] as boolean,signal,...(permissions===undefined?{}:{permissions:Object.freeze([...permissions])})};
    check(!signal.aborted,'network request cancelled');
    if(s.protocol==='webrtc') check(!context.restricted,'restricted WebRTC requires verifiable ICE destinations');
    check(typeof provider[s.method]==='function','network operation unavailable');
    const complete=async<T>(result:MaybePromise<T>):Promise<T>=>{
        if(!context.awaited && result!==null && typeof result==='object' && 'then' in result) {
            // Avoid an unhandled rejection from a misregistered synchronous provider.
            void Promise.resolve(result).then(()=>{if(isTcpConnect(r.functionId)) provider.tcpRelease?.(tcpToken(r)); if(isUdpConnect(r.functionId)) provider.udpRelease?.(udpToken(r)); if(isTlsConnect(r.functionId)) provider.tlsRelease?.(tlsToken(r)); if(isWebsocketConnect(r.functionId)) provider.websocketRelease?.(websocketToken(r)); if(isSshConnect(r.functionId)) provider.sshRelease?.(sshToken(r)); if(isWebRtcConnect(r.functionId)) provider.webrtcRelease?.(webrtcToken(r));},()=>{if(isTcpConnect(r.functionId)) provider.tcpRelease?.(tcpToken(r)); if(isUdpConnect(r.functionId)) provider.udpRelease?.(udpToken(r)); if(isTlsConnect(r.functionId)) provider.tlsRelease?.(tlsToken(r)); if(isWebsocketConnect(r.functionId)) provider.websocketRelease?.(websocketToken(r)); if(isSshConnect(r.functionId)) provider.sshRelease?.(sshToken(r)); if(isWebRtcConnect(r.functionId)) provider.webrtcRelease?.(webrtcToken(r));}).catch(()=>{});
            throw Error('synchronous network provider returned a promise');
        }
        const v=await result; check(!signal.aborted,'network request cancelled'); return v;
    };
    let result:Value;
    switch(s.method){
        case 'request': {const response=await complete(provider.request!(a[2] as string,a[3] as string,sortedHeaders(a[4] as HttpHeaders),Uint8Array.from(a[5] as readonly number[]),context));
            check(Number.isInteger(response.status)&&response.status>=100&&response.status<=599,'invalid HTTP status');
            result=value(s.result,[BigInt(response.status),sortedHeaders(response.headers),Array.from(response.body)]);break;}
        case 'getText': result=value(s.result,await complete(provider.getText!(a[2] as string,context)));break;
        case 'resolve': result=value(s.result,await complete(provider.resolve!(a[2] as string,context)));break;
        case 'tcpConnect': {
            check(typeof provider.tcpRelease==='function','TCP provider requires release callback');
            const token=tcpToken(r), port=Number(a[4]);
            check(Number.isInteger(port)&&port>=1&&port<=65535,'invalid TCP port');
            try {
                const peer=await complete(provider.tcpConnect!(token,a[3] as string,port,context));
                check(typeof peer==='string' && peer.length>0 && peer.length<=45 && /^[0-9a-f:.]+$/i.test(peer),'invalid TCP peer address');
                result=value(s.result,[token,peer]);
            } catch(error) { provider.tcpRelease!(token); throw error; }
            break;
        }
        case 'tcpSend': {
            const bytes=Uint8Array.from(a[3] as readonly number[]);
            const count=await complete(provider.tcpSend!(tcpToken(r),bytes,context));
            check(Number.isInteger(count)&&count>=0&&count<=bytes.length,'invalid TCP send count');
            result=value(s.result,BigInt(count));break;
        }
        case 'tcpReceive': {
            const max=Math.min(Number(a[3]),NETWORK_MESSAGE_BYTES);check(max>=1,'invalid TCP receive length');
            const bytes=await complete(provider.tcpReceive!(tcpToken(r),max,context));
            check(bytes instanceof Uint8Array&&bytes.length<=max,'TCP receive exceeds requested length');
            result=value(s.result,Array.from(bytes));break;
        }
        case 'tcpShutdown': {
            const direction=a[3];check(direction==='read'||direction==='write'||direction==='both','invalid TCP shutdown direction');
            await complete(provider.tcpShutdown!(tcpToken(r),direction,context));result=value(s.result,true);break;
        }
        case 'tcpClose': await complete(provider.tcpClose!(tcpToken(r),context));result=value(s.result,true);break;
        case 'tcpLocalAddress': result=value(s.result,await complete(provider.tcpLocalAddress!(tcpToken(r),context)));break;
        case 'tcpRemoteAddress': result=value(s.result,await complete(provider.tcpRemoteAddress!(tcpToken(r),context)));break;
        case 'udpConnect': {
            check(typeof provider.udpRelease==='function','UDP provider requires release callback');
            const token=udpToken(r), port=Number(a[4]);
            check(Number.isInteger(port)&&port>=1&&port<=65535,'invalid UDP port');
            try {
                const peer=await complete(provider.udpConnect!(token,a[3] as string,port,context));
                check(typeof peer==='string' && peer.length>0 && peer.length<=45 && /^[0-9a-f:.]+$/i.test(peer),'invalid UDP peer address');
                result=value(s.result,[token,peer]);
            } catch(error) { provider.udpRelease!(token); throw error; }
            break;
        }
        case 'udpSend': {
            const bytes=Uint8Array.from(a[3] as readonly number[]);
            const count=await complete(provider.udpSend!(udpToken(r),bytes,context));
            check(Number.isInteger(count)&&count===bytes.length,'invalid UDP send count');
            result=value(s.result,BigInt(count));break;
        }
        case 'udpReceive': {
            const max=Math.min(Number(a[3]),NETWORK_MESSAGE_BYTES);check(max>=1,'invalid UDP receive length');
            const bytes=await complete(provider.udpReceive!(udpToken(r),max,context));
            check(bytes instanceof Uint8Array&&bytes.length<=max,'UDP receive exceeds requested length');
            result=value(s.result,Array.from(bytes));break;
        }
        case 'udpClose': await complete(provider.udpClose!(udpToken(r),context));result=value(s.result,true);break;
        case 'udpLocalAddress': result=value(s.result,await complete(provider.udpLocalAddress!(udpToken(r),context)));break;
        case 'udpRemoteAddress': result=value(s.result,await complete(provider.udpRemoteAddress!(udpToken(r),context)));break;
        case 'webrtcCreatePeer': case 'webrtcOpenDataChannel': {
            check(typeof provider.webrtcRelease==='function','WebRTC provider requires release callback');
            const token=webrtcToken(r);
            try {
                if(s.method==='webrtcCreatePeer') await complete(provider.webrtcCreatePeer!(token,context));
                else {
                    const label=a[4] as string; check(textBytes(label).length<=NETWORK_MESSAGE_BYTES,'WebRTC label limit');
                    await complete(provider.webrtcOpenDataChannel!(token,a[3] as bigint,label,context));
                }
                result=value(s.result,[token,'']);
            } catch(error) { provider.webrtcRelease!(token); throw error; }
            break;
        }
        case 'webrtcCreateOffer': {
            const sdp=await complete(provider.webrtcCreateOffer!(webrtcToken(r),context));
            check(typeof sdp==='string' && sdp.length>0 && textBytes(sdp).length<=NETWORK_MESSAGE_BYTES,'invalid WebRTC offer');
            result=value(s.result,sdp);break;
        }
        case 'webrtcSetAnswer': {
            const sdp=a[3] as string;check(sdp.length>0 && textBytes(sdp).length<=NETWORK_MESSAGE_BYTES,'invalid WebRTC answer');
            await complete(provider.webrtcSetAnswer!(webrtcToken(r),sdp,context));result=value(s.result,true);break;
        }
        case 'webrtcSend': {
            const bytes=Uint8Array.from(a[3] as readonly number[]);check(bytes.length<=NETWORK_MESSAGE_BYTES,'WebRTC send limit');
            const count=await complete(provider.webrtcSend!(webrtcToken(r),bytes,context));
            check(count===bytes.length,'invalid WebRTC send count');result=value(s.result,BigInt(count));break;
        }
        case 'webrtcReceive': {
            const max=Math.min(Number(a[3]),NETWORK_MESSAGE_BYTES);check(max>=1,'invalid WebRTC receive length');
            const bytes=await complete(provider.webrtcReceive!(webrtcToken(r),max,context));
            check(bytes instanceof Uint8Array&&bytes.length<=max,'WebRTC receive exceeds requested length');result=value(s.result,Array.from(bytes));break;
        }
        case 'webrtcCloseChannel': case 'webrtcClosePeer': await complete(provider[s.method]!(webrtcToken(r),context));result=value(s.result,true);break;
        case 'sshConnect': case 'sshOpenChannel': {
            check(typeof provider.sshRelease==='function','SSH provider requires release callback');
            const token=sshToken(r);
            try {
                let peer:string;
                if(s.method==='sshConnect') {
                    const port=Number(a[4]), fingerprint=a[7] as string;
                    check(Number.isInteger(port)&&port>=1&&port<=65535&&/^[0-9a-f]{64}$/i.test(fingerprint),'invalid SSH connect parameters');
                    check((a[5] as string).length>0&&!(a[5] as string).includes('\0')&&!(a[6] as string).includes('\0'),'invalid SSH authentication parameters');
                    peer=await complete(provider.sshConnect!(token,a[3] as string,port,a[5] as string,a[6] as string,fingerprint,context));
                } else {
                    check((a[4] as string).length>0&&!(a[4] as string).includes('\0'),'invalid SSH command');
                    peer=await complete(provider.sshOpenChannel!(token,a[3] as bigint,a[4] as string,context));
                }
                check(typeof peer==='string' && peer.length>0 && peer.length<=45 && /^[0-9a-f:.]+$/i.test(peer),'invalid SSH peer address');
                result=value(s.result,[token,peer]);
            } catch(error) { provider.sshRelease!(token); throw error; }
            break;
        }
        case 'sshSend': {
            const bytes=Uint8Array.from(a[3] as readonly number[]);check(bytes.length<=NETWORK_MESSAGE_BYTES,'SSH send limit');
            const count=await complete(provider.sshSend!(sshToken(r),bytes,context));
            check(Number.isInteger(count)&&count>=0&&count<=bytes.length,'invalid SSH send count');result=value(s.result,BigInt(count));break;
        }
        case 'sshReceive': case 'sshReceiveError': {
            const max=Math.min(Number(a[3]),NETWORK_MESSAGE_BYTES);check(max>=1,'invalid SSH receive length');
            const bytes=await complete(provider[s.method]!(sshToken(r),max,context));
            check(bytes instanceof Uint8Array&&bytes.length<=max,'SSH receive exceeds requested length');result=value(s.result,Array.from(bytes));break;
        }
        case 'sshExitStatus': {
            const status=await complete(provider.sshExitStatus!(sshToken(r),context));check(Number.isInteger(status)&&status>=0&&status<=0xffffffff,'invalid SSH exit status');result=value(s.result,BigInt(status));break;
        }
        case 'sshSendEof': case 'sshCloseChannel': case 'sshClose': await complete(provider[s.method]!(sshToken(r),context));result=value(s.result,true);break;
        case 'websocketConnect': {
            check(typeof provider.websocketRelease==='function','WebSocket provider requires release callback');
            const token=websocketToken(r);
            try {
                const peer=await complete(provider.websocketConnect!(token,a[3] as string,context));
                check(typeof peer==='string' && ((!context.restricted && peer==='') || (peer.length>0 && peer.length<=45 && /^[0-9a-f:.]+$/i.test(peer))), 'invalid WebSocket peer address');
                result=value(s.result,[token,peer]);
            } catch(error) { provider.websocketRelease!(token); throw error; }
            break;
        }
        case 'websocketSend': {
            const bytes=Uint8Array.from(a[3] as readonly number[]);
            const count=await complete(provider.websocketSend!(websocketToken(r),bytes,context));
            check(count===bytes.length,'invalid WebSocket send count');result=value(s.result,BigInt(count));break;
        }
        case 'websocketSendText': {
            const str=a[3] as string;
            const count=await complete(provider.websocketSendText!(websocketToken(r),str,context));
            check(count===textBytes(str).length,'invalid WebSocket send count');result=value(s.result,BigInt(count));break;
        }
        case 'websocketReceive': {
            const max=Math.min(Number(a[3]),NETWORK_MESSAGE_BYTES);check(max>=1,'invalid WebSocket receive length');
            const [isText,bytes]=await complete(provider.websocketReceive!(websocketToken(r),max,context));
            check(typeof isText==='boolean'&&bytes instanceof Uint8Array&&bytes.length<=max,'invalid WebSocket message');
            if(isText)readText(bytes);
            result=value(s.result,[isText,Array.from(bytes)]);break;
        }
        case 'websocketClose': await complete(provider.websocketClose!(websocketToken(r),context));result=value(s.result,true);break;
        case 'tlsConnect': {
            check(typeof provider.tlsRelease==='function','TLS provider requires release callback');
            const token=tlsToken(r), port=Number(a[4]);
            check(Number.isInteger(port)&&port>=1&&port<=65535,'invalid TLS port');
            try {
                const peer=await complete(provider.tlsConnect!(token,a[3] as string,port,context));
                check(typeof peer==='string' && peer.length>0 && peer.length<=45 && /^[0-9a-f:.]+$/i.test(peer),'invalid TLS peer address');
                result=value(s.result,[token,peer]);
            } catch(error) { provider.tlsRelease!(token); throw error; }
            break;
        }
        case 'tlsSend': {
            const bytes=Uint8Array.from(a[3] as readonly number[]);
            const count=await complete(provider.tlsSend!(tlsToken(r),bytes,context));
            check(Number.isInteger(count)&&count>=0&&count<=bytes.length,'invalid TLS send count');
            result=value(s.result,BigInt(count));break;
        }
        case 'tlsReceive': {
            const max=Math.min(Number(a[3]),NETWORK_MESSAGE_BYTES);check(max>=1,'invalid TLS receive length');
            const bytes=await complete(provider.tlsReceive!(tlsToken(r),max,context));
            check(bytes instanceof Uint8Array&&bytes.length<=max,'TLS receive exceeds requested length');
            result=value(s.result,Array.from(bytes));break;
        }
        case 'tlsClose': await complete(provider.tlsClose!(tlsToken(r),context));result=value(s.result,true);break;
        case 'tlsLocalAddress': result=value(s.result,await complete(provider.tlsLocalAddress!(tlsToken(r),context)));break;
        case 'tlsRemoteAddress': result=value(s.result,await complete(provider.tlsRemoteAddress!(tlsToken(r),context)));break;
    }
    networkResult(r.functionId,result); return result;
}
async function boundedBody(response: Response, signal: AbortSignal): Promise<Uint8Array> {
    if (!response.body) return new Uint8Array();
    const reader=response.body.getReader(); const chunks:Uint8Array[]=[];let total=0;
    try {
        while(true){
            check(!signal.aborted,'network request cancelled');
            const {done,value:chunk}=await reader.read();if(done)break;
            total+=chunk.length;check(total<=NETWORK_MESSAGE_BYTES,'network response exceeds the limit of the host');chunks.push(chunk);
        }
        const out=new Uint8Array(total);let offset=0;for(const chunk of chunks){out.set(chunk,offset);offset+=chunk.length;}return out;
    }catch(error){void reader.cancel().catch(()=>{});throw error;}finally{reader.releaseLock();}
}
function browserTarget(url: string, restricted: boolean): URL {
    permissionTarget(url);const parsed=new URL(url);
    check((parsed.protocol==='http:'||parsed.protocol==='https:')&&!parsed.username&&!parsed.password&&!parsed.hash,'invalid HTTP target');
    // Browser fetch does not reveal the resolved peer address. Do not promise
    // DNS/IP enforcement for a restricted domain request; require a trusted custom provider.
    if(restricted)check(/^\d+\.\d+\.\d+\.\d+$/.test(parsed.hostname)||/^\[[0-9a-f:.]+\]$/i.test(parsed.hostname),'restricted domain requires an address-verifying provider');
    return parsed;
}
/** Browser-supported HTTP client. Redirects are denied; ambient credentials are omitted. */
export function browserFetchProvider(): NetworkProvider {
    const request=async(method:string,url:string,headers:HttpHeaders,body:Uint8Array,context:NetworkContext):Promise<HttpResponse>=>{
        check(context.awaited,'browser fetch requires await');
        check(['GET','HEAD','POST','PUT','PATCH','DELETE','OPTIONS'].includes(method),'unsupported HTTP method');
        check(!(['GET','HEAD'].includes(method)&&body.length),'HTTP method does not accept a body');
        const target=browserTarget(url,context.restricted);
        const response=await globalThis.fetch(target.href,{method,headers:sortedHeaders(headers),body:body.length?body.slice():undefined,redirect:'error',credentials:'omit',cache:'no-store',referrerPolicy:'no-referrer',signal:context.signal});
        const resultHeaders:[string,string][]=[];response.headers.forEach((v,k)=>resultHeaders.push([k,v]));
        return {status:response.status,headers:resultHeaders,body:await boundedBody(response,context.signal)};
    };
    return {request,async getText(url,context){const response=await request('GET',url,[],new Uint8Array(),context);check(response.status>=200&&response.status<300,'HTTP request failed');const text=readText(response.body);check(textBytes(text).length<=NETWORK_MESSAGE_BYTES,'network text limit');return text;}};
}

/** Browser WebSocket client. The browser does not disclose resolved domain IPs. */
export function browserWebSocketProvider(): NetworkProvider {
    type Message = readonly [boolean, Uint8Array];
    type Session = { socket: WebSocket; messages: Message[]; bytes: number; failure?: Error; wake?: ()=>void; receiving: boolean; peer: string };
    const sessions=new Map<bigint,Session>();
    const release=(token:bigint):void=>{
        const s=sessions.get(token);if(!s)return;
        sessions.delete(token);s.failure??=Error('WebSocket connection closed');s.messages=[];s.bytes=0;s.wake?.();
        if(s.socket.readyState<2)s.socket.close();
    };
    function get(token:bigint,context:NetworkContext):Session {
        check(context.awaited,'browser WebSocket requires await');check(!context.signal.aborted,'network request cancelled');
        const s=sessions.get(token);check(s!==undefined,'closed WebSocket provider connection');
        check(!context.restricted||s.peer!=='','restricted WebSocket requires an address-verifying provider');return s;
    }
    function fail(token:bigint,s:Session,message:string):void {s.failure=Error(message);release(token);}
    function wait(s:Session,context:NetworkContext):Promise<void> {
        return new Promise((resolve,reject)=>{
            const finish=(error?:Error)=>{clearTimeout(timer);context.signal.removeEventListener('abort',cancel);s.wake=undefined;error?reject(error):resolve();};
            const cancel=()=>finish(Error('network request cancelled'));
            const timer=setTimeout(()=>finish(Error('WebSocket receive timed out')),30000);
            s.wake=()=>finish();context.signal.addEventListener('abort',cancel,{once:true});if(context.signal.aborted)cancel();
        });
    }
    return {
        async websocketConnect(token,url,context){
            check(context.awaited,'browser WebSocket requires await');check(!context.signal.aborted,'network request cancelled');
            permissionTarget(url);const target=new URL(url);
            check((target.protocol==='ws:'||target.protocol==='wss:')&&!target.username&&!target.password&&!target.hash,'invalid WebSocket target');
            const authority=url.split('://')[1]?.split(/[/?#]/)[0]??'';
            check(/^wss?:\/\//.test(url)&&authority.length>0,'invalid WebSocket target');
            check(!authority.includes('%')&&!authority.includes('@'),'invalid WebSocket authority');
            const rawHost=authority.startsWith('[')?authority.slice(0,authority.indexOf(']')+1):authority.split(':')[0];
            const numeric=(/^\d+\.\d+\.\d+\.\d+$/.test(rawHost)&&rawHost===target.hostname)||/^\[[0-9a-f:.]+\]$/i.test(rawHost);
            // Reject domain resolution in restricted mode, just like browser fetch.
            if(context.restricted)check(numeric,'restricted WebSocket domain requires an address-verifying provider');
            const peer=numeric?target.hostname.replace(/^\[|\]$/g,''):'';
            check(!sessions.has(token),'WebSocket duplicate token');
            const socket=new WebSocket(target.href);socket.binaryType='arraybuffer';
            const s:Session={socket,messages:[],bytes:0,receiving:false,peer};sessions.set(token,s);
            socket.addEventListener('message',e=>{
                if(sessions.get(token)!==s)return;
                const isText=typeof e.data==='string';
                if(!isText&&!(e.data instanceof ArrayBuffer)){fail(token,s,'invalid WebSocket message');return;}
                const bytes=isText?textBytes(e.data):new Uint8Array(e.data);
                if(bytes.length>NETWORK_MESSAGE_BYTES||s.messages.length>=NETWORK_QUEUE_ENTRIES||s.bytes+bytes.length>NETWORK_MESSAGE_BYTES){fail(token,s,'WebSocket receive buffer limit');return;}
                s.messages.push([isText,bytes]);s.bytes+=bytes.length;s.wake?.();
            });
            socket.addEventListener('close',()=>{s.failure??=Error('WebSocket connection closed');s.wake?.();});
            socket.addEventListener('error',()=>fail(token,s,'WebSocket transport error'));
            try {
                await new Promise<void>((resolve,reject)=>{
                    const done=(error?:Error)=>{clearTimeout(timer);socket.removeEventListener('open',open);socket.removeEventListener('close',closed);socket.removeEventListener('error',closed);context.signal.removeEventListener('abort',cancel);error?reject(error):resolve();};
                    const open=()=>done();const closed=()=>done(Error('WebSocket handshake failed'));const cancel=()=>done(Error('network request cancelled'));
                    const timer=setTimeout(()=>done(Error('WebSocket connection timed out')),30000);
                    socket.addEventListener('open',open,{once:true});socket.addEventListener('close',closed,{once:true});socket.addEventListener('error',closed,{once:true});context.signal.addEventListener('abort',cancel,{once:true});if(context.signal.aborted)cancel();
                });
                check(sessions.get(token)===s&&socket.readyState===1&&!context.signal.aborted,'WebSocket connection cancelled');return peer;
            }catch(e){release(token);throw e;}
        },
        websocketSend(token,bytes,context){const s=get(token,context);check(s.socket.readyState===1,'WebSocket connection closed');check(bytes.length<=NETWORK_MESSAGE_BYTES&&s.socket.bufferedAmount+bytes.length<=NETWORK_MESSAGE_BYTES,'WebSocket send buffer limit');s.socket.send(bytes.slice());return bytes.length;},
        websocketSendText(token,text,context){const s=get(token,context);const size=textBytes(text).length;check(s.socket.readyState===1,'WebSocket connection closed');check(size<=NETWORK_MESSAGE_BYTES&&s.socket.bufferedAmount+size<=NETWORK_MESSAGE_BYTES,'WebSocket send buffer limit');s.socket.send(text);return size;},
        async websocketReceive(token,max,context){
            const s=get(token,context);check(!s.receiving,'WebSocket receive already pending');s.receiving=true;
            try{while(!s.messages.length){if(s.failure)throw s.failure;await wait(s,context);check(!context.signal.aborted,'network request cancelled');}const message=s.messages.shift()!;s.bytes-=message[1].length;check(message[1].length<=max,'WebSocket message exceeds requested length');return message;}catch(error){release(token);throw error;}finally{s.receiving=false;}
        },
        websocketClose(token,context){get(token,context);release(token);},websocketRelease:release,
    };
}
