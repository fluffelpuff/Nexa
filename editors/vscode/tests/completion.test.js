'use strict';
const assert = require('node:assert/strict');
const {test} = require('node:test');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const os = require('node:os');
const {complete} = require('../completion');
const root = path.join(__dirname, '..');
const pkg = require('../package.json');

function at(source, language) {
  const offset = source.indexOf('|');
  assert.notEqual(offset, -1);
  return complete(source.replace('|', ''), offset, language);
}
const names = (source, language) => at(source, language).map(s => s.name);

test('all three languages activate completion and package snippets', () => {
  const registered = [], formatters = [];
  const vscode = {languages:{registerCompletionItemProvider(selectors, provider, ...triggers) {
    registered.push({selectors,provider,triggers}); return {dispose(){}};
  }, registerDocumentFormattingEditProvider(selectors,provider) {
    formatters.push({selectors,provider}); return {dispose(){}};
  }}, CompletionItemKind:{Function:3}, CompletionItem:class {constructor(label,kind){this.label=label;this.kind=kind;}},
  Range:class {constructor(start,end){this.start=start;this.end=end;}}};
  const sandbox = {module:{exports:{}}, require(name){
    if (name === 'vscode') return vscode;
    if (name === './completion') return {complete};
    if (name.startsWith('node:')) return require(name);
    throw Error(name);
  }};
  vm.runInNewContext(fs.readFileSync(path.join(root,'extension.js'),'utf8'),sandbox);
  const context = {subscriptions:[]};
  sandbox.module.exports.activate(context);
  assert.equal(registered.flatMap(r=>r.selectors.map(s=>s.language)).join(','),'nxpp,nxsh,nxasm');
  assert.ok(registered[0].triggers.includes(':'));
  assert.ok(registered[0].triggers.includes('#'));
  assert.ok(registered[1].triggers.includes('.'));
  assert.equal(formatters[0].selectors.map(s=>s.language).join(','),'nxpp,nxsh');
  assert.equal(context.subscriptions.length,3);
  const {provider} = registered[1];
  for (const language of ['nxpp','nxsh','nxasm']) {
    assert.ok(pkg.activationEvents.includes(`onLanguage:${language}`));
    const snippet = pkg.contributes.snippets.find(s=>s.language===language);
    assert.ok(Object.keys(JSON.parse(fs.readFileSync(path.join(root,snippet.path),'utf8'))).length);
    const grammar = pkg.contributes.grammars.find(g=>g.language===language);
    assert.ok(JSON.parse(fs.readFileSync(path.join(root,grammar.path),'utf8')).patterns.length);
  }
  const doc = {getText:()=> 'CallNS',offsetAt:p=>p,positionAt:p=>p,languageId:'nxasm'};
  const items = provider.provideCompletionItems(doc,6,{isCancellationRequested:false});
  assert.equal(items[0].label,'CallNSI');
  assert.equal(items[0].range.start,0);
  assert.equal(items[0].range.end,6);
  assert.equal(provider.provideCompletionItems(doc,6,{isCancellationRequested:true}).length,0);
});

test('assembly completion covers exactly the instruction dispatcher, not unsupported wire instructions', () => {
  const compiler = fs.readFileSync(path.join(root,'../../crates/nexa-compiler/src/assembly.rs'),'utf8');
  const dispatcher = compiler.split('fn instruction(')[1].split('unsupported assembly instruction')[0];
  const expected = [...new Set([...dispatcher.matchAll(/"([A-Z][A-Za-z]+)"(?=\s*(?:\||=>))/g)].map(m=>m[1]))].sort();
  const suggestions = at('|','nxasm').filter(s=>s.detail==='NexaAssembly instruction').map(s=>s.name).sort();
  assert.equal(expected.length,85);
  assert.deepEqual(suggestions,expected);
  assert.ok(names('fn Main() -> void { VStackJ|','nxasm').includes('VStackJoin'));
  assert.ok(names('locals(NsiSub|)','nxasm').includes('NsiSubscription'));
  assert.ok(names('locals(call|)','nxasm').includes('callable'));
  assert.ok(!names('|','nxasm').includes('featureAvailable'));
  assert.ok(!names('|','nxasm').includes('component'));
  const wireNames = compiler.split('const OPCODE_NAMES:')[1].split('];')[0];
  const targets = [...new Set([...wireNames.matchAll(/"([A-Z][A-Za-z]+)"/g)].map(m=>m[1]).concat('JumpFalseBlock'))].sort();
  assert.deepEqual(names('RestrictOpcode |','nxasm').sort(),targets);
  assert.deepEqual(names('RestrictOpcode Feature(0x100), S|','nxasm'),['SKIP']);
});

