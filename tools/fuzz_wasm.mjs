// Runs the programs written by tests/grammar_fuzz.rs in the WebAssembly VM.
// Each program was already checked against the native VM and the reference.
//
// Usage: node tools/fuzz_wasm.mjs DIRECTORY
// DIRECTORY holds the files of a test run with NEXA_FUZZ_WASM=DIRECTORY.
// The web SDK and nexavm.wasm must be built.
import { readFile, readdir } from "node:fs/promises";
import path from "node:path";
import { Abi } from "../sdk/web/dist/abi.js";
import { Writer, encodeValues } from "../sdk/web/dist/codec.js";
import { decodeExecution } from "../sdk/web/dist/protocol.js";

const root = path.join(import.meta.dirname, "..");
const directory = process.argv[2];
if (!directory) throw new Error("usage: node tools/fuzz_wasm.mjs DIRECTORY");

const wasm = await WebAssembly.compile(
    await readFile(path.join(root, "target/wasm32-unknown-unknown/release/nexavm.wasm")),
);
const names = (await readdir(directory)).filter((name) => name.endsWith(".nxb")).sort();
if (names.length === 0) throw new Error(`no programs in ${directory}`);

const NX_PLUS_PLUS = 0x2b;
const FUEL = 100_000;
const failures = [];
let stopped = 0;

for (const name of names) {
    const base = path.join(directory, name.slice(0, -4));
    const [id, expected] = (await readFile(`${base}.expect`, "utf8")).trim().split(" ");
    let actual;
    // A fresh instance for each program, so that nothing carries over.
    const abi = await Abi.create(wasm);
    try {
        abi.call({ op: "nexa_load_app_as", input: await readFile(`${base}.nxb`), args: [NX_PLUS_PLUS] });
        abi.call({ op: "nexa_link", args: [FUEL] });
    } catch (error) {
        failures.push(`${name}: cannot load: ${error.message}`);
        continue;
    }
    try {
        const call = encodeValues([], new Writer().id(BigInt(id)));
        const result = decodeExecution(abi.call({ op: "nexa_invoke", input: call }));
        const value = result.value?.value;
        actual = result.kind === "completed" && value === true ? "true" : `${result.kind} ${value}`;
    } catch (error) {
        actual = error.name === "VmError" ? "error" : `${error.name}: ${error.message}`;
    }
    if (expected === "error") stopped += 1;
    if (actual !== expected) failures.push(`${name}: expected ${expected}, got ${actual}`);
}

console.log(`WebAssembly VM: ${names.length} programs, ${stopped} stop with a runtime error`);
if (failures.length > 0) {
    console.error(failures.slice(0, 10).join("\n"));
    console.error(`${failures.length} programs differ`);
    process.exit(1);
}
