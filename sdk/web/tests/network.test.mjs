import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { value } from '../dist/codec.js';
import { browserFetchProvider, callNetworkProvider, networkOperations, networkRequest, networkResult, permissionTarget } from '../dist/network.js';
import { NETWORK_MESSAGE_BYTES } from '../dist/limits.js';
const base=0x4e455841535444000000000000005100n;
const signal=()=>new AbortController().signal;
const get=(url,restricted=true,awaited=true)=>({functionId:base+1n,sequence:1n,origin:null,args:[value('bool',restricted),value('bool',awaited),value('string',url)]});
test('provider modes and wire signatures are checked',async()=>{
    const request=get('https://example.test/',false,false);
    const result=await callNetworkProvider(request,{getText:()=> 'ok'},signal());
    assert.deepEqual(result,value('string','ok'));
    await assert.rejects(callNetworkProvider(request,{getText:async()=> 'ok'},signal()),/returned a promise/);
    assert.throws(()=>networkRequest({...request,args:request.args.slice(1)}),/arity/);
    assert.throws(()=>networkResult(base+1n,value('bool',true)),/type mismatch/);
    assert.deepEqual(networkOperations('fetch',{getText:()=>''}),[{id:base,available:false},{id:base+1n,available:true}]);
});
test('cancelled requests do not reach providers',async()=>{
    const controller=new AbortController();controller.abort();let called=false;
    await assert.rejects(callNetworkProvider(get('https://example.test/'),{getText:()=>{called=true;return 'no';}},controller.signal),/cancelled/);
    assert.equal(called,false);
    assert.throws(()=>permissionTarget('https://example.test:443\nclear'),/invalid network target/);
});
test('browser restricted DNS target fails closed, no implicit browser DNS authorization',async t=>{
    let called=false;t.mock.method(globalThis,'fetch',async()=>{called=true;return new Response('no');});
    await assert.rejects(callNetworkProvider(get('https://example.test/'),browserFetchProvider(),signal()),/address-verifying provider/);
    assert.equal(called,false);
});
test('browser provider reads local HTTP, denies redirects, and bounds response bytes',async()=>{
    let redirected=0;
    const server=createServer((req,res)=>{
        if(req.url==='/redirect'){res.writeHead(302,{Location:'/redirected'});res.end();}
        else if(req.url==='/redirected'){redirected++;res.end('wrong');}
        else if(req.url==='/large'){res.end(Buffer.alloc(NETWORK_MESSAGE_BYTES+1));}
        else {res.writeHead(200,{'X-Nexa':'yes'});res.end('Nexa');}
    });
    server.listen(0,'127.0.0.1');await once(server,'listening');
    const origin=`http://127.0.0.1:${server.address().port}`;
    try{
        const provider=browserFetchProvider();
        assert.deepEqual(await callNetworkProvider(get(origin+'/'),provider,signal()),value('string','Nexa'));
        const req={functionId:base,sequence:2n,origin:null,args:[value('bool',true),value('bool',true),value('string','GET'),value('string',origin+'/'),value('map[string]string',[]),value('[]byte',[])]};
        const result=await callNetworkProvider(req,provider,signal());
        assert.equal(result.value[0],200n);assert.deepEqual(result.value[2],[78,101,120,97]);
        await assert.rejects(callNetworkProvider(get(origin+'/redirect'),provider,signal()));assert.equal(redirected,0);
        await assert.rejects(callNetworkProvider(get(origin+'/large'),provider,signal()),/limit of the host/);
    }finally{server.closeAllConnections();server.close();await once(server,'close');}
});

