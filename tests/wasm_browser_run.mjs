// Runs the self-contained WASM report in a headless browser and waits in real time for
// its PASS or FAIL marker. Usage: node tests/wasm_browser_run.mjs <browser> <report.html>
// Exits 0 only on PASS. The page reports back to a loopback server; no virtual time is
// used, so a slow machine cannot end the run before WebAssembly has finished compiling.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { readFile, mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const [browser, reportPath] = process.argv.slice(2);
if (!browser || !reportPath)
    throw Error('usage: node tests/wasm_browser_run.mjs <browser> <report.html>');
const page = await readFile(reportPath);
// Inserted before the test script: reports the final status of #result once it leaves
// PENDING, and any page error, including a syntax error that keeps the tests from starting.
const watcher = `<script>(() => {
    const out = document.getElementById('result');
    let sent = false;
    const send = text => {
        if (sent)
            return;
        sent = true;
        fetch('/result', { method: 'POST', body: text });
    };
    const status = () => {
        const value = out.getAttribute('data-status');
        if (value !== 'PENDING')
            send(value + ' ' + out.textContent);
    };
    addEventListener('error', e => send('FAIL page error: ' + e.message + ' at line ' + e.lineno));
    addEventListener('unhandledrejection', e => send('FAIL unhandled rejection: ' + e.reason));
    new MutationObserver(status).observe(out, { attributes: true, attributeFilter: ['data-status'] });
})();</script>`;
const html = page.toString('utf8');
const at = html.indexOf('<script>');
if (at < 0)
    throw Error('report has no test script');
const served = Buffer.from(html.slice(0, at) + watcher + html.slice(at), 'utf8');
const profile = await mkdtemp(join(tmpdir(), 'nexa-wasm-'));
let report;
const done = new Promise(r => report = r);
const server = http.createServer(async (req, res) => {
    const path = new URL(req.url, 'http://localhost').pathname;
    if (path === '/result' && req.method === 'POST') {
        let body = '';
        for await (const chunk of req)
            body += chunk;
        res.end('ok');
        report(body);
        return;
    }
    if (path === '/') {
        res.setHeader('content-type', 'text/html; charset=utf-8');
        res.end(served);
        return;
    }
    res.statusCode = 404;
    res.end();
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
const url = `http://127.0.0.1:${server.address().port}/`;
const args = ['--headless', '--disable-dev-shm-usage', '--disable-gpu', '--no-proxy-server', '--disable-background-networking', '--no-first-run', `--user-data-dir=${profile}`, url];
// Root-only browser launches require this exception; use an ordinary user for local testing.
if (process.getuid?.() === 0)
    args.unshift('--no-sandbox');
const child = spawn(browser, args, { stdio: 'ignore' });
child.on('error', e => report('FAIL browser launch: ' + e.message));
child.on('exit', code => report('FAIL browser exited ' + code));
const timer = setTimeout(() => report('FAIL browser timeout'), 600000);
try {
    const result = await done;
    console.log(result.length > 400 ? result.slice(0, 400) + '…' : result);
    if (!result.startsWith('PASS'))
        process.exitCode = 1;
}
finally {
    clearTimeout(timer);
    child.kill();
    server.close();
    await new Promise(r => setTimeout(r, 200));
    await rm(profile, { recursive: true, force: true }).catch(() => { });
}
