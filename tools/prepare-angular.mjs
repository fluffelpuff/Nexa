#!/usr/bin/env node
/** Build the framework-neutral Nexa SDK and stage browser assets for an Angular checkout. */
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, existsSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));

/**
 * Run a build subprocess in the provided working directory.
 * @param {string} command - Executable name or absolute path.
 * @param {string[]} args - Argument vector.
 * @param {string} cwd - Working directory.
 * @returns {void} Inherits the terminal streams.
 * @throws {Error} If launching or executing the subprocess fails.
 */
function run(command, args, cwd) {
    const result = spawnSync(command, args, { cwd, stdio: 'inherit' });
    if (result.error) throw result.error;
    if (result.status !== 0) throw new Error(`${command} failed (${result.status ?? result.signal})`);
}

/**
 * Find a Python 3.11+ interpreter with TOML support.
 * @returns {string} Executable name or configured path.
 * @throws {Error} If no compatible interpreter is available.
 */
function python() {
    const candidates = process.env.NEXA_PYTHON ? [process.env.NEXA_PYTHON] : ['python3', 'python'];
    for (const executable of candidates) {
        const result = spawnSync(executable, ['-c', 'import sys,tomllib; assert sys.version_info >= (3,11)'], { stdio: 'ignore' });
        if (result.status === 0) return executable;
    }
    throw new Error('Python 3.11+ is required; set NEXA_PYTHON if necessary.');
}

/**
 * Execute npm with fixed build arguments, using its Node entry point when available.
 * @param {string[]} args - Fixed npm arguments.
 * @param {string} cwd - SDK package directory.
 * @returns {void} Installs or builds SDK files in cwd.
 * @throws {Error} If npm fails or cannot be found.
 */
function npm(args, cwd) {
    if (process.env.npm_execpath && /npm-cli\.js$/.test(process.env.npm_execpath)) {
        run(process.execPath, [process.env.npm_execpath, ...args], cwd);
    } else if (process.platform === 'win32') {
        // cmd.exe is needed for npm.cmd on Windows; only fixed arguments reach this command.
        run(process.env.ComSpec || 'cmd.exe', ['/d', '/s', '/c', `npm ${args.join(' ')}`], cwd);
    } else {
        run('npm', args, cwd);
    }
}

/**
 * Writes the guest and the worker into the compiled SDK as modules, which the SDK loads when an
 * application gives it neither a wasm nor a worker. Also leaves `nexavm.wasm` next to them.
 * @param {string} dist - Compiled SDK directory.
 * @param {Buffer} bytes - Validated `nexavm.wasm`.
 * @returns {void} Replaces `embedded-wasm.js`, `embedded-worker.js` and `nexavm.wasm` in dist.
 * @throws {Error} If the worker imports something other than a relative module of the SDK.
 */