test('custom TCP provider uses VM tokens and enforces wire response bounds',async()=>{
    const request=(offset,args,awaited=true)=>({functionId:base+BigInt(offset),sequence:9n,origin:null,args:[value('bool',true),value('bool',awaited),value('int',7n),...args]});
    const grants=['tcp://127.0.0.1:8080'];
    const provider={tcpConnect(token,host,port,context){assert.equal(token,7n);assert.equal(host,'127.0.0.1');assert.equal(port,8080);assert.deepEqual(context.permissions,grants);return host;},tcpRelease(){},tcpSend:(_token,bytes)=>bytes.length,tcpReceive:()=>Uint8Array.of(42),tcpClose:()=>{}};
    const connect=request(3,[value('string','127.0.0.1'),value('int',8080n)],false);
    assert.deepEqual(await callNetworkProvider(connect,provider,signal(),grants),value('(int,string)',[7n,'127.0.0.1']));
    assert.throws(()=>networkOperations('tcp',{tcpConnect:()=>''}),/release callback/);
    const send=request(4,[value('[]byte',[42])]);
    assert.deepEqual(await callNetworkProvider(send,provider,signal()),value('int',1n));
    await assert.rejects(callNetworkProvider(send,{...provider,tcpSend:()=>2},signal()),/send count/);
    const receive=request(5,[value('int',1n)]);
    assert.deepEqual(await callNetworkProvider(receive,provider,signal()),value('[]byte',[42]));
    await assert.rejects(callNetworkProvider(receive,{...provider,tcpReceive:()=>Uint8Array.of(1,2)},signal()),/requested length/);
});
test('late cancelled TCP connect releases provider resource',async()=>{
    const controller=new AbortController();let resolve;const released=[];
    const request={functionId:base+3n,sequence:8n,origin:null,args:[value('bool',true),value('bool',true),value('int',8n),value('string','127.0.0.1'),value('int',8080n)]};
    const result=callNetworkProvider(request,{tcpConnect:()=>new Promise(r=>{resolve=r;}),tcpRelease:token=>released.push(token)},controller.signal);
    controller.abort();resolve('127.0.0.1');await assert.rejects(result,/cancelled/);assert.deepEqual(released,[8n]);
});

test('custom UDP provider preserves datagrams and checks token and byte bounds',async()=>{
    const request=(offset,args,awaited=true)=>({functionId:base+BigInt(offset),sequence:9n,origin:null,args:[value('bool',true),value('bool',awaited),value('int',7n),...args]});
    const grants=['udp://127.0.0.1:8080'];
    const provider={udpConnect(token,host,port,context){assert.equal(token,7n);assert.equal(port,8080);assert.deepEqual(context.permissions,grants);return host;},udpRelease(){},udpSend:(_token,bytes)=>bytes.length,udpReceive:()=>Uint8Array.of(42),udpClose:()=>{}};
    const connect=request(10,[value('string','127.0.0.1'),value('int',8080n)],false);
    assert.deepEqual(await callNetworkProvider(connect,provider,signal(),grants),value('(int,string)',[7n,'127.0.0.1']));
    assert.throws(()=>networkOperations('udp',{udpConnect:()=>''}),/release callback/);
    assert.equal(networkOperations('udp',provider).length,6);
    const send=request(11,[value('[]byte',[42])]);
    assert.deepEqual(await callNetworkProvider(send,provider,signal()),value('int',1n));
    await assert.rejects(callNetworkProvider(send,{...provider,udpSend:()=>0},signal()),/send count/);
    const receive=request(12,[value('int',1n)]);
    assert.deepEqual(await callNetworkProvider(receive,provider,signal()),value('[]byte',[42]));
    assert.deepEqual(await callNetworkProvider(receive,{...provider,udpReceive:()=>new Uint8Array()},signal()),value('[]byte',[]));
    await assert.rejects(callNetworkProvider(receive,{...provider,udpReceive:()=>Uint8Array.of(1,2)},signal()),/requested length/);
    assert.deepEqual(await callNetworkProvider(request(13,[]),provider,signal()),value('bool',true));
});
test('late cancelled UDP connect releases provider resource',async()=>{
    const controller=new AbortController();let resolve;const released=[];
    const request={functionId:base+10n,sequence:8n,origin:null,args:[value('bool',true),value('bool',true),value('int',8n),value('string','127.0.0.1'),value('int',8080n)]};
    const result=callNetworkProvider(request,{udpConnect:()=>new Promise(r=>{resolve=r;}),udpRelease:token=>released.push(token)},controller.signal);
    controller.abort();resolve('127.0.0.1');await assert.rejects(result,/cancelled/);assert.deepEqual(released,[8n]);
});

