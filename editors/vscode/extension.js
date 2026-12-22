'use strict';
const vscode = require('vscode');
const {complete} = require('./completion');
const fs = require('node:fs/promises');
const path = require('node:path');
const os = require('node:os');
const {execFile} = require('node:child_process');
const {promisify} = require('node:util');
const run = promisify(execFile);

async function formatDocument(document, token) {
  if (token.isCancellationRequested || !vscode.workspace.isTrusted) return [];
  const source = document.getText(), version = document.version;
  const folder = vscode.workspace.getWorkspaceFolder(document.uri);
  const cwd = folder?.uri.fsPath || (document.uri.scheme === 'file' ? path.dirname(document.uri.fsPath) : os.tmpdir());
  let compiler = vscode.workspace.getConfiguration('nexa', document.uri).get('compilerPath', 'nexac');
  const binary = process.platform === 'win32' ? 'nexac.exe' : 'nexac';
  if (compiler === 'nexac') {
    const local = path.join(cwd, 'target', 'release', binary);
    try { await fs.access(local); compiler = local; } catch { compiler = binary; }
  } else if (compiler.includes('/') || compiler.includes('\\')) {
    compiler = path.resolve(cwd, compiler);
  }
  const abort = new AbortController();
  const cancel = token.onCancellationRequested(() => abort.abort());
  let temporary;
  try {
    if (token.isCancellationRequested) return [];
    temporary = await fs.mkdtemp(path.join(os.tmpdir(), 'nexa-fmt-'));
    const file = path.join(temporary, 'source.' + document.languageId);
    await fs.writeFile(file, source, 'utf8');
    // nexac fmt rewrites a file. Never pass the actual editor document to it.
    await run(compiler, ['fmt', file], {cwd, signal:abort.signal, timeout:30000, windowsHide:true});
    const formatted = await fs.readFile(file, 'utf8');
    if (token.isCancellationRequested || document.version !== version || formatted === source) return [];
    return [vscode.TextEdit.replace(new vscode.Range(document.positionAt(0), document.positionAt(source.length)), formatted)];
  } catch (error) {
    if (!token.isCancellationRequested) vscode.window.showErrorMessage('Nexa formatting failed: ' + (error.stderr?.trim() || error.message) + '. Check nexa.compilerPath.');
    return [];
  } finally {
    cancel.dispose();
    if (temporary) await fs.rm(temporary, {recursive:true, force:true});
  }
}
function activate(context) {
  const provider = {
    provideCompletionItems(document, position, token) {
      if (token.isCancellationRequested) return [];
      return complete(document.getText(), document.offsetAt(position), document.languageId).map(suggestion => {
        const item = new vscode.CompletionItem(suggestion.name, vscode.CompletionItemKind[suggestion.kind]);
        item.detail = suggestion.detail;
        item.range = new vscode.Range(document.positionAt(suggestion.start),document.positionAt(suggestion.end));
        return item;
      });
    }
  };
  const nx = [{language:'nxpp'}, {language:'nxsh'}];
  context.subscriptions.push(vscode.languages.registerCompletionItemProvider(nx,provider,':','@','#','"','/','(',','));
  context.subscriptions.push(vscode.languages.registerCompletionItemProvider([{language:'nxasm'}],provider,'.','"','/'));
  context.subscriptions.push(vscode.languages.registerDocumentFormattingEditProvider(nx,{provideDocumentFormattingEdits(document, options, token) {
    return formatDocument(document, token);
  }}));
}
module.exports = {activate};
