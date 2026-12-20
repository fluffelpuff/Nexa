import http from 'node:http';
import { spawn } from 'node:child_process';
import { readFile, mkdtemp, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve, extname } from 'node:path';
import { fileURLToPath } from 'node:url';
const root = fileURLToPath(new URL('../', import.meta.url)), assets = process.argv[2], installed = process.argv[3];
const candidates = [
    process.env.NEXA_BROWSER, '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', '/usr/bin/chromium', '/usr/bin/chromium-browser', '/usr/bin/google-chrome'
].filter(Boolean);
const browser = candidates.find(existsSync);
if (!browser)
    throw Error('Set NEXA_BROWSER to a Chromium/Chrome executable');
const profile = await mkdtemp(join(tmpdir(), 'nexa-sdk-'));
let report;
const done = new Promise(
    /**
     * Captures the completion resolver used by browser result and failure handlers.
     * @param {Function} r - Promise resolver.
     * @returns {Function} Stored resolver.
     */
    r => report = r);
const server = http.createServer(
    /**
     * Serves the local browser harness, assets and SDK files or accepts the test result.
     * @param {import("node:http").IncomingMessage} req - HTTP request.
     * @param {import("node:http").ServerResponse} res - HTTP response.
     * @returns {Promise<void>} Writes the response; failures are mapped to HTTP 404.
     */
    async (req, res) => {
        try {
            const p = new URL(req.url, 'http://localhost').pathname;
            if (p === '/result' && req.method === 'POST') {
                let s = '';
                for await (const chunk of req)
                    s += chunk;
                res.end('ok');
                report(s);
                return;
            }
            if (p === '/') {
                res.setHeader('content-type', 'text/html');
                res.end('<!doctype html><meta charset=utf-8><script type=module src=/tests/browser.mjs></script>');
                return;
            }
            const base = p.startsWith('/assets/') ? assets : (installed && p.startsWith('/dist/') ? installed : root);
            const rel = p.startsWith('/assets/') ? p.slice(8) : p.slice(1);
            // Reject traversal-like paths before resolving a local fixture file.
            if (!base || !/^[-A-Za-z0-9_./]+$/.test(rel) || rel.includes('..'))
                throw Error('invalid path');
            const f = resolve(base, rel);
            res.setHeader('content-type', extname(f) === '.wasm' ? 'application/wasm' : extname(f) === '.js' || extname(f) === '.mjs' ? 'text/javascript' : 'application/octet-stream');
            res.end(await readFile(f));
        }
        catch {
            res.statusCode = 404;
            res.end();
        }
    });
await new Promise(
    /**
     * Starts the loopback HTTP server on an ephemeral port.
     * @param {Function} r - Promise resolver called on listen.
     * @returns {import("node:http").Server} Server instance.
     */
    r => server.listen(0, '127.0.0.1', r));
const url = `http://127.0.0.1:${server.address().port}/` + (assets ? '?real' : '');
const args = ['--headless', '--disable-dev-shm-usage', '--disable-gpu', '--no-proxy-server', '--disable-background-networking', '--no-first-run', `--user-data-dir=${profile}`, url];
// Root-only browser launches require this exception; use an ordinary user for local testing.
if (process.getuid?.() === 0)
    args.unshift('--no-sandbox');
const child = spawn(browser, args, { stdio: 'ignore' });
child.on('error',
    /**
     * Reports browser process launch failure.
     * @param {Error} e - Child process error.
     * @returns {void} Resolves the completion promise.
     */
    e => report('FAIL ' + e.message));
child.on('exit',
    /**
     * Reports premature browser exit.
     * @param {number|null} code - Child exit code.
     * @returns {void} Resolves the completion promise.
     */
    code => report('FAIL browser exited ' + code));
const timer = setTimeout(
    /**
     * Reports failure when the browser exceeds the test deadline.
     * @returns {void} Resolves the completion promise.
     */
    () => report('FAIL browser timeout'), 30000);
try {
    const result = await done;
    console.log(result);
    if (result !== 'PASS')
        process.exitCode = 1;
}
finally {
    clearTimeout(timer);
    child.kill();
    server.close();
    await new Promise(
        /**
         * Allows the browser process a short cleanup interval.
         * @param {Function} r - Promise resolver.
         * @returns {object} Timeout handle.
         */
        r => setTimeout(r, 200));
    await rm(profile, { recursive: true, force: true }).catch(
        /**
         * Ignores temporary-profile cleanup failure.
         * @returns {void}
         */
        () => { });
}