test('custom TLS provider uses stream semantics and checks token and byte bounds',async()=>{
    const request=(offset,args,awaited=true)=>({functionId:base+BigInt(offset),sequence:9n,origin:null,args:[value('bool',true),value('bool',awaited),value('int',7n),...args]});
    const grants=['tls://127.0.0.1:8080'];
    const provider={tlsConnect(token,host,port,context){assert.equal(token,7n);assert.equal(port,8080);assert.deepEqual(context.permissions,grants);return host;},tlsRelease(){},tlsSend:(_token,bytes)=>bytes.length,tlsReceive:()=>Uint8Array.of(42),tlsClose:()=>{}};
    const connect=request(16,[value('string','127.0.0.1'),value('int',8080n)],false);
    assert.deepEqual(await callNetworkProvider(connect,provider,signal(),grants),value('(int,string)',[7n,'127.0.0.1']));
    assert.throws(()=>networkOperations('tls',{tlsConnect:()=>''}),/release callback/);
    assert.equal(networkOperations('tls',provider).length,6);
    const send=request(17,[value('[]byte',[42])]);
    assert.deepEqual(await callNetworkProvider(send,provider,signal()),value('int',1n));
    await assert.rejects(callNetworkProvider(send,{...provider,tlsSend:()=>2},signal()),/send count/);
    const receive=request(18,[value('int',1n)]);
    assert.deepEqual(await callNetworkProvider(receive,provider,signal()),value('[]byte',[42]));
    assert.deepEqual(await callNetworkProvider(receive,{...provider,tlsReceive:()=>new Uint8Array()},signal()),value('[]byte',[]));
    await assert.rejects(callNetworkProvider(receive,{...provider,tlsReceive:()=>Uint8Array.of(1,2)},signal()),/requested length/);
    assert.deepEqual(await callNetworkProvider(request(19,[]),provider,signal()),value('bool',true));
});
test('late cancelled TLS connect releases provider resource',async()=>{
    const controller=new AbortController();let resolve;const released=[];
    const request={functionId:base+16n,sequence:8n,origin:null,args:[value('bool',true),value('bool',true),value('int',8n),value('string','127.0.0.1'),value('int',8080n)]};
    const result=callNetworkProvider(request,{tlsConnect:()=>new Promise(r=>{resolve=r;}),tlsRelease:token=>released.push(token)},controller.signal);
    controller.abort();resolve('127.0.0.1');await assert.rejects(result,/cancelled/);assert.deepEqual(released,[8n]);
});

