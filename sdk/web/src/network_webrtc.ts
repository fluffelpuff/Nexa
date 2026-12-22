/** Browser-only, client-initiated WebRTC DataChannel transport. */
import { check, textBytes } from './codec.js';
import type { NetworkContext } from './network.js';

/** Host transport contract. Tokens are issued by the caller, not by WebRTC. */
export interface WebRtcProvider {
    webrtcCreatePeer(token: bigint, context: NetworkContext): void;
    webrtcOpenDataChannel(token: bigint, parent: bigint, label: string, context: NetworkContext): void;
    webrtcCreateOffer(token: bigint, context: NetworkContext): Promise<string>;
    webrtcSetAnswer(token: bigint, sdp: string, context: NetworkContext): Promise<void>;
    webrtcSend(token: bigint, bytes: Uint8Array, context: NetworkContext): Promise<number>;
    webrtcReceive(token: bigint, max: number, context: NetworkContext): Promise<Uint8Array>;
    webrtcCloseChannel(token: bigint, context: NetworkContext): void;
    webrtcClosePeer(token: bigint, context: NetworkContext): void;
    webrtcRelease(token: bigint): void;
}
import { NETWORK_MESSAGE_BYTES as LIMIT, NETWORK_QUEUE_ENTRIES } from './limits.js';
const TIMEOUT = 30000;
type Peer = { pc: RTCPeerConnection; offered: boolean; answered: boolean; children: Set<bigint> };
type Channel = { parent: bigint; dc: RTCDataChannel; queue: Uint8Array[]; size: number; receiving: boolean; failure?: Error; wake?: () => void };

/** ICE servers, if any, are chosen by the trusted host. The browser cannot
 * enforce arbitrary IP grants before ICE traffic; restricted mode fails closed.
 * Signaling is external: the caller exchanges the complete SDP offer and answer.
 */
