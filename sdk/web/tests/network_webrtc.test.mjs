import { test } from 'node:test';
import assert from 'node:assert/strict';
import { browserWebRtcProvider } from '../dist/index.js';
const context = (restricted=false, awaited=true, signal=new AbortController().signal) => ({restricted,awaited,signal});
class FakeChannel extends EventTarget {
    readyState='open'; bufferedAmount=0; sent=[]; binaryType='blob';
    send(bytes){this.sent.push(bytes);}
    close(){this.readyState='closed';this.dispatchEvent(new Event('close'));}
    message(bytes){this.dispatchEvent(new MessageEvent('message',{data:Uint8Array.from(bytes).buffer}));}
}
class FakePeer extends EventTarget {
    static instances=[];
    channels=[]; connectionState='new'; iceGatheringState='complete'; signalingState='stable';
    constructor(){super();FakePeer.instances.push(this);}
    createDataChannel(){const c=new FakeChannel();this.channels.push(c);return c;}
    async createOffer(){return {type:'offer',sdp:'offer'};}
    async setLocalDescription(offer){this.localDescription=offer;this.signalingState='have-local-offer';}
    async setRemoteDescription(answer){this.remoteDescription=answer;this.signalingState='stable';}
    close(){this.connectionState='closed';this.dispatchEvent(new Event('connectionstatechange'));}
}
function setup(t){
    const old=Object.getOwnPropertyDescriptor(globalThis,'RTCPeerConnection');
    Object.defineProperty(globalThis,'RTCPeerConnection',{value:FakePeer,configurable:true});
    FakePeer.instances=[];
    t.after(()=>{if(old)Object.defineProperty(globalThis,'RTCPeerConnection',old);else delete globalThis.RTCPeerConnection;});
    return browserWebRtcProvider();
}
test('WebRTC rejects restricted, synchronous and cancelled browser calls before creating a peer',t=>{
    const p=setup(t);const controller=new AbortController();controller.abort();
    assert.throws(()=>p.webrtcCreatePeer(1n,context(true)),/address-verifying/);
    assert.throws(()=>p.webrtcCreatePeer(1n,context(false,false)),/requires await/);
    assert.throws(()=>p.webrtcCreatePeer(1n,context(false,true,controller.signal)),/cancelled/);
    assert.equal(FakePeer.instances.length,0);
});
test('WebRTC client offer, binary messages, token separation and parent release',async t=>{
    const p=setup(t),ctx=context();p.webrtcCreatePeer(1n,ctx);
    assert.throws(()=>p.webrtcOpenDataChannel(1n,1n,'duplicate',ctx),/duplicate token/);
    p.webrtcOpenDataChannel(2n,1n,'data',ctx);const pc=FakePeer.instances[0],dc=pc.channels[0];
    assert.equal(dc.binaryType,'arraybuffer');assert.equal(await p.webrtcCreateOffer(1n,ctx),'offer');
    assert.throws(()=>p.webrtcOpenDataChannel(3n,1n,'late',ctx),/before the offer/);
    await p.webrtcSetAnswer(1n,'answer',ctx);assert.equal(pc.remoteDescription.sdp,'answer');
    await assert.rejects(p.webrtcSetAnswer(1n,'answer',ctx),/unexpected/);
    await assert.rejects(p.webrtcSend(1n,Uint8Array.of(1),ctx),/closed WebRTC channel/);
    assert.equal(await p.webrtcSend(2n,Uint8Array.of(1,2),ctx),2);assert.deepEqual(dc.sent[0],Uint8Array.of(1,2));
    dc.message([3,4]);dc.message([]);assert.deepEqual(await p.webrtcReceive(2n,2,ctx),Uint8Array.of(3,4));
    assert.deepEqual(await p.webrtcReceive(2n,2,ctx),new Uint8Array());
    p.webrtcClosePeer(1n,ctx);assert.equal(pc.connectionState,'closed');assert.equal(dc.readyState,'closed');
    await assert.rejects(p.webrtcReceive(2n,2,ctx),/closed WebRTC channel/);p.webrtcRelease(1n);
});
test('WebRTC pending receive aborts and releases its channel',async t=>{
    const p=setup(t),ctx=context();p.webrtcCreatePeer(1n,ctx);p.webrtcOpenDataChannel(2n,1n,'data',ctx);
    const controller=new AbortController();const result=p.webrtcReceive(2n,10,context(false,true,controller.signal));controller.abort();
    await assert.rejects(result,/cancelled/);assert.equal(FakePeer.instances[0].channels[0].readyState,'closed');p.webrtcRelease(1n);
});
test('WebRTC oversized receive fails and releases the channel',async t=>{
    const p=setup(t),ctx=context();p.webrtcCreatePeer(1n,ctx);p.webrtcOpenDataChannel(2n,1n,'data',ctx);
    const dc=FakePeer.instances[0].channels[0];dc.message([1,2,3]);await assert.rejects(p.webrtcReceive(2n,2,ctx),/exceeds/);assert.equal(dc.readyState,'closed');p.webrtcRelease(1n);
});