test('WebSocket provider contracts preserve message type and length',async()=>{
    const request=(offset,args,restricted=true,awaited=true)=>({functionId:base+BigInt(offset),sequence:9n,origin:null,args:[value('bool',restricted),value('bool',awaited),value('int',7n),...args]});
    const connect=request(22,[value('string','wss://example.test/')]);
    const provider={websocketConnect:()=> '127.0.0.1',websocketRelease(){},websocketSend:(_t,bytes)=>bytes.length,websocketSendText:(_t,str)=>new TextEncoder().encode(str).length,websocketReceive:()=>[true,Uint8Array.of(195,164)],websocketClose(){}};
    assert.throws(()=>networkOperations('websocket',{websocketConnect:()=>''}),/release callback/);
    assert.deepEqual(await callNetworkProvider(connect,provider,signal()),value('(int,string)',[7n,'127.0.0.1']));
    await assert.rejects(callNetworkProvider(connect,{...provider,websocketConnect:()=>''},signal()),/peer address/);
    assert.deepEqual(await callNetworkProvider(request(22,[value('string','wss://example.test/')],false,false),{...provider,websocketConnect:()=>''},signal()),value('(int,string)',[7n,'']));
    assert.deepEqual(await callNetworkProvider(request(23,[value('[]byte',[42])]),provider,signal()),value('int',1n));
    assert.deepEqual(await callNetworkProvider(request(26,[value('string','ä')]),provider,signal()),value('int',2n));
    assert.deepEqual(await callNetworkProvider(request(24,[value('int',2n)]),provider,signal()),value('(bool,[]byte)',[true,[195,164]]));
    await assert.rejects(callNetworkProvider(request(24,[value('int',1n)]),provider,signal()),/invalid WebSocket message/);
    await assert.rejects(callNetworkProvider(request(24,[value('int',2n)]),{...provider,websocketReceive:()=>[true,Uint8Array.of(255)]},signal()));
    assert.deepEqual(await callNetworkProvider(request(25,[]),provider,signal()),value('bool',true));
});
test('late cancelled WebSocket connect releases the token',async()=>{
    const controller=new AbortController();let resolve;const released=[];
    const request={functionId:base+22n,sequence:8n,origin:null,args:[value('bool',true),value('bool',true),value('int',8n),value('string','ws://127.0.0.1:8080')]};
    const result=callNetworkProvider(request,{websocketConnect:()=>new Promise(r=>{resolve=r;}),websocketRelease:token=>released.push(token)},controller.signal);
    controller.abort();resolve('127.0.0.1');await assert.rejects(result,/cancelled/);assert.deepEqual(released,[8n]);
});
test('browser WebSocket uses a local client, preserves complete messages and denies restricted domains',async()=>{
    const { browserWebSocketProvider }=await import('../dist/network.js');
    const { createHash }=await import('node:crypto');
    const server=createServer();const sockets=new Set();let received=Buffer.alloc(0);
    server.on('upgrade',(req,socket)=>{
        sockets.add(socket);socket.on('close',()=>sockets.delete(socket));socket.on('error',()=>{});
        const accept=createHash('sha1').update(req.headers['sec-websocket-key']+'258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64');
        socket.write('HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: '+accept+'\r\n\r\n');
        socket.write(Buffer.from([0x81,2,195,164,0x82,1,42]));
        socket.on('data',data=>{received=Buffer.concat([received,data]);});
    });
    server.listen(0,'127.0.0.1');await once(server,'listening');
    const provider=browserWebSocketProvider();const ctx={restricted:true,awaited:true,signal:signal()};const url=`ws://127.0.0.1:${server.address().port}/`;
    try{
        await assert.rejects(provider.websocketConnect(2n,'ws://example.test/',ctx),/address-verifying provider/);
        await assert.rejects(provider.websocketConnect(2n,url,{...ctx,awaited:false}),/requires await/);
        assert.equal(await provider.websocketConnect(1n,url,ctx),'127.0.0.1');
        assert.deepEqual(await provider.websocketReceive(1n,2,ctx),[true,Uint8Array.of(195,164)]);
        assert.deepEqual(await provider.websocketReceive(1n,2,ctx),[false,Uint8Array.of(42)]);
        assert.equal(provider.websocketSend(1n,Uint8Array.of(7),ctx),1);
        assert.equal(provider.websocketSendText(1n,'a',ctx),1);
        for(let i=0;i<100&&received.length<14;i++)await new Promise(r=>setTimeout(r,5));
        assert.equal(received[0],0x82);assert.equal(received[1],0x81);assert.equal(received[6]^received[2],7);
        assert.equal(received[7],0x81);assert.equal(received[8],0x81);assert.equal(received[13]^received[9],97);
        const pending=provider.websocketReceive(1n,2,ctx);provider.websocketRelease(1n);await assert.rejects(pending,/closed/);
        assert.throws(()=>provider.websocketSend(1n,Uint8Array.of(1),ctx),/closed/);
    }finally{provider.websocketRelease(1n);for(const socket of sockets)socket.destroy();await new Promise(r=>server.close(r));}
});

