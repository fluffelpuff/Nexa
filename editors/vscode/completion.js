'use strict';
const catalog = require('./completion-catalog.json');
const keywords = '@use fn async await export specialize return if else for range switch case default break continue defer const type struct interface true false nil some none event onevent emit'.split(' ');
const types = 'int byte float64 bool string error map'.split(' ');
const systemWords = 'event state store persist void TRAP SKIP callable HostSubscription NsiSubscription any numeric comparable'.split(' ');
const systemFunctions = 'featureAvailable feature restrictOpcode restrictFeature subscribeNSI unsubscribeNSI subscribeHost unsubscribeHost LoadLib ResolveFromLib HasChunk ReadChunk'.split(' ');
const assemblyWords = 'import fn async export locals registry event state struct type context vstack slot entry member public private TRAP SKIP true false nil'.split(' ');
const assemblyTypes = 'void callable HostSubscription NsiSubscription any numeric comparable'.split(' ');
const assemblyOps = 'Const LoadLocal StoreLocal LoadState StoreState Add Sub Mul Div Rem Neg Eq Lt Le Not And Or Call AwaitCall DeferCall FunctionRef Jump JumpFalse JumpFalseBlock LoopEnter LoopBack Pop Return ToText Concat Convert Make Field SetField Index Len Append SetIndex RemoveKey IsSome UnwrapOr Unwrap Slice RangeKey RangeValue ErrorNew ErrorMessage RefEqual CallIndirect AwaitIndirect ContextCreate ContextLoad ContextStore ContextFunctionRef CallContext AwaitContext VStackCreate VStackSetBudget VStackStart VStackStatus VStackCancel VStackYield VStackSuspend VStackResume VStackJoin VStackFunctionRef CallHost AwaitHost CallImport AwaitImport DeferImport FunctionRefImport CallNSI AwaitNSI SubscribeNSI SubscribeHost UnsubscribeHost UnsubscribeNSI Feature RestrictOpcode Info HasChunk ReadChunk JitMark JitEnd TakeLocal TakeIndex'.split(' ');
// These wire opcodes can be restricted, but are not standalone instructions in the Assembly frontend.
const restrictionOps = [...assemblyOps, 'Emit', 'ScheduleTimer', 'CancelTimer', 'CancelTask'];
const assemblyCalls = new Set(['CallImport','AwaitImport','DeferImport','FunctionRefImport','CallHost','AwaitHost']);
const uiWords = 'component viewnml viewnxdart state computed store persist event emit slot timer on onevent'.split(' ');
const directives = '#define #undef #if #elif #else #ifdef #ifndef #end #assert #error #warning #message #diagnostic #switch #case #default #opcode #opcodel #registry #registryl #dynlib #dynlibl #embed #embedl'.split(' ');
const owns = (object, key) => Object.prototype.hasOwnProperty.call(object, key);
const callPaths = op => Object.keys(catalog).filter(path => op.endsWith('Host') ? path === 'text' : path !== 'text');

