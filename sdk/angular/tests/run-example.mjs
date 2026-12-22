/** Serves the built Angular example and drives it in a headless browser. */
import http from 'node:http';
import { spawn } from 'node:child_process';
import { readFile, mkdtemp, rm } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve, extname } from 'node:path';

const site = process.argv[2];
const browser = [
    process.env.NEXA_BROWSER, '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/Applications/Chromium.app/Contents/MacOS/Chromium', '/usr/bin/chromium', '/usr/bin/chromium-browser',
    '/usr/bin/google-chrome'
].filter(Boolean).find(existsSync);
if (!site) throw Error('usage: run-example.mjs BUILT_SITE');
if (!browser) throw Error('Set NEXA_BROWSER to a Chromium/Chrome executable');

/**
 * Runs inside the page: clicks through the example and reports the outcome.
 * It is sent to the browser as source text, so it uses nothing from this module.
 * @returns {Promise<void>} Posts PASS or FAIL with the reason to /result.
 */
async function check() {
    const errors = [];
    const log = console.error;
    console.error = (...args) => { errors.push(args.map(String).join(' ')); log(...args); };
    addEventListener('error', event => errors.push(event.message));
    const wait = ms => new Promise(done => setTimeout(done, ms));
    const lines = () => [...document.querySelectorAll('h2, p')].map(element => element.textContent);
    const shows = async (expected, times = 1) => {
        for (let i = 0; i < 200; i++) {
            if (lines().filter(line => line === expected).length >= times) return;
            await wait(50);
        }
        throw Error(`"${expected}" not shown; page: ${lines().join(' | ')}; ${errors.join('; ')}`);
    };
    const click = label => {
        const button = [...document.querySelectorAll('button')].find(element => element.textContent === label);
        if (!button) throw Error(`no button "${label}"`);
        button.click();
    };
    let outcome = 'PASS';
    try {
        // A component of the application with a property and a slot.
        await shows('Counter');
        await shows('Count: 1');
        click('Add one');
        await shows('Count: 2');
        // A host function written in Angular.
        click('Double in Angular');
        await shows('Count: 4');
        // A host event. The program subscribes after its first timer tick.
        await wait(1000);
        click('Add 10 from Angular');
        await shows('Count: 14');
        await shows('More than ten');
        // A program that links a library the host supplied without naming its path, and
        // the same program with the library inside.
        await shows('Tripled: 42', 2);
        // Arguments and environment variables the page passes; index 0 is the program itself.
        await shows('Arguments: 3, city: Köln');
        // A program that uses a feature the application switched off is stopped.
        for (let i = 0; i < 200 && !lines().some(line => line.startsWith('Stopped: ')); i++) await wait(50);
        const stopped = lines().find(line => line.startsWith('Stopped: '));
        if (!stopped || !stopped.includes('loop.unlimited')) throw Error(`blocked program not stopped as expected: ${stopped}`);
        if (errors.length) throw Error(errors.join('; '));
    } catch (error) {
        outcome = `FAIL ${error.message}`;
    }
    await fetch('/result', { method: 'POST', body: outcome });
}

const types = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm' };
let report;
const done = new Promise(resolver => { report = resolver; });
const server = http.createServer(async (request, response) => {
    try {
        const path = new URL(request.url, 'http://localhost').pathname;
        if (path === '/result' && request.method === 'POST') {
            let body = '';
            for await (const chunk of request) body += chunk;
            response.end('ok');
            report(body);
            return;
        }
        if (path === '/__check.js') {
            response.setHeader('content-type', 'text/javascript');
            response.end(`(${check})();`);
            return;
        }
        const name = path === '/' ? 'index.html' : path.slice(1);
        // Reject traversal-like paths before resolving a file of the site.
        if (!/^[-A-Za-z0-9_./]+$/.test(name) || name.includes('..')) throw Error('invalid path');
        let content = await readFile(resolve(site, name));
        if (name === 'index.html') content = content.toString().replace('</body>', '<script src="/__check.js"></script></body>');
        response.setHeader('content-type', types[extname(name)] ?? 'application/octet-stream');
        response.end(content);
    } catch {
        response.statusCode = 404;
        response.end();
    }
});
await new Promise(listening => server.listen(0, '127.0.0.1', listening));

const profile = await mkdtemp(join(tmpdir(), 'nexa-angular-'));
const args = ['--headless', '--disable-dev-shm-usage', '--disable-gpu', '--no-proxy-server',
    '--disable-background-networking', '--no-first-run', `--user-data-dir=${profile}`,
    `http://127.0.0.1:${server.address().port}/`];
// Root-only browser launches require this exception; use an ordinary user for local testing.
if (process.getuid?.() === 0) args.unshift('--no-sandbox');
const child = spawn(browser, args, { stdio: 'ignore' });
child.on('error', error => report(`FAIL ${error.message}`));
child.on('exit', code => report(`FAIL browser exited ${code}`));
const timer = setTimeout(() => report('FAIL browser timeout'), 60000);
try {
    const result = await done;
    console.log(result === 'PASS' ? 'Angular example passed in the browser.' : result);
    if (result !== 'PASS') process.exitCode = 1;
} finally {
    clearTimeout(timer);
    child.kill();
    server.close();
    server.closeAllConnections();
    await new Promise(closed => setTimeout(closed, 200));
    await rm(profile, { recursive: true, force: true }).catch(() => {});
}