export function browserWebRtcProvider(configuration: RTCConfiguration = {}): WebRtcProvider {
    const peers = new Map<bigint, Peer>();
    const channels = new Map<bigint, Channel>();
    const config = structuredClone(configuration);
    function authorize(context: NetworkContext) {
        check(context.awaited, 'browser WebRTC requires await');
        check(!context.signal.aborted, 'network request cancelled');
        check(!context.restricted, 'restricted WebRTC requires an address-verifying provider');
    }
    function reserve(token: bigint) {
        check(token > 0n && !peers.has(token) && !channels.has(token), 'WebRTC duplicate token');
    }
    function peer(token: bigint, context: NetworkContext): Peer {
        authorize(context); const p = peers.get(token); check(p !== undefined, 'closed WebRTC peer'); return p;
    }
    function channel(token: bigint, context: NetworkContext): Channel {
        authorize(context); const c = channels.get(token); check(c !== undefined, 'closed WebRTC channel'); return c;
    }
    function release(token: bigint) {
        const c = channels.get(token);
        if (c) {
            channels.delete(token); peers.get(c.parent)?.children.delete(token);
            c.failure ??= Error('WebRTC channel closed'); c.queue = []; c.size = 0; c.wake?.(); c.dc.close();
        }
        const p = peers.get(token);
        if (p) {
            peers.delete(token); for (const child of p.children) release(child); p.pc.close();
        }
    }
    function wait<T>(operation: Promise<T>, context: NetworkContext): Promise<T> {
        return new Promise((resolve, reject) => {
            const finish = () => { clearTimeout(timer); context.signal.removeEventListener('abort', abort); };
            const abort = () => { finish(); reject(Error('network request cancelled')); };
            const timer = setTimeout(() => { finish(); reject(Error('WebRTC operation timed out')); }, TIMEOUT);
            context.signal.addEventListener('abort', abort, {once:true});
            operation.then(v => { finish(); resolve(v); }, e => { finish(); reject(e); });
            if (context.signal.aborted) abort();
        });
    }
    function until(target: EventTarget, events: string[], ready: () => boolean, failed: () => boolean, context: NetworkContext): Promise<void> {
        return new Promise((resolve,reject) => {
            const finish = (error?: Error) => {
                clearTimeout(timer); for(const event of events) target.removeEventListener(event, changed);
                context.signal.removeEventListener('abort', abort); error ? reject(error) : resolve();
            };
            const abort = () => finish(Error('network request cancelled'));
            const changed = () => { if (failed()) finish(Error('WebRTC transport closed')); else if (ready()) finish(); };
            const timer = setTimeout(() => finish(Error('WebRTC operation timed out')), TIMEOUT);
            for(const event of events) target.addEventListener(event, changed);
            context.signal.addEventListener('abort', abort, {once:true});
            if(context.signal.aborted) abort(); else changed();
        });
    }
    const open = (c: Channel, context: NetworkContext) => until(c.dc, ['open','close','error'], () => c.dc.readyState === 'open', () => !!c.failure || c.dc.readyState === 'closed' || c.dc.readyState === 'closing', context);
    return {
        webrtcCreatePeer(token, context) {
            authorize(context); reserve(token);
            const pc = new RTCPeerConnection(config);
            const p: Peer = {pc, offered:false, answered:false, children:new Set()}; peers.set(token,p);
            // No inbound channels or media tracks are exposed to the guest.
            pc.addEventListener('datachannel', event => event.channel.close());
            pc.addEventListener('connectionstatechange', () => { if(pc.connectionState === 'failed' || pc.connectionState === 'closed') release(token); });
        },
        webrtcOpenDataChannel(token, parent, label, context) {
            const p = peer(parent,context); reserve(token);
            check(!p.offered, 'WebRTC channels must be created before the offer');
            check(textBytes(label).length <= LIMIT, 'WebRTC label limit');
            const dc = p.pc.createDataChannel(label); dc.binaryType = 'arraybuffer';
            const c: Channel = {parent,dc,queue:[],size:0,receiving:false}; channels.set(token,c);p.children.add(token);
            const fail = (message: string) => { c.failure ??= Error(message); release(token); };
            dc.addEventListener('message', event => {
                if(channels.get(token) !== c) return;
                if(!(event.data instanceof ArrayBuffer)) { fail('WebRTC binary message required'); return; }
                const bytes = new Uint8Array(event.data);
                if(bytes.length > LIMIT || c.size+bytes.length > LIMIT || c.queue.length >= NETWORK_QUEUE_ENTRIES) { fail('WebRTC receive buffer limit'); return; }
                c.queue.push(bytes);c.size+=bytes.length;c.wake?.();
            });
            dc.addEventListener('error', () => fail('WebRTC channel error'));
            dc.addEventListener('close', () => { c.failure ??= Error('WebRTC channel closed');c.wake?.(); });
        },
        async webrtcCreateOffer(token, context) {
            const p = peer(token,context); check(!p.offered && p.children.size > 0,'WebRTC offer requires a new peer with a data channel'); p.offered = true;
            try {
                const offer = await wait(p.pc.createOffer(),context);
                await wait(p.pc.setLocalDescription(offer),context);
                await until(p.pc,['icegatheringstatechange','connectionstatechange'],()=>p.pc.iceGatheringState==='complete',()=>!peers.has(token),context);
                const sdp = p.pc.localDescription?.sdp; check(sdp !== undefined && textBytes(sdp).length <= LIMIT,'invalid WebRTC offer'); return sdp;
            } catch(error) { release(token); throw error; }
        },
        async webrtcSetAnswer(token,sdp,context) {
            const p = peer(token,context);check(p.offered && !p.answered && p.pc.signalingState==='have-local-offer','unexpected WebRTC answer');
            check(sdp.length>0 && textBytes(sdp).length<=LIMIT,'invalid WebRTC answer length');p.answered=true;
            try { await wait(p.pc.setRemoteDescription({type:'answer',sdp}),context); check(peers.get(token)===p,'WebRTC peer closed'); }
            catch(error) { release(token);throw error; }
        },
        async webrtcSend(token,bytes,context) {
            const c = channel(token,context);check(bytes.length<=LIMIT,'WebRTC send limit');
            try { await open(c,context);check(!context.signal.aborted && channels.get(token)===c,'WebRTC channel closed or cancelled');check(c.dc.bufferedAmount+bytes.length<=LIMIT,'WebRTC send buffer limit');c.dc.send(bytes.slice());return bytes.length; }
            catch(error) { release(token);throw error; }
        },
        async webrtcReceive(token,max,context) {
            const c = channel(token,context);check(Number.isInteger(max)&&max>=1&&max<=LIMIT,'invalid WebRTC receive length');check(!c.receiving,'WebRTC receive already pending');c.receiving=true;
            try {
                await open(c,context);
                while(!c.queue.length) {
                    if(c.failure) throw c.failure;
                    await new Promise<void>((resolve,reject)=>{
                        const finish=(error?:Error)=>{clearTimeout(timer);context.signal.removeEventListener('abort',abort);c.wake=undefined;error?reject(error):resolve();};
                        const abort=()=>finish(Error('network request cancelled'));const timer=setTimeout(()=>finish(Error('WebRTC receive timed out')),TIMEOUT);
                        c.wake=()=>finish();context.signal.addEventListener('abort',abort,{once:true});if(context.signal.aborted)abort();
                    });
                }
                check(!context.signal.aborted && channels.get(token)===c,'WebRTC channel closed or cancelled');
                const bytes=c.queue.shift()!;c.size-=bytes.length;check(bytes.length<=max,'WebRTC message exceeds requested length');return bytes;
            } catch(error) { release(token);throw error; } finally { c.receiving=false; }
        },
        webrtcCloseChannel(token,context) { channel(token,context);release(token); },
        webrtcClosePeer(token,context) { peer(token,context);release(token); },
        webrtcRelease:release,
    };
}