// A deliberately lexical index, not a second Nexa parser or type checker.
function tokenize(source, language) {
  const tokens = [];
  const re = language === 'nxasm'
    ? /\/\/[^\r\n]*|"(?:\\[^\r\n]|[^"\\\r\n])*(?:"|\\)?|[A-Za-z_][A-Za-z0-9_]*|[^\s]/g
    : /\/\*\*[\s\S]*?(?:\*\*\/|$)|"(?:\\[^\r\n]|[^"\\\r\n])*(?:"|\\)?|[@#]?[A-Za-z_][A-Za-z0-9_]*|::|[^\s]/g;
  for (const match of source.matchAll(re)) {
    const value = match[0];
    const kind = (language === 'nxasm' ? value.startsWith('//') : value.startsWith('/**')) ? 'comment' : value.startsWith('"') ? 'string' : /^[@#]?[A-Za-z_]/.test(value) ? 'word' : 'symbol';
    tokens.push({value, kind, start: match.index, end: match.index + value.length});
  }
  return tokens;
}
function inInlineAssembly(tokens, offset, source) {
  const directive = tokens.filter(t => t.start < offset && t.kind === 'word' && t.value.startsWith('#')).pop();
  return directive?.value === '#opcode' || (directive?.value === '#opcodel' && !source.slice(directive.end,offset).includes('\n'));
}
function indexSource(tokens, language, source, offset) {
  const imports = new Map(), paths = new Map(), declarations = new Map();
  const code = tokens.filter(t => t.kind !== 'comment');
  let depth = 0, registryDepth = 0, directiveRegistry = false;
  const localAliases = [];
  const assembly = language === 'nxasm';
  function entry(i) {
    if (!assembly) {
      if (code[i]?.kind !== 'word') return -1;
      let alias = code[i++].value, path = alias;
      if (code[i]?.kind === 'string') {
        const token = code[i++];
        paths.set(token, null);
        if (/^"[A-Za-z0-9_./-]+"$/.test(token.value)) imports.set(alias, token.value.slice(1,-1));
      } else {
        while (code[i]?.value === '::' && code[i+1]?.kind === 'word') {
          alias = code[i+1].value;
          path += '/' + alias;
          i += 2;
        }
        if (!path.includes('/') && owns(catalog, 'std/' + path)) path = 'std/' + path;
        imports.set(alias, path);
      }
      return i;
    }
    let alias;
    if (code[i]?.kind === 'word') alias = code[i++].value;
    const token = code[i];
    if (token?.kind !== 'string') return -1;
    paths.set(token, null);
    if (/^"[A-Za-z0-9_./-]+"$/.test(token.value)) {
      const path = token.value.slice(1,-1);
      imports.set(alias || path.split('/').pop(), path);
    }
    return i + 1;
  }
  for (let i=0; i<code.length; i++) {
    const token = code[i];
    if (!assembly && (token.value === '#registry' || token.value === '#dynlib')) directiveRegistry = true;
    if (!assembly && token.value === '#end') directiveRegistry = false;
    if (!assembly && (directiveRegistry || token.value === '#registryl' || token.value === '#dynlibl')) {
      const lineEnd = source.indexOf('\n', token.start);
      if (token.value === '=' || token.value === '#registryl' || token.value === '#dynlibl') {
        const line = source.slice(token.start, lineEnd < 0 ? source.length : lineEnd);
        const alias = line.match(/=\s*([A-Za-z_][A-Za-z0-9_]*)/);
        if (alias) {
          if (depth === 0) declarations.set(alias[1], 'Reference');
          else if (token.start < offset) localAliases.push({name:alias[1],depth});
        }
      }
    }
    if (token.kind === 'string' && assemblyCalls.has(code[i-1]?.value) && (assembly || inInlineAssembly(tokens, token.start, source))) paths.set(token, code[i-1].value);
    if (token.kind === 'symbol') {
      if (token.value === '{') depth++;
      if (token.value === '}') {
        if (depth === registryDepth) registryDepth = 0;
        if (token.start < offset) {
          for (let j=localAliases.length-1; j>=0; j--) if (localAliases[j].depth >= depth) localAliases.splice(j,1);
        }
        depth = Math.max(0,depth-1);
      }
      if (registryDepth && depth === registryDepth && token.value === '=' && code[i+1]?.kind === 'word') {
        declarations.set(code[i+1].value, 'Reference');
      }
    }
    if (depth !== 0 || token.kind !== 'word') continue;
    if (assembly && token.value === 'registry' && code[i+1]?.value === '{') {
      registryDepth = 1;
    } else if (token.value === (assembly ? 'import' : '@use')) {
      if (code[i+1]?.value === '(') {
        let j=i+2;
        while (j<code.length && code[j].value !== ')') {
          if (code[j].value === (assembly ? ';' : ',')) { j++; continue; }
          const next = entry(j);
          if (next === -1) break;
          j=next;
        }
        i=code[j]?.value === ')' ? j : j-1;
      } else {
        const next=entry(i+1);
        if (next !== -1) i=next-1;
      }
    } else if (!assembly && token.value === 'const') {
      // A typed constant ends its declaration prefix with the name before '='.
      let j=i+1;
      while (j<code.length && code[j].value !== '=' && !/[\r\n]/.test(source.slice(code[j-1].end,code[j].start))) j++;
      if (code[j]?.value === '=' && code[j-1]?.kind === 'word') declarations.set(code[j-1].value, 'Constant');
    } else if (!assembly && !directiveRegistry && ['event','onevent'].includes(token.value) && code[i+1]?.kind === 'word' && code[i+2]?.value === '(') {
      declarations.set(code[i+1].value, 'Event');
    } else if ((assembly ? ['fn','type','struct','context','vstack','state'] : ['fn','type','struct','interface','component']).includes(token.value) && code[i+1]?.kind === 'word') {
      if (!assembly && token.value === 'fn' && code[i+2]?.value === '::') continue;
      declarations.set(code[i+1].value, token.value === 'fn' ? 'Function' : token.value === 'const' ? 'Constant' : token.value === 'state' ? 'Variable' : 'Class');
    }
  }
  for (const alias of localAliases) declarations.set(alias.name, 'Reference');
  return {imports,paths,declarations};
}
function complete(source, offset, language) {
  const tokens = tokenize(source, language);
  const index = indexSource(tokens, language, source, offset);
  const enclosing = tokens.find(t => t.start < offset && offset <= t.end && (t.kind === 'comment' || t.kind === 'string'));
  const result = (names, prefix, start, end, kind, detail) => names.filter(name => name.toLowerCase().startsWith(prefix.toLowerCase())).map(name => ({name,start,end,kind,detail}));
  if (enclosing?.kind === 'comment' && !(language !== 'nxasm' && enclosing.value.endsWith('**/') && offset === enclosing.end)) return [];
  if (enclosing?.kind === 'string') {
    const closed = /(?:^|[^\\])"$/.test(enclosing.value) && enclosing.value.length > 1;
    if (closed && offset === enclosing.end) {
      // Cursor after the closing quote is not inside the string.
    } else {
      if (!index.paths.has(enclosing)) return [];
      const start = enclosing.start+1, end = enclosing.end-(closed?1:0);
      if (offset > end) return [];
      const op = index.paths.get(enclosing);
      return result(op ? callPaths(op) : Object.keys(catalog),source.slice(start,offset),start,end,'Module','Nexa 1.0.0');
    }
  }
  const assembly = language === 'nxasm';
  if (!assembly) {
    // Bare imports and qualified paths use identifiers, not string replacements.
    const line = source.slice(0,offset).split(/\r?\n/).pop();
    const grouped = /@use\s*\([^)]*$/.test(source.slice(0,offset));
    const use = line.match(/@use(?:\s+|\s*\(\s*)([A-Za-z0-9_:]*)$/) || (grouped && line.match(/(?:^|,)\s*([A-Za-z0-9_:]*)$/));
    if (use) {
      const fragment = use[1];
      const start = offset-fragment.length;
      const end = offset+source.slice(offset).match(/^[A-Za-z0-9_:]*/)[0].length;
      const modules = [...new Set(Object.keys(catalog).flatMap(path => path.startsWith('std/') ? [path.slice(4),path.replaceAll('/','::')] : [path.replaceAll('/','::')]))];
      return result(modules,fragment,start,end,'Module','Nexa module');
    }
  }
  const prefix = source.slice(0,offset).match(assembly ? /[A-Za-z0-9_]*$/ : /[@#]?[A-Za-z0-9_]*$/)[0];
  const start = offset-prefix.length;
  const end = offset+source.slice(offset).match(/^[A-Za-z0-9_]*/)[0].length;
  const before = source.slice(0,start);
  const inlineAssembly = !assembly && inInlineAssembly(tokens, start, source);
  if (assembly || inlineAssembly) {
    const operand = before.match(/\b(CallImport|AwaitImport|DeferImport|FunctionRefImport|CallHost|AwaitHost)\s+"([A-Za-z0-9_./-]+)"\s*,\s*$/);
    if (operand) return callPaths(operand[1]).includes(operand[2]) ? result(catalog[operand[2]],prefix,start,end,'Function',operand[2]) : [];
    if (/\bRestrictOpcode\s+$/.test(before)) return result(restrictionOps,prefix,start,end,'Keyword','Opcode restriction target');
    if (/\bRestrictOpcode\s+(?:[A-Za-z_][A-Za-z0-9_]*|Feature\s*\(\s*(?:0x[0-9a-fA-F]+|[0-9]+)\s*\))\s*,\s*$/.test(before)) {
      return result(['TRAP','SKIP'],prefix,start,end,'Keyword','Opcode restriction mode');
    }
  }
  const member = before.match(assembly ? /\b([A-Za-z_][A-Za-z0-9_]*)\s*\.\s*$/ : /\b([A-Za-z_][A-Za-z0-9_]*)\s*::\s*$/);
  if (member) {
    if (/\.\s*$/.test(before.slice(0,member.index))) return [];
    const path = index.imports.get(member[1]);
    return path && owns(catalog,path) ? result(catalog[path],prefix,start,end,'Function',path) : [];
  }
  if (/\.\s*$/.test(before) || /::\s*$/.test(before)) return [];
  if (!assembly && inlineAssembly && !prefix.startsWith('#')) return result(assemblyOps,prefix,start,end,'Function','NexaAssembly instruction');
  if (!assembly && /#diagnostic\s+$/.test(before)) return result(['push','pop','warning','error','ignore'],prefix,start,end,'Keyword','Compiler diagnostic');
  const candidates = new Map();
  for (const word of language === 'nxasm' ? assemblyWords : [...keywords,...systemWords,...directives]) candidates.set(word,{kind:'Keyword',detail:'Nexa 1.0.0'});
  for (const word of language === 'nxasm' ? [...types,...assemblyTypes] : types) candidates.set(word,{kind:'TypeParameter',detail:'Nexa 1.0.0'});
  for (const word of language === 'nxasm' ? assemblyOps : systemFunctions) candidates.set(word,{kind:'Function',detail:language === 'nxasm' ? 'NexaAssembly instruction' : 'Nexa system function'});
  if (language === 'nxsh') for (const word of uiWords) candidates.set(word,{kind:'Keyword',detail:'NX#'});
  for (const [name,path] of index.imports) candidates.set(name,{kind:'Module',detail:path});
  for (const [name,kind] of index.declarations) candidates.set(name,{kind,detail:'Aktuelle Datei (lexikalisch)'});
  return [...candidates].filter(([name])=>name.toLowerCase().startsWith(prefix.toLowerCase())).map(([name,value])=>({name,start,end,...value}));
}
module.exports = {complete};