// Exercise the actual SDK wire dispatcher rather than only direct provider calls.
import { value } from '../dist/codec.js';
import { callNetworkProvider, networkOperations, networkRequest, networkResult } from '../dist/network.js';
const base=0x4e455841535444000000000000005100n;
function request(offset,token,args=[],restricted=false,awaited=true) {
    return {functionId:base+BigInt(offset),sequence:9n,origin:null,args:[value('bool',restricted),value('bool',awaited),value('int',token),...args]};
}
test('WebRTC wire dispatcher uses stable IDs and provider-owned resources',async t=>{
    const provider=setup(t),signal=new AbortController().signal;
    const call=(offset,token,args=[])=>callNetworkProvider(request(offset,token,args),provider,signal);
    assert.deepEqual(networkOperations('webrtc',provider),Array.from({length:8},(_,i)=>({id:base+36n+BigInt(i),available:true})));
    assert.throws(()=>networkOperations('webrtc',{webrtcCreatePeer(){}}),/release callback/);
    assert.deepEqual(await call(36,7n),value('(int,string)',[7n,'']));
    assert.deepEqual(await call(37,8n,[value('int',7n),value('string','data')]),value('(int,string)',[8n,'']));
    assert.deepEqual(await call(38,7n),value('string','offer'));
    assert.deepEqual(await call(39,7n,[value('string','answer')]),value('bool',true));
    assert.deepEqual(await call(40,8n,[value('[]byte',[42])]),value('int',1n));
    const dc=FakePeer.instances[0].channels[0];dc.message([43]);
    assert.deepEqual(await call(41,8n,[value('int',1n)]),value('[]byte',[43]));
    assert.deepEqual(await call(42,8n),value('bool',true));
    assert.deepEqual(await call(43,7n),value('bool',true));
    assert.equal(FakePeer.instances[0].connectionState,'closed');
});
test('WebRTC wire dispatcher fails closed and validates handles and replies',async()=>{
    let called=0;const signal=new AbortController().signal;
    const p={webrtcCreatePeer(){called++;},webrtcRelease(){}};
    await assert.rejects(callNetworkProvider(request(36,7n,[],true),p,signal),/verifiable ICE/);
    assert.equal(called,0);
    assert.throws(()=>networkRequest(request(37,7n,[value('int',7n),value('string','data')])),/parent token/);
    assert.throws(()=>networkRequest(request(36,0n)),/provider token/);
    assert.throws(()=>networkResult(base+36n,value('bool',true)),/type mismatch/);
    await assert.rejects(callNetworkProvider(request(40,8n,[value('[]byte',[1])]),{webrtcSend:()=>0},signal),/send count/);
    await assert.rejects(callNetworkProvider(request(41,8n,[value('int',1n)]),{webrtcReceive:()=>Uint8Array.of(1,2)},signal),/requested length/);
    await assert.rejects(callNetworkProvider(request(38,7n),{webrtcCreateOffer:()=>''},signal),/invalid WebRTC offer/);
});
test('late WebRTC creation cancellation and misregistered synchronous provider release token',async()=>{
    let resolve;const released=[];const controller=new AbortController();
    const provider={webrtcCreatePeer:()=>new Promise(r=>{resolve=r;}),webrtcRelease:t=>released.push(t)};
    const pending=callNetworkProvider(request(36,7n),provider,controller.signal);
    controller.abort();resolve();await assert.rejects(pending,/cancelled/);assert.deepEqual(released,[7n]);
    const sync=callNetworkProvider(request(36,8n,[],false,false),provider,new AbortController().signal);
    await assert.rejects(sync,/returned a promise/);resolve();await Promise.resolve();
    assert.ok(released.includes(8n));
});