test('custom SSH provider distinguishes session and channel tokens and validates replies',async()=>{
    const request=(offset,token,args,awaited=true)=>({functionId:base+BigInt(offset),sequence:9n,origin:null,args:[value('bool',true),value('bool',awaited),value('int',token),...args]});
    const grants=['ssh://127.0.0.1:22']; const fingerprint='ab'.repeat(32);
    const provider={sshConnect(token,host,port,user,password,key,context){assert.equal(token,7n);assert.equal(port,22);assert.equal(user,'user');assert.equal(password,'password');assert.equal(key,fingerprint);assert.deepEqual(context.permissions,grants);return host;},sshOpenChannel(token,parent,command){assert.equal(token,8n);assert.equal(parent,7n);assert.equal(command,'printf ok');return '127.0.0.1';},sshRelease(){},sshSend:(_token,bytes)=>bytes.length,sshReceive:()=>Uint8Array.of(42),sshReceiveError:()=>new Uint8Array(),sshSendEof(){},sshExitStatus:()=>0,sshCloseChannel(){},sshClose(){}};
    const connect=request(27,7n,[value('string','127.0.0.1'),value('int',22n),value('string','user'),value('string','password'),value('string',fingerprint)],false);
    assert.deepEqual(await callNetworkProvider(connect,provider,signal(),grants),value('(int,string)',[7n,'127.0.0.1']));
    assert.throws(()=>networkOperations('ssh',{sshConnect:()=>''}),/release callback/);
    assert.equal(networkOperations('ssh',provider).length,9);
    const open=request(28,8n,[value('int',7n),value('string','printf ok')]);
    assert.deepEqual(await callNetworkProvider(open,provider,signal(),grants),value('(int,string)',[8n,'127.0.0.1']));
    assert.throws(()=>networkRequest(request(28,8n,[value('int',8n),value('string','printf ok')])),/parent token/);
    assert.deepEqual(await callNetworkProvider(request(29,8n,[value('[]byte',[42])]),provider,signal()),value('int',1n));
    assert.deepEqual(await callNetworkProvider(request(30,8n,[value('int',1n)]),provider,signal()),value('[]byte',[42]));
    await assert.rejects(callNetworkProvider(request(30,8n,[value('int',1n)]),{...provider,sshReceive:()=>Uint8Array.of(1,2)},signal()),/requested length/);
    assert.deepEqual(await callNetworkProvider(request(31,8n,[value('int',1n)]),provider,signal()),value('[]byte',[]));
    assert.deepEqual(await callNetworkProvider(request(32,8n,[]),provider,signal()),value('bool',true));
    assert.deepEqual(await callNetworkProvider(request(33,8n,[]),provider,signal()),value('int',0n));
    assert.deepEqual(await callNetworkProvider(request(34,8n,[]),provider,signal()),value('bool',true));
    assert.deepEqual(await callNetworkProvider(request(35,7n,[]),provider,signal()),value('bool',true));
});
test('late cancelled SSH channel open releases the child token',async()=>{
    const controller=new AbortController();let resolve;const released=[];
    const request={functionId:base+28n,sequence:8n,origin:null,args:[value('bool',true),value('bool',true),value('int',8n),value('int',7n),value('string','printf ok')]};
    const result=callNetworkProvider(request,{sshOpenChannel:()=>new Promise(r=>{resolve=r;}),sshRelease:token=>released.push(token)},controller.signal);
    controller.abort();resolve('127.0.0.1');await assert.rejects(result,/cancelled/);assert.deepEqual(released,[8n]);
});