test('NSI contract aliases and assembly declarations are indexed lexically', () => {
  const registry = 'registry { 0x1:0x2 Echo@1.0 (int) -> int = NSI_ECHO; 0x1:0x2 event Ready@1.0 (int) = NSI_READY }\n';
  for (const lang of ['nxpp','nxsh','nxasm']) {
    const source = lang === 'nxasm' ? registry : '#registry\n\t0x1:0x2 Echo@1.0 (int) -> int = NSI_ECHO\n\t0x1:0x2 event Ready@1.0 (int) = NSI_READY\n#end\n';
    assert.deepEqual(names(source+'NSI_|',lang),['NSI_ECHO','NSI_READY']);
    assert.deepEqual(names(source+(lang === 'nxasm' ? '// NSI_|' : '/** NSI_| **/'),lang),[]);
    assert.deepEqual(names(source+'"NSI_|"',lang),[]);
  }
  const local = 'fn F() {\n\t#registryl 0x1:0x2 Echo@1.0 (int) -> int = NSI_LOCAL\n';
  assert.deepEqual(names(local+'NSI_|\n}\n','nxpp'),['NSI_LOCAL']);
  assert.deepEqual(names(local+'}\nNSI_|','nxpp'),[]);
  const assembly = 'struct Pair { first int; } context Counter@1.0 { slot n int private private; } vstack Worker@1.0 { entry Work; } state Total int = 0; fn Work() -> void { Return; }\n';
  const all = names(assembly+'|','nxasm');
  for (const name of ['Pair','Counter','Worker','Total','Work']) assert.ok(all.includes(name),name);
});

test('system functions and existing high-level completions remain available', () => {
  for (const lang of ['nxpp','nxsh']) {
    const all = names('|',lang);
    for (const name of ['#registry','featureAvailable','feature','restrictOpcode','restrictFeature','subscribeNSI','unsubscribeNSI','subscribeHost','unsubscribeHost','TRAP','SKIP']) assert.ok(all.includes(name),name);
    assert.ok(!all.includes('CallNSI'));
    assert.deepEqual(names('@use text\nfn Main(){ text::Pr| }',lang),['Print','PrintLine']);
    assert.deepEqual(names('@use str "std/str|"',lang),['std/strings']);
    assert.deepEqual(names('"std/str|"',lang),[]);
  }
  assert.ok(names('|','nxsh').includes('component'));
  assert.ok(!names('|','nxpp').includes('component'));
});

test('assembly path and symbol completion preserves replacement ranges', () => {
  assert.deepEqual(names('CallHost "te|xt", Print;','nxasm'),['text']);
  const result = at('CallHost "text", Pr|intLine;','nxasm');
  assert.deepEqual(result.map(s=>s.name),['Print','PrintLine']);
  assert.equal(result[1].start,'CallHost "text", '.length);
  assert.equal(result[1].end,'CallHost "text", PrintLine'.length);
  assert.deepEqual(names('CallImport "std/strings", To|','nxasm'),['ToLower','ToUpper']);
  assert.deepEqual(names('CallImport "text", Pr|','nxasm'),[]);
  assert.deepEqual(names('CallHost "std/strings", To|','nxasm'),[]);
  assert.deepEqual(names('CallImport "unknown", Pr|','nxasm'),[]);
  assert.deepEqual(names('Const "te|xt";','nxasm'),[]);
  assert.deepEqual(names('// CallHost "te|xt"','nxasm'),[]);
});


test('new imports, qualified modules, directives and comments', () => {
  for (const lang of ['nxpp','nxsh']) {
    assert.deepEqual(names('@use(\n\ttext,\n\tmath,\n)\nmath::Ab|',lang),['Abs']);
    assert.deepEqual(names('@use std::strings\nstrings::To|',lang),['ToLower','ToUpper']);
    assert.deepEqual(names('@use enc "std/strings"\nenc::To|',lang),['ToLower','ToUpper']);
    assert.deepEqual(names('@use std::str|',lang),['std::strings']);
    assert.deepEqual(names('@use(\n\tstd::str|',lang),['std::strings']);
    assert.deepEqual(names('@use text\ntext.Pr|',lang),[]);
    assert.deepEqual(names('@use text\n/**\ntext::Pr|\n**/',lang),[]);
    assert.deepEqual(names('#reg|',lang),['#registry','#registryl']);
    assert.deepEqual(names('#dyn|',lang),['#dynlib','#dynlibl']);
    assert.deepEqual(names('#diagnostic ig|',lang),['ignore']);
    assert.deepEqual(names('#opcode\n\tCallHost "te|xt", Print\n#end',lang),['text']);
    assert.deepEqual(names('#opcodel RestrictOpcode CallNSI, S|',lang),['SKIP']);
    assert.ok(names('#opcode\n\tVStackJ|\n#end',lang).includes('VStackJoin'));
    assert.ok(!names('#opcode\n\tConst int 1\n#end\nVStackJ|',lang).includes('VStackJoin'));
    assert.ok(!names('|',lang).includes('#anlang'));
    assert.ok(names('const int MAX = 42;\nMA|',lang).includes('MAX'));
    const replacement = at('@use text\ntext::Pr|intLine',lang).find(s=>s.name==='PrintLine');
    assert.equal(replacement.start,'@use text\ntext::'.length);
    assert.equal(replacement.end,'@use text\ntext::PrintLine'.length);
  }
  for (const keyword of ['viewnml','viewnxdart','onevent']) assert.ok(names('|','nxsh').includes(keyword));
  assert.ok(!names('|','nxsh').includes('view'));
});