function embedAssets(dist, bytes) {
    writeFileSync(join(dist, 'nexavm.wasm'), bytes);
    writeFileSync(join(dist, 'embedded-wasm.js'), `export const WASM_BASE64 = '${bytes.toString('base64')}';\n`);
    // The worker and everything it imports, each module after the modules it needs.
    const ordered = [];
    const visit = name => {
        if (ordered.some(([known]) => known === name)) return;
        const source = readFileSync(join(dist, name), 'utf8');
        if (/\bimport\s*\(|import\.meta/.test(source)) throw new Error(`${name} cannot be embedded`);
        const imports = [...source.matchAll(/^import\b[^;]*?\bfrom\s*'([^']*)';/gms)].map(match => match[1]);
        // The SDK rewrites exactly these single-quoted imports when it creates the worker.
        if ((source.match(/\bfrom\s*['"]/g) ?? []).length !== imports.length) throw new Error(`${name} has imports that cannot be embedded`);
        for (const specifier of imports) {
            if (!/^\.\/[a-z_]+\.js$/.test(specifier)) throw new Error(`${name} imports ${specifier}`);
            visit(specifier.slice(2));
        }
        ordered.push([name, source]);
    };
    visit('worker.js');
    writeFileSync(join(dist, 'embedded-worker.js'), `export const WORKER_MODULES = ${JSON.stringify(ordered)};\n`);
}

/**
 * Stage matching WASM, worker modules and fingerprint in a dedicated generated directory.
 * @param {string} checkout - Nexa source root containing the generated distribution.
 * @returns {string} Absolute browser asset directory.
 * @throws {Error} On missing artifacts, invalid WASM header or mismatched SDK fingerprint.
 * Replaces the previous generated assets only after all inputs have been copied successfully.
 */
export function stageAssets(checkout) {
    const dist = join(checkout, 'sdk', 'web', 'dist');
    const wasm = join(checkout, 'target', 'wasm32-unknown-unknown', 'release', 'nexavm.wasm');
    const fingerprint = readFileSync(join(checkout, 'ABI-FINGERPRINT'), 'utf8').trim();
    if (!/^[0-9a-f]{64}$/.test(fingerprint)) throw new Error('Invalid source fingerprint');
    const compiledFingerprint = readFileSync(join(dist, 'fingerprint.js'), 'utf8');
    if (!compiledFingerprint.includes(`'${fingerprint}'`) && !compiledFingerprint.includes(`"${fingerprint}"`)) {
        throw new Error('SDK fingerprint mismatch; rebuild the SDK');
    }
    // Reject a missing or malformed guest before replacing previously staged assets.
    const bytes = readFileSync(wasm);
    if (!WebAssembly.validate(bytes)) throw new Error('Invalid WASM runtime artifact');
    for (const required of ['index.js', 'worker.js', 'abi.js', 'codec.js', 'registry.js', 'protocol.js', 'references.js', 'fingerprint.js', 'index.d.ts']) {
        if (!existsSync(join(dist, required))) throw new Error(`Missing SDK output: ${required}`);
    }
    // Packing sdk/web ships the guest and the worker inside the SDK, so an application needs no files.
    embedAssets(dist, bytes);
    const output = join(checkout, 'target', 'angular');
    mkdirSync(output, { recursive: true });
    const next = mkdtempSync(join(output, '.assets-'));
    const assets = join(output, 'assets');
    const backup = `${next}-old`;
    try {
        for (const file of readdirSync(dist, { withFileTypes: true })) {
            if (file.isFile() && file.name.endsWith('.js') && !file.name.startsWith('embedded-')) copyFileSync(join(dist, file.name), join(next, file.name));
        }
        copyFileSync(wasm, join(next, 'nexavm.wasm'));
        copyFileSync(join(checkout, 'ABI-FINGERPRINT'), join(next, 'ABI-FINGERPRINT'));
        if (existsSync(assets)) renameSync(assets, backup);
        try {
            renameSync(next, assets);
        } catch (error) {
            if (existsSync(backup)) renameSync(backup, assets);
            throw error;
        }
        rmSync(backup, { recursive: true, force: true });
    } finally {
        rmSync(next, { recursive: true, force: true });
    }
    return assets;
}

/**
 * Instantiate the trusted built guest using the SDK's real ABI compatibility checks.
 * @param {string} checkout - Nexa source root containing generated SDK and guest.
 * @returns {Promise<void>} Resolves after ABI version, arity and fingerprint validation.
 * @throws {Error} If the artifact is missing or incompatible. Executes only trusted build output.
 */
export async function validateGuest(checkout) {
    const wasm = join(checkout, 'target', 'wasm32-unknown-unknown', 'release', 'nexavm.wasm');
    const { Abi } = await import(pathToFileURL(join(checkout, 'sdk', 'web', 'dist', 'abi.js')).href);
    await Abi.create(await WebAssembly.compile(readFileSync(wasm)));
}

/**
 * Build the guest, install locked SDK dev dependencies, compile TypeScript and stage assets.
 * @returns {Promise<void>} Prints the generated directory on success.
 * @throws {Error} If any build step fails; Angular must not continue with stale assets.
 */
async function main() {
    const sdk = join(root, 'sdk', 'web');
    run(python(), ['tools/build_distribution.py', 'wasm'], root);
    npm(['ci', '--ignore-scripts', '--no-audit', '--no-fund'], sdk);
    npm(['run', 'build'], sdk);
    await validateGuest(root);
    console.log(`Nexa Angular assets: ${stageAssets(root)}`);
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
    try {
        await main();
    } catch (error) {
        console.error(error instanceof Error ? error.message : String(error));
        process.exitCode = 1;
    }
}
