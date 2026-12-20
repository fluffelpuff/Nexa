/** Host-owned storage. The VM authorizes the mount and each operation before dispatch. */
import { check, matchValues, readText, textBytes, value, type Value } from './codec.js';
import type { Request } from './registry.js';
import { MAX_PATH } from './limits.js';
export type FsMode = 'full' | 'restricted' | 'disabled';
export interface FileInfo { directory: boolean; size: bigint; modifiedMs: bigint; }
type MaybePromise<T> = T | Promise<T>;
/** Relative paths (empty denotes the mount root). Optional methods are unavailable. */
export interface FileSystemProvider {
    readFile?(path: string, signal: AbortSignal): MaybePromise<Uint8Array>;
    readFileRange?(path: string, offset: bigint, length: bigint, signal: AbortSignal): MaybePromise<Uint8Array>;
    writeFile?(path: string, data: Uint8Array, signal: AbortSignal): MaybePromise<void>;
    writeFileRange?(path: string, data: Uint8Array, offset: bigint, signal: AbortSignal): MaybePromise<void>;
    appendFile?(path: string, data: Uint8Array, signal: AbortSignal): MaybePromise<void>;
    truncateFile?(path: string, size: bigint, signal: AbortSignal): MaybePromise<void>;
    createFile?(path: string, signal: AbortSignal): MaybePromise<void>;
    removeFile?(path: string, signal: AbortSignal): MaybePromise<void>;
    copyFile?(source: string, destination: string, signal: AbortSignal): MaybePromise<void>;
    rename?(source: string, destination: string, signal: AbortSignal): MaybePromise<void>;
    exists?(path: string, signal: AbortSignal): MaybePromise<boolean>;
    isFile?(path: string, signal: AbortSignal): MaybePromise<boolean>;
    isDirectory?(path: string, signal: AbortSignal): MaybePromise<boolean>;
    fileSize?(path: string, signal: AbortSignal): MaybePromise<bigint>;
    fileInfo?(path: string, signal: AbortSignal): MaybePromise<FileInfo>;
    createDirectory?(path: string, signal: AbortSignal): MaybePromise<void>;
    readDirectory?(path: string, signal: AbortSignal): MaybePromise<string[]>;
    removeDirectory?(path: string, signal: AbortSignal): MaybePromise<void>;
}
const BASE = 0x4e455841535444000000000000005000n;
const operations = [ 'readFile', 'readFileRange', 'writeFile', 'writeFileRange', 'appendFile', 'truncateFile', 'createFile', 'removeFile', 'copyFile', 'rename', 'exists', 'isFile', 'isDirectory', 'fileSize', 'fileInfo', 'createDirectory', 'readDirectory', 'removeDirectory', 'readText', 'writeText' ] as const;
const args: readonly (readonly string[])[] = [ ['string'], ['string','int','int'], ['string','[]byte'], ['string','[]byte','int'], ['string','[]byte'], ['string','int'], ['string'], ['string'], ['string','string'], ['string','string'], ['string'], ['string'], ['string'], ['string'], ['string'], ['string'], ['string'], ['string'], ['string'], ['string','string'] ];
const results = [ '[]byte','[]byte','bool','bool','bool','bool','bool','bool','bool','bool','bool','bool','bool','int','(bool,int,int)','bool','[]string','bool','string','bool' ];
function index(id: bigint): number { return Number(id - BASE); }
export function isFsRequest(id: bigint): boolean { return id >= BASE && id < BASE + BigInt(operations.length); }
export function fsRequest(r: Request): void { check(isFsRequest(r.functionId), 'unknown filesystem operation'); matchValues(args[index(r.functionId)], r.args); }
export function fsResult(id: bigint, v: Value | undefined): void { check(isFsRequest(id), 'unknown filesystem operation'); matchValues([results[index(id)]], v === undefined ? [] : [v]); }
export function providerMask(p: FileSystemProvider): number { let mask=0; for (let i=0;i<18;i++) { const key=operations[i] as keyof FileSystemProvider; if(typeof p[key] === 'function') mask |= 1<<i; } return mask; }
export function mountPath(path: string): string {
    check(typeof path === 'string' && !/[\x00\\:\r\n]/.test(path) && textBytes(path).length<=MAX_PATH, 'invalid filesystem path');
    const parts=path.split('/').filter(p=>p && p!=='.'); check(!parts.includes('..'), 'filesystem parent traversal denied'); return '/'+parts.join('/');
}
export function requestToken(r: Request): bigint { fsRequest(r); const first=r.args[0].value as string; const slash=first.indexOf('/'); check(slash>0 && /^[1-9][0-9]*$/.test(first.slice(0,slash)), 'invalid filesystem provider token'); return BigInt(first.slice(0,slash)); }
export async function callProvider(r: Request, provider: FileSystemProvider, signal: AbortSignal): Promise<Value> {
    fsRequest(r); requestToken(r); const first=r.args[0].value as string, path=first.slice(first.indexOf('/')+1);
    const operation=operations[index(r.functionId)]; const a=r.args.map(v=>v.value); const n=(i:number)=>a[i] as bigint; const b=(i:number)=>Uint8Array.from(a[i] as readonly number[]); const s=(i:number)=>a[i] as string;
    const key=operation==='readText'?'readFile':operation==='writeText'?'writeFile':operation;
    check(typeof provider[key]==='function','filesystem operation unavailable');
    let result: Value;
    switch(operation) {
        case 'readFile': result=value('[]byte',await provider.readFile!(path,signal));break;
        case 'readFileRange': result=value('[]byte',await provider.readFileRange!(path,n(1),n(2),signal));break;
        case 'readText': result=value('string',readText(await provider.readFile!(path,signal)));break;
        case 'writeFile': await provider.writeFile!(path,b(1),signal);result=value('bool',true);break;
        case 'writeText': await provider.writeFile!(path,textBytes(s(1)),signal);result=value('bool',true);break;
        case 'writeFileRange': await provider.writeFileRange!(path,b(1),n(2),signal);result=value('bool',true);break;
        case 'appendFile': await provider.appendFile!(path,b(1),signal);result=value('bool',true);break;
        case 'truncateFile': await provider.truncateFile!(path,n(1),signal);result=value('bool',true);break;
        case 'createFile': await provider.createFile!(path,signal);result=value('bool',true);break;
        case 'removeFile': await provider.removeFile!(path,signal);result=value('bool',true);break;
        case 'copyFile': await provider.copyFile!(path,s(1),signal);result=value('bool',true);break;
        case 'rename': await provider.rename!(path,s(1),signal);result=value('bool',true);break;
        case 'exists': result=value('bool',await provider.exists!(path,signal));break;
        case 'isFile': result=value('bool',await provider.isFile!(path,signal));break;
        case 'isDirectory': result=value('bool',await provider.isDirectory!(path,signal));break;
        case 'fileSize': result=value('int',await provider.fileSize!(path,signal));break;
        case 'fileInfo': {const i=await provider.fileInfo!(path,signal);result=value('(bool,int,int)',[i.directory,i.size,i.modifiedMs]);break;}
        case 'createDirectory': await provider.createDirectory!(path,signal);result=value('bool',true);break;
        case 'readDirectory': result=value('[]string',await provider.readDirectory!(path,signal));break;
        case 'removeDirectory': await provider.removeDirectory!(path,signal);result=value('bool',true);break;
    }
    fsResult(r.functionId,result); return result;
}