test('NX language configuration and snippets use canonical syntax', () => {
  for (const lang of ['nxpp','nxsh']) {
    const conf = pkg.contributes.configurationDefaults['['+lang+']'];
    assert.equal(conf['editor.insertSpaces'],false);
    assert.equal(conf['editor.detectIndentation'],false);
    assert.equal(conf['editor.defaultFormatter'],'nexa-local.nexa-languages');
    const snippets = require('../snippets/'+lang+'.json');
    const all = Object.values(snippets).flatMap(s=>s.body).join('\n');
    assert.match(all,/@use/);
    assert.match(all,/#registry/);
    assert.match(all,/#opcode/);
    assert.doesNotMatch(all,/\bimport |:=|\bview \{/);
    const grammar = require('../syntaxes/'+lang+'.tmLanguage.json');
    assert.equal(grammar.repository.comment.begin,'/\\*\\*');
    assert.equal(grammar.repository.comment.end,'\\*\\*/');
    assert.equal(grammar.repository.import.match,'@use\\b');
    assert.ok(grammar.repository['compiler-directive'].match.includes('registryl'));
  }
  const nx = require('../language-configuration.json');
  const nxasm = require('../assembly-language-configuration.json');
  assert.deepEqual(nx.comments.blockComment,['/**','**/']);
  assert.equal(nxasm.comments.lineComment,'//');
  assert.equal(pkg.contributes.languages.find(l=>l.id==='nxasm').configuration,'./assembly-language-configuration.json');
});

test('formatter calls the compiler on a temporary buffer and never rewrites the document', async () => {
  let formatter, executed, temporary, errors = [], version = 1, trusted = true;
  const directory = fs.mkdtempSync(path.join(os.tmpdir(),'nexa-extension-test-'));
  const original = 'fn Main(){ int x=1; }';
  const expected = 'fn Main() {\n\tint x = 1;\n}\n';
  const actual = path.join(directory,'actual.nxpp');
  fs.writeFileSync(actual, 'saved version');
  const uri = {scheme:'file',fsPath:actual};
  const doc = {getText:()=>original,positionAt:p=>p,languageId:'nxpp',uri,get version(){return version;}};
  const token = {isCancellationRequested:false,onCancellationRequested(){return {dispose(){}};}};
  const vscode = {languages:{registerCompletionItemProvider(){return {dispose(){}};},registerDocumentFormattingEditProvider(selectors, provider){formatter=provider;return {dispose(){}};}},
    workspace:{get isTrusted(){return trusted;},getWorkspaceFolder:()=>({uri:{fsPath:directory}}),getConfiguration:()=>({get:()=> './nexac'})},
    window:{showErrorMessage:m=>errors.push(m)},Range:class {constructor(start,end){this.start=start;this.end=end;}},TextEdit:{replace:(range,text)=>({range,text})}};
  const sandbox = {module:{exports:{}},AbortController,process,require(name){
    if(name==='vscode') return vscode;
    if(name==='./completion') return {complete};
    if(name==='node:child_process') return {execFile(command,args,options,callback){
      executed={command,args,options}; temporary=args[1];
      assert.equal(fs.readFileSync(temporary,'utf8'),original);
      fs.writeFileSync(temporary,expected); callback(null,'','');
    }};
    return require(name);
  }};
  try {
    vm.runInNewContext(fs.readFileSync(path.join(root,'extension.js'),'utf8'),sandbox);
    sandbox.module.exports.activate({subscriptions:[]});
    const edits = await formatter.provideDocumentFormattingEdits(doc,{},token);
    assert.equal(edits.length,1);
    assert.equal(edits[0].text,expected);
    assert.equal(edits[0].range.end,original.length);
    assert.equal(executed.command,path.join(directory,'nexac'));
    assert.equal(executed.args[0],'fmt');
    assert.equal(path.extname(temporary),'.nxpp');
    assert.equal(fs.existsSync(temporary),false);
    assert.equal(fs.readFileSync(actual,'utf8'),'saved version');
    assert.equal(errors.length,0);
    trusted=false;
    executed=null;
    assert.equal((await formatter.provideDocumentFormattingEdits(doc,{},token)).length,0);
    assert.equal(executed,null);
  } finally { fs.rmSync(directory,{recursive:true,force:true}); }
});


test('module event syntax is available in both NX profiles', () => {
  for (const language of ['nxpp','nxsh']) {
    for (const word of ['event','onevent','emit']) assert.ok(names('|',language).includes(word));
    const source = 'event Changed(int value);\nonevent Received(string data) {}\nfn Main() {\n\temit Ch|\n}';
    const match = at(source,language).find(item=>item.name==='Changed');
    assert.equal(match.kind,'Event');
    assert.ok(names('onevent Received(string data) {}\nRe|',language).includes('Received'));
  }
});
