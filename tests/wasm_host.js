// Real browser test host. Explicit library bytes only; no network, Node or application JS execution.
// The only executable guest is the official Rust-built WebAssembly VM.
(/**
 * Runs the real WASM ABI regression suite with embedded fixtures.
 * @returns {Promise<void>} Resolves after publishing PASS; rejects on a failed assertion or host operation.
 * @remarks Creates guest instances and test DOM nodes; the outer rejection handler publishes FAIL.
 */ async () => {
        const out = document.getElementById('result');
        /**
         * Decodes a base64-encoded test fixture.
         * @param {string} s - Base64 input.
         * @returns {Uint8Array} Decoded bytes.
         * @throws {DOMException} On invalid base64.
         */
        const decode = s => Uint8Array.from(atob(s), /**
     * Converts a decoded binary-string character to its byte value.
     * @param {string} c - Single decoded character.
     * @returns {number} Character code.
     */ c => c.charCodeAt(0));
        /**
         * Compares byte arrays without coercion.
         * @param {Uint8Array} a - First array.
         * @param {Uint8Array} b - Second array.
         * @returns {boolean} Whether lengths and bytes match.
         */
        const equal = (a, b) => a.length === b.length && a.every(/**
     * Compares a byte with the corresponding byte in the second array.
     * @param {number} v - Current byte.
     * @param {number} i - Byte index.
     * @returns {boolean} Whether the bytes match.
     */ (v, i) => v === b[i]);
        /**
         * The ID the VM derives from a declared name (FNV-1a, 128 bit).
         * @param {string} domain - Kind of declaration.
         * @param {string} name - Declared name.
         * @returns {bigint} Non-zero identifier.
         */
        const symbol = (domain, name) => {
            let hash = 0x6c62272e07bb014262b821756295c58dn;
            for (const byte of new TextEncoder().encode(`${domain}\0${name}`))
                hash = ((hash ^ BigInt(byte)) * 0x1000000000000000000013bn) & ((1n << 128n) - 1n);
            return hash || 1n;
        };
        const CLICK = symbol('host-component-event', 'button.click');
        const CHANGE = symbol('host-component-event', 'input.change');
        const INPUT = symbol('host-component', 'input');
        const ECHO = symbol('host-function', 'demo::Echo');
        const ECHO_INT = symbol('host-function', 'demo::EchoInt');
        const ROUNDTRIP = symbol('host-function', 'demo::Roundtrip');
        /**
         * Enforces a regression assertion.
         * @param {boolean} condition - Assertion result.
         * @param {string} message - Failure message.
         * @returns {void}
         * @throws {Error} If the condition is false.
         */
        const assert = (condition, message) => {
            if (!condition)
                throw new Error(message);
        };

        /**
         * Constructs a byte array from numeric values.
         * @param {...number} a - Byte values.
         * @returns {Uint8Array} Array with byte conversion applied.
         */
        const bytes = (...a) => Uint8Array.of(...a);
        /**
         * Concatenates byte sequences for ABI fixtures.
         * @param {...Uint8Array} a - Byte sequences in wire order.
         * @returns {Uint8Array} Combined bytes.
         */
        const join = (...a) => Uint8Array.from(a.flatMap(/**
     * Converts a typed byte sequence to an ordinary array for flattening.
     * @param {Uint8Array} x - Input sequence.
     * @returns {number[]} Ordinary byte array.
     */ x => Array.from(x)));
        /**
         * Encodes the low bytes of an integer in little-endian order.
         * @param {number|bigint|string} value - Integer convertible to bigint.
         * @param {number} n - Number of output bytes.
         * @returns {Uint8Array} Fixed-width representation.
         * @throws {Error} If bigint conversion or allocation fails.
         */
        const le = (value, n) => {
            let x = BigInt(value);
            return Uint8Array.from({ length: n }, /**
         * Emits the next least-significant byte.
         * @returns {number} Current byte.
         * @remarks Shifts the captured integer for subsequent bytes.
         */ () => {
                    const v = Number(x & 255n);
                    x >>= 8n;
                    return v;
                });
        };

        // Counts and lengths use the smallest unsigned width that holds them.
        const uintTags = [0x0b, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27];
        function uint(n) {
            const kind = n <= 0xff ? 0 : n <= 0xffff ? 1 : n <= 0xffffffff ? 2 : 3;
            return join(bytes(uintTags[kind]), le(n, 2 ** kind));
        }

        /**
         * Encodes an IEEE 754 double in little-endian byte order.
         * @param {number} x - Floating-point value.
         * @returns {Uint8Array} Eight encoded bytes.
         */
        const f64 = x => {
            const a = new Uint8Array(8);
            new DataView(a.buffer).setFloat64(0, x, true);
            return a;
        };

        /**
         * Encodes a tagged signed 64-bit integer fixture.
         * @param {number|bigint|string} n - Integer input.
         * @returns {Uint8Array} Integer tag and eight bytes.
         */
        const int = n => join(bytes(1), le(n, 8));
        /**
         * Encodes a tagged double fixture.
         * @param {number} n - Floating-point value.
         * @returns {Uint8Array} Float tag and eight bytes.
         */
        const float = n => join(bytes(12), f64(n));
        /**
         * Encodes a tagged byte fixture.
         * @param {number} n - Byte value.
         * @returns {Uint8Array} Byte tag and payload.
         */
        const byte = n => bytes(11, n);
        /**
         * Encodes a tagged byte slice with its 16-bit length.
         * @param {Uint8Array} a - Fixture payload.
         * @returns {Uint8Array} Slice encoding.
         */
        const byteSlice = a => join(bytes(5, 11), uint(a.length), a);
        /**
         * Encodes a UTF-8 string with its 16-bit byte length.
         * @param {string} s - Fixture text.
         * @returns {Uint8Array} Tagged string encoding.
         */
        const text = s => {
            const b = new TextEncoder().encode(s);
            return join(bytes(3), uint(b.length), b);
        };

        /**
         * Wraps a typed value in a completed execution result.
         * @param {Uint8Array} v - Encoded value.
         * @returns {Uint8Array} Completion tag followed by the value.
         */
        const completed = v => join(bytes(0), v);
        // Compile once and instantiate separate guests to exercise isolation with identical module code.
        const mod = await WebAssembly.compile(decode(WASM));
        assert(WebAssembly.Module.imports(mod).length === 0, 'VM must have zero WASM imports');
        const ids = Object.fromEntries(EXPORTS.trim().split('\n').map(/**
     * Parses a fixture export mapping line.
     * @param {string} l - Space-separated identifier and name.
     * @returns {string[]} Name and identifier pair for the lookup table.
     */ l => {
                const [id, name] = l.split(' ');
                return [name, id];
            }));
        /**
         * Instantiates, configures and links an isolated WASM guest for a test case.
         * @param {string|Uint8Array} app - Base64 or raw application bytes.
         * @param {?string} contract - Base64 contract or null.
         * @param {Array<[string, string|Uint8Array]>} libs - Aliased library binaries.
         * @param {?string} failure - Expected link error substring, if any.
         * @param {?string} loadFailure - Expected load error substring, if any.
         * @param {?string} libraryFailure - Expected library staging error substring, if any.
         * @returns {Promise<Object|undefined>} Guest adapter, or undefined after an expected failure; rejects on unexpected errors.
         * @remarks Writes guest input and checks ABI, profile and fingerprint invariants.
         */
        async function instance(app, contract, libs = [], failure = null, loadFailure = null, fuel = 100000, taskBytes = null, stateBytes = null, libraryFailure = null) {
            const { exports: e } = await WebAssembly.instantiate(mod, {});
            /**
             * Copies the guest's output through the byte-wise ABI.
             * @returns {Uint8Array} Current output bytes.
             */
            function output() {
                return Uint8Array.from({ length: e.nexa_output_size() }, /**
             * Reads one byte from the guest output buffer.
             * @param {unknown} _ - Unused array-like element.
             * @param {number} i - Output byte index.
             * @returns {number} Guest byte value.
             */ (_, i) => e.nexa_output_byte(i));
            }

            /**
             * Calls an ABI operation and requires its success status.
             * @param {string} name - WASM export name.
             * @param {...number} args - Numeric export arguments.
             * @returns {Uint8Array} Current output after success.
             * @throws {Error} On nonzero status, including the guest diagnostic; traps may propagate.
             */
            function op(name, ...args) {
                // Supply entropy separately, after the operation input has been staged.
                if (name !== 'nexa_input_size') {
                    const entropy = crypto.getRandomValues(new Uint32Array(64));
                    try {
                        for (let i = 0; i < entropy.length; i++)
                            assert(e.nexa_entropy_word(i, entropy[i]) === 0, 'entropy supply failed');
                    } finally { entropy.fill(0); }
                }
                const status = e[name](...args);
                assert(status === 0, `${name}: ${new TextDecoder().decode(output())}`);
                return output();
            }

            /**
             * Allocates and fills the guest input buffer.
             * @param {Uint8Array} data - Input bytes.
             * @returns {void}
             * @throws {Error} If allocation or a byte write fails.
             * @remarks Replaces guest input.
             */
            function input(data) {
                op('nexa_input_size', data.length);
                for (let i = 0; i < data.length; i++)
                    assert(e.nexa_input_byte(i, data[i]) === 0, 'input write failed');
            }
            e.nexa_reset();
            assert(e.nexa_abi_version() === 0x00010000, 'ABI 1.0.0');
            assert(new TextDecoder().decode(op('nexa_abi_fingerprint')) === ABI_FINGERPRINT, 'VM build fingerprint');
            if (contract) {
                input(decode(contract));
                op('nexa_register_contract');
                assert(e.nexa_input_byte(0, 0) === 1, 'consumed input released');
            }
            const rawApp = typeof app === 'string' ? decode(app) : app;
            input(rawApp);
            if (loadFailure) {
                assert(e.nexa_load_app() !== 0, 'invalid NXBF loaded');
                assert(new TextDecoder().decode(output()).includes(loadFailure), 'unexpected load error');
                return;
            }
            assert(equal(rawApp.slice(0, 4), bytes(0x4e, 0x58, 0x42, 0x46)), 'fixture NXBF magic');
            const profile = rawApp[4] & 2 ? 0x53 : 0x2b;
            assert(e.nexa_load_app_as(profile === 0x53 ? 0x2b : 0x53) !== 0, 'wrong expected profile accepted');
            assert(new TextDecoder().decode(output()).includes('profile mismatch'), 'expected profile error');
            op('nexa_load_app_as', profile);
            assert(equal(op('nexa_language'), bytes(profile)), 'loaded execution profile');
            for (const [alias, b] of libs) {
                const a = new TextEncoder().encode(alias);
                input(join(le(a.length, 8), a, typeof b === 'string' ? decode(b) : b));
                if (libraryFailure) {
                    assert(e.nexa_add_library() !== 0, 'invalid library accepted');
                    assert(new TextDecoder().decode(output()).includes(libraryFailure), 'unexpected library load error');
                    assert(e.nexa_input_byte(0, 0) === 1, 'rejected library input released');
                    return;
                }
                op('nexa_add_library');
            }
            if (failure) {
                assert(e.nexa_link(100000) !== 0, 'invalid dependency graph linked');
                assert(new TextDecoder().decode(output()).includes(failure), 'unexpected link error');
                return;
            }
            if (taskBytes !== null || stateBytes !== null) {
                input(join(le(stateBytes ?? 0, 4), le(taskBytes ?? 0, 4)));
                op('nexa_set_memory_limits');
            }
            op('nexa_set_host_capabilities', 7);
            op('nexa_link', fuel);
            assert(equal(op('nexa_language'), bytes(profile)), 'linked execution profile');
            return {
                e,
                op,
                input,
                /**
                 * Invokes a fixture export using its identifier and encoded arguments.
                 * @param {number|bigint|string} id - Export identifier.
                 * @param {Uint8Array} args - Optional encoded argument payload.
                 * @returns {Uint8Array} Guest execution result.
                 * @throws {Error} On ABI failure.
                 * @remarks Writes guest input and executes the export.
                 */
                invoke(id, args = new Uint8Array()) {
                    input(join(le(id, 16), args));
                    return op('nexa_invoke');
                }
            };
        }
        const a = await instance(APP, LOGIC_CONTRACT), b = await instance(APP, LOGIC_CONTRACT);
        for (const name of ['Evaluate', 'Generic', 'Interface', 'MapRange', 'RangeControl', 'Inferred'])
            assert(equal(a.invoke(ids[name]), completed(int(42))), `${name} differs from native`);
        assert(equal(a.invoke(ids.Float), completed(float(4))), 'Float result');
        assert(equal(a.invoke(ids.Bytes), completed(byteSlice(bytes(0, 42, 255)))), 'Byte slice ABI');
        assert(equal(a.invoke(ids.Encoding), completed(text('002aff'))), 'Builtin encoding');
        assert(equal(a.invoke(ids.Bump), completed(int(1))), 'first instance state');
        assert(equal(a.invoke(ids.Bump), completed(int(2))), 'first instance mutation');
        assert(equal(b.invoke(ids.Bump), completed(int(1))), 'second instance isolated');
        // Header flags must agree with the actual UI section.
        const forged = decode(UI_APP);
        forged[4] &= ~2;
        await instance(forged, UI_CONTRACT, [], null, "NXBF UI flag does not match .ui section");
        const unknown = decode(APP);
        unknown[4] |= 0x80;
        await instance(unknown, null, [], null, "invalid NXBF header flags");
        await instance(FOREIGN_APP, null, [], null, "WebAssembly target");
        await instance(PURE, null, [["demo/foreign", FOREIGN_LIB]], null, null, 100000, null, null, "WebAssembly target");
        const pure = decode(PURE);
        const pureVM = await instance(pure, null);
        assert(equal(pureVM.invoke(ids.PureValue), completed(int(42))), "pure bytecode execution");
        assert(pureVM.e.nexa_ui_mount() !== 0, "pure profile cannot mount");
        const pureLinked = decode(PURE_LINKED);
        // A library compiled from NX# without .ui is now a logic-only NXBF module.
        const sourceIndependent = await instance(pureLinked, null, [["numbers", LIBRARY]]);
        assert(equal(sourceIndependent.invoke(ids.PureValue), completed(int(42))), "source-independent library profile");
        const pureLib = decode(PURE_LIBRARY);
        const pureGraph = await instance(pureLinked, null, [["numbers", pureLib]]);
        assert(equal(pureGraph.invoke(ids.PureValue), completed(int(42))), "pure dependency graph");
        const standard = await instance(STD_EXT, LOGIC_CONTRACT);
        assert(equal(standard.invoke(ids.Evaluate), completed(text("42.00 | ACr/"))), "float, formatting and base64 through WASM");
        assert(equal(standard.invoke(ids.Decode64), completed(byteSlice(bytes(0, 42, 255)))), "base64 decode");
        assert(equal(standard.invoke(ids.Json), completed(text('{"nexa":"sharp","value":"42"}'))), "JSON string map encode");
        assert(equal(standard.invoke(ids.JsonRoundtrip), completed(bytes(2, 1))), "JSON roundtrip");
        assert(equal(standard.invoke(ids.StdExpansion), completed(bytes(2, 1))), "STD expansion");
        assert(equal(standard.invoke(ids.BinaryChecksum), completed(bytes(2, 1))), "Binary and checksum STD operations");
        assert(equal(standard.invoke(ids.StdHelpers), completed(bytes(2, 1))), "SemVer, statistics, URL and repeat bounds");
        assert(equal(standard.invoke(ids.StdMathExtras), completed(bytes(2, 1))), "Color, geometry, deterministic RNG and BigInt");
        assert(equal(standard.invoke(ids.StdRegexExtras), completed(bytes(2, 1))), "Bounded regex");
        assert(equal(standard.invoke(ids.StdHash), completed(bytes(2, 1))), "StdHash");
        assert(equal(standard.invoke(ids.StdCompression), completed(bytes(2, 1))), "StdCompression");
        assert(equal(standard.invoke(ids.StdFormats), completed(bytes(2, 1))), "StdFormats");
        assert(equal(standard.invoke(ids.StdTextFormats), completed(bytes(2, 1))), "StdTextFormats");
        assert(equal(standard.invoke(ids.StdBitcoin), completed(bytes(2, 1))), "StdBitcoin");
        for (const name of ["StdBitcoinWalletEncoding", "StdArchiveZip", "StdArchiveTar"])
            assert(equal(standard.invoke(ids[name]), completed(bytes(2, 1))), name + " in WASM");
        const docs44 = await instance(STD_EXT, LOGIC_CONTRACT, [], null, null, 1000000);
        for (const name of ["StdXml44", "StdYaml44", "StdToml44", "StdMarkdown44", "StdUrl44", "StdFormat44", "StdUuid44"])
            assert(equal(docs44.invoke(ids[name]), completed(bytes(2, 1))), name + " in WASM");
        const std45 = await instance(STD_EXT, LOGIC_CONTRACT, [], null, null, 10000000, 24 * 1024 * 1024);
        for (const name of ["StdBinary45", "StdData45", "StdIni45", "StdCompression45", "StdArchive45", "StdSearch45", "StdUnicode45", "StdTime45", "StdCbor46", "StdMsgpack46", "StdCompressionBudget47"])
            assert(equal(std45.invoke(ids[name]), completed(bytes(2, 1))), name + " in WASM");
        const base58 = await instance(STD_EXT, LOGIC_CONTRACT, [], null, null, 1000, 1024 * 1024);
        assert(equal(base58.invoke(ids.StdBase58Budget50), completed(bytes(2, 1))), 'Base58 without native fuel or scratch charges');
        const cryptoStd = await instance(STD_EXT, LOGIC_CONTRACT, [], null, null, 40000000);
        for (const name of ["StdEd25519", "StdTaproot", "StdCryptoUtils", "StdWalletFormats", "StdBitcoinWalletCrypto", "StdMlKem", "StdMlDsa", "StdSlhDsa", "StdHybrid"])
            assert(equal(cryptoStd.invoke(ids[name]), completed(bytes(2, 1))), name + " in WASM");
        const classical = await instance(STD_EXT, LOGIC_CONTRACT, [], null, null, 80000000, 24 * 1024 * 1024);
        for (const name of ["StdAead", "StdMacKdf", "StdNistCurves", "StdJose", "StdKeyCodecs", "StdJwtPolicy", "StdAsymmetricJwt", "StdX25519KeyCodecs", "StdPbkdf2", "StdArgon2"])
            assert(equal(classical.invoke(ids[name]), completed(bytes(2, 1))), name + " in WASM");
        assert(equal(classical.invoke(ids.StdRsaJose, join(byteSlice(decode(RSA_TEST_PRIVATE)), byteSlice(decode(RSA_TEST_PUBLIC)))), completed(bytes(2, 1))), "StdRsaJose in WASM");
        const typed = await instance(STD_TYPED, LOGIC_CONTRACT);
        assert(equal(typed.invoke(ids.Evaluate), completed(text("Typed JSON OK"))), "typed JSON in WASM");
        for (const name of ["JsonTypedRoundtrip", "JsonTypedInvalid", "JsonTypedOptional"])
            assert(equal(typed.invoke(ids[name]), completed(bytes(2, 1))), name + " in WASM");
        assert(equal(typed.invoke(ids.JsonTypedGeneric), completed(int(42))), "generic typed JSON in WASM");
        const encodedProfile = '{"name":"Ada","address":{"city":"Berlin","zip":10115},"roles":["admin","user"],"points":[20,22],"tags":{"a":1,"b":2},"enabled":true,"score":42.5,"payload":[0,42,255],"comment":null}';
        assert(equal(typed.invoke(ids.JsonTypedEncode), completed(text(encodedProfile))), "typed JSON exact encoding");
        const invalidSharp = decode(PURE);
        invalidSharp[4] |= 2;
        await instance(invalidSharp, LOGIC_CONTRACT, [], null, "NXBF UI flag does not match .ui section");
        const linkedTyped = await instance(STD_TYPED_LINKED, LOGIC_CONTRACT, [["demo/people", STD_TYPED_LIB]]);
        assert(equal(linkedTyped.invoke(ids.Evaluate), completed(bytes(2, 1))), "nominal library type JSON in WASM");
        // Exercise linking a separate compiled library and builtin calls under WASM.
        const lib = await instance(LINKED_APP, LOGIC_CONTRACT, [['numbers', LIBRARY]]);
        assert(equal(lib.invoke(ids.Evaluate), completed(text('42'))), 'library linking under WASM');
        // The host roundtrip crosses the real typed guest ABI, including byte slices.
        const host = await instance(HOST_APP, HOST_CONTRACT);
        const request = host.invoke(ids.Evaluate);
        assert(request[0] === 1, 'expected host suspension');
        const seq = request.slice(1, 9);
        assert(equal(request.slice(9, 25), le(ROUNDTRIP, 16)), 'host function ID');
        assert(equal(request.slice(25), join(byte(7), float(3.5), byteSlice(bytes(1, 2)))), 'host request types');
        host.input(join(seq, float(7.5)));
        assert(equal(host.op('nexa_resume'), completed(float(7.5))), 'async host result');
        // Existing reactive UI uses the same WASM exports.
        const ui = await instance(UI_APP, UI_CONTRACT);
        ui.op('nexa_ui_mount');
        const initial = ui.op('nexa_ui_take');
        assert(new DataView(initial.buffer).getBigUint64(8, true) > 0n, 'initial UI patches');
        ui.input(join(initial.slice(0, 8), le(3, 8), le(CLICK, 16)));
        assert(equal(ui.op('nexa_ui_dispatch'), bytes(0)), 'UI event status');
        const patches = ui.op('nexa_ui_take');
        assert(new DataView(patches.buffer).getBigUint64(8, true) === 2n, 'reactive patch count');
        ui.op('nexa_ui_unmount');
        assert(ui.op('nexa_ui_take')[16] === 0, 'clear UI');
        // The same 4,500-slot fixture must obey the same state budget in WASM.
        const smallSlots = await instance(COMPONENT_SLOT_BUDGET, UI_CONTRACT, [], null, null, 2000000, null, 64 * 1024);
        for (let i = 0; i < 2; i++) {
            let rejected = false;
            try { smallSlots.op('nexa_ui_mount'); }
            catch (err) { rejected = String(err).includes('logical state budget exceeded'); }
            assert(rejected, 'component slot memory admission failed');
            assert(new DataView(smallSlots.op('nexa_ui_take').buffer).getBigUint64(8, true) === 0n, 'failed mount published patches');
        }
        const largeSlots = await instance(COMPONENT_SLOT_BUDGET, UI_CONTRACT, [], null, null, 2000000, null, 1024 * 1024);
        largeSlots.op('nexa_ui_mount');
        const slotBatch = largeSlots.op('nexa_ui_take');
        assert(new DataView(slotBatch.buffer).getBigUint64(8, true) >= 302n, 'component slots above former count limit');
        // The Grow button is the first child of the initial column (handle 1).
        largeSlots.input(join(slotBatch.slice(0, 8), le(1, 8), le(CLICK, 16)));
        let oversizedProps = false;
        try { largeSlots.op('nexa_ui_dispatch'); }
        catch (err) { oversizedProps = String(err).includes('logical state budget exceeded'); }
        assert(oversizedProps, 'oversized prop update accepted');
        assert(new DataView(largeSlots.op('nexa_ui_take').buffer).getBigUint64(8, true) === 0n, 'failed update published patches');
        largeSlots.op('nexa_ui_unmount');
        largeSlots.op('nexa_ui_take');
        largeSlots.op('nexa_ui_mount');
        assert(new DataView(largeSlots.op('nexa_ui_take').buffer).getBigUint64(8, true) >= 302n, 'component slots not released');
        // Privacy is metadata, not a required host callback or a WASM import.
        const priv = await instance(PRIVACY_APP, UI_CONTRACT);
        assert(equal(priv.op('nexa_privacy_get'), bytes(0, 0, 0, 0)), 'default unknown state');
        const root = document.createElement('div');
        document.body.append(root);
        const renderer = new PrivacyTestRenderer(root);
        priv.op('nexa_ui_mount');
        let privacyBatch = priv.op('nexa_ui_take');
        renderer.apply(privacyBatch);
        assert(root.textContent.includes('Private data'), 'no provider must be a no-op');
        assert([...renderer.nodes.values()].some(/**
     * Identifies a sensitive node containing the original fixture text.
     * @param {Object} n - Renderer node.
     * @returns {boolean} Whether the sensitive label is present.
     */ n => n.sensitive && n.label.textContent.includes('Private data')), 'sensitive bit in real WASM batch');
        const redact = { /**
     * Restores content only under the test's permitted privacy observations.
     * @param {Object} c - Trusted protection handle.
     * @param {number[]} s - Snapshot of privacy signals.
     * @returns {void}
     * @remarks Selects restore or redact on the handle.
     */ protect(c, s) {
                if (s[1] === 2 && s[2] === 2 && s[3] !== 2)
                    c.restore();
                else
                    c.redact();
            }
        };
        const inactive = bytes(1, 1, 2, 1);
        renderer.configure(redact, inactive);
        assert(!root.textContent.includes('Private data') && root.textContent.includes('Public content'), 'host hides immediately without a VM event');
        priv.input(inactive);
        priv.op('nexa_privacy_update');
        assert(equal(priv.op('nexa_privacy_get'), inactive), 'host state roundtrip');
        assert(equal(priv.op('nexa_poll'), bytes(0)), 'privacy notification turn');
        privacyBatch = priv.op('nexa_ui_take');
        renderer.apply(privacyBatch);
        assert(root.textContent.includes('Focus: 1') && root.textContent.includes('Privacy notifications: 1'), 'guest observes host state');
        // Re-render changes and new nodes under the same privacy policy.
        /**
         * Dispatches a privacy fixture button event and applies the resulting patches.
         * @param {string} name - Exact node label.
         * @returns {void}
         * @remarks Updates the guest, batch and renderer; lookup or ABI errors propagate.
         */
        const event = (name) => {
            const node = [...renderer.nodes.values()].find(/**
         * Matches the requested privacy fixture label.
         * @param {Object} n - Renderer node.
         * @returns {boolean} Whether the label matches.
         */ n => n.label.textContent === name).id;
            priv.input(join(privacyBatch.slice(0, 8), le(node, 8), le(CLICK, 16)));
            priv.op('nexa_ui_dispatch');
            privacyBatch = priv.op('nexa_ui_take');
            renderer.apply(privacyBatch);
        };
        event('Change');
        assert(!root.textContent.includes('Updated private data'), 'updates cannot restore concealed content');
        event('Toggle');
        event('Toggle');
        assert(!root.textContent.includes('Updated private data'), 'new sensitive nodes inherit policy');
        priv.op('nexa_ui_suspend');
        renderer.apply(priv.op('nexa_ui_take'));
        const active = bytes(1, 2, 2, 1);
        priv.input(active);
        priv.op('nexa_privacy_update');
        assert(equal(priv.op('nexa_poll'), bytes(2)), 'suspended privacy notification queued');
        renderer.configure(redact, active);
        assert(root.textContent.includes('Updated private data'), 'host restores independently of suspended VM');
        priv.op('nexa_ui_resume');
        renderer.apply(priv.op('nexa_ui_take'));
        priv.op('nexa_poll');
        renderer.apply(priv.op('nexa_ui_take'));
        priv.input(bytes(1, 3, 2, 1));
        assert(priv.e.nexa_privacy_update() !== 0, 'reject invalid observation');
        assert(equal(priv.op('nexa_privacy_get'), active), 'invalid update cannot alter state');
        priv.op('nexa_ui_unmount');
        renderer.apply(priv.op('nexa_ui_take'));
        assert(renderer.nodes.size === 0, 'clear privacy handles on unmount');
        root.remove();
        // Shared stores and persistent snapshots use the real typed guest ABI.
        const store = await instance(STORE_APP, UI_CONTRACT), rootStore = document.createElement('div');
        document.body.append(rootStore);
        const storeRenderer = new PrivacyTestRenderer(rootStore);
        store.op('nexa_ui_mount');
        let sb = store.op('nexa_ui_take');
        storeRenderer.apply(sb);
        const firstButton = [...storeRenderer.nodes.values()].find(/**
     * Locates the shared-store Increment control.
     * @param {Object} n - Renderer node.
     * @returns {boolean} Whether its label is Increment.
     */ n => n.label.textContent === 'Increment').id;
        store.input(join(sb.slice(0, 8), le(firstButton, 8), le(CLICK, 16)));
        store.op('nexa_ui_dispatch');
        sb = store.op('nexa_ui_take');
        storeRenderer.apply(sb);
        assert([...storeRenderer.nodes.values()].filter(/**
     * Counts nodes showing the updated shared value.
     * @param {Object} n - Renderer node.
     * @returns {boolean} Whether its label is Shared: 1.
     */ n => n.label.textContent === 'Shared: 1').length === 2, 'app-wide shared store');
        const saved = store.op('nexa_persist_snapshot');
        const newStore = await instance(STORE_APP, UI_CONTRACT);
        newStore.input(saved);
        newStore.op('nexa_persist_restore');
        newStore.op('nexa_ui_mount');
        const restored = newStore.op('nexa_ui_take');
        store.op('nexa_ui_unmount');
        storeRenderer.apply(store.op('nexa_ui_take'));
        storeRenderer.apply(restored);
        assert([...storeRenderer.nodes.values()].filter(/**
     * Counts nodes showing restored persistent state.
     * @param {Object} n - Renderer node.
     * @returns {boolean} Whether its label is Saved: 11.
     */ n => n.label.textContent === 'Saved: 11').length === 2, 'restored persistent data');
        assert([...storeRenderer.nodes.values()].filter(/**
     * Counts nodes showing reset temporary state.
     * @param {Object} n - Renderer node.
     * @returns {boolean} Whether its label is Shared: 0.
     */ n => n.label.textContent === 'Shared: 0').length === 2, 'temporary store not restored');
        newStore.op('nexa_ui_unmount');
        newStore.op('nexa_ui_take');
        const snapshot = newStore.op('nexa_persist_snapshot');
        newStore.input(join(snapshot, bytes(0)));
        assert(newStore.e.nexa_persist_restore() !== 0, 'reject malformed snapshot');
        assert(equal(newStore.op('nexa_persist_snapshot'), snapshot), 'atomic restore');
        rootStore.remove();
        // A library component publishes a typed event to its parent, inside WASM.
        const evm = await instance(EVENTS_APP, UI_CONTRACT, [["demo/events", EVENTS_LIB]]);
        const evRoot = document.createElement("div"), evRenderer = new PrivacyTestRenderer(evRoot);
        document.body.append(evRoot);
        evm.op("nexa_ui_mount");
        let eb = evm.op("nexa_ui_take");
        evRenderer.apply(eb);
        /**
         * Dispatches a library event fixture click and refreshes the renderer.
         * @param {string} label - Exact node label.
         * @returns {void}
         * @remarks Mutates the guest and patch batch; lookup or ABI errors propagate.
         */
        const evClick = (label) => {
            const node = [...evRenderer.nodes.values()].find(/**
         * Finds the requested library event control.
         * @param {Object} n - Renderer node.
         * @returns {boolean} Whether its label matches.
         */ n => n.label.textContent === label).id;
            evm.input(join(eb.slice(0, 8), le(node, 8), le(CLICK, 16)));
            evm.op("nexa_ui_dispatch");
            eb = evm.op("nexa_ui_take");
            evRenderer.apply(eb);
        };
        evClick("Confirm");
        assert(evRoot.textContent.includes("Last: 0"), "event waits for commit and delivery");
        assert(equal(evm.op("nexa_poll"), bytes(0)), "component event delivery");
        eb = evm.op("nexa_ui_take");
        evRenderer.apply(eb);
        assert(evRoot.textContent.includes("Last: 42"), "typed library event reaches parent");
        evClick("Silent");
        assert(equal(evm.op("nexa_poll"), bytes(2)), "unbound event is a no-op");
        evRoot.remove();
        // Exported types and components use the same binaries as the native regression.
        const ext = await instance(EXPORT_APP, UI_CONTRACT, [["demo/widgets", WIDGETS], ["demo/models", MODELS]]);
        for (const name of ["CheckExports", "CheckTransitively", "CheckInterface", "CheckConstraint"])
            assert(equal(ext.invoke(ids[name]), completed(int(42))), `export contract: ${name}`);
        ext.op("nexa_ui_mount");
        const tree = ext.op("nexa_ui_take");
        const shown = new TextDecoder().decode(tree);
        for (const label of ["First slot", "Second slot", "Global: 0", "Increment"])
            assert(shown.includes(label), `missing library UI: ${label}`);
        ext.op("nexa_clock_advance", 1000);
        assert(equal(ext.op("nexa_poll"), bytes(0)), "library timer event");
        assert(new DataView(ext.op("nexa_ui_take").buffer).getBigUint64(8, true) > 0n, "library timer patch");
        const transitive = await instance(TRANSITIVE_APP, UI_CONTRACT, [["demo/widgets", WIDGETS], ["demo/models", MODELS]]);
        assert(equal(transitive.invoke(ids.Evaluate), completed(int(42))), "transitive call");
        await instance(TRANSITIVE_APP, UI_CONTRACT, [["demo/widgets", WIDGETS]], "missing library: demo/models");
        // Libraries inside the program or inside another library need no file of their own.
        await instance(TRANSITIVE_APP, UI_CONTRACT, [["demo/widgets", WIDGETS_STATIC]]);
        const inside = await instance(EXPORT_STATIC, UI_CONTRACT, []);
        for (const name of ["CheckExports", "CheckTransitively", "CheckInterface", "CheckConstraint"])
            assert(equal(inside.invoke(ids[name]), completed(int(42))), `contained library: ${name}`);
        inside.op("nexa_ui_mount");
        assert(equal(inside.op("nexa_ui_take"), tree), "contained library UI");
        // Like a C linker, a dynamic library takes only the parts of a static library its
        // own functions use, so a program cannot call the others through it.
        await instance(EXPORT_APP, UI_CONTRACT, [["demo/widgets", WIDGETS_STATIC]], "missing library export: demo/models.ReadValue@1.0");
        // Locate named NXBF sections only for fixture mutations. Production decoding stays in Rust.
        function readUInt(raw, pos) {
            const kind = uintTags.indexOf(raw[pos++]);
            assert(kind >= 0, 'fixture UINT tag');
            const width = 2 ** kind;
            assert(pos + width <= raw.length, 'fixture UINT truncated');
            let n = 0n;
            for (let i = width - 1; i >= 0; i--) n = n * 256n + BigInt(raw[pos + i]);
            assert(n <= BigInt(Number.MAX_SAFE_INTEGER), 'fixture UINT capacity');
            return [Number(n), pos + width];
        }
        function sections(raw) {
            assert(equal(raw.slice(0, 4), bytes(0x4e, 0x58, 0x42, 0x46)), 'fixture NXBF magic');
            const result = [];
            let pos = 5;
            while (pos < raw.length) {
                const [nameLength, nameStart] = readUInt(raw, pos);
                const nameEnd = nameStart + nameLength;
                const name = new TextDecoder().decode(raw.slice(nameStart, nameEnd));
                const lengthStart = nameEnd + 1; // skip section flags
                const [length, payloadStart] = readUInt(raw, lengthStart);
                const end = payloadStart + length;
                assert(end <= raw.length, 'fixture section length');
                result.push({ name, lengthStart, payloadStart, end });
                pos = end;
            }
            return result;
        }
        // The numbers fixture has one exported int -> int function and no type contracts.
        const raw = decode(LIBRARY), path = new TextEncoder().encode("numbers");
        const link = sections(raw).find(section => section.name === '.link');
        assert(link, 'fixture .link');
        const [tableLength, tableStart] = readUInt(raw, link.payloadStart);
        const tableEnd = tableStart + tableLength;
        let pos = tableEnd;
        const identityFlag = pos++;
        assert(raw[identityFlag] === 1, 'fixture identity');
        const [pathLength, pathStart] = readUInt(raw, pos);
        assert(pathLength === path.length && equal(raw.slice(pathStart, pathStart + pathLength), path), 'fixture identity path');
        const releaseFlag = pathStart + pathLength;
        assert(raw[releaseFlag] === 1, 'fixture release version');
        const release = releaseFlag + 1;
        const [exportCount, exportName] = readUInt(raw, release + 24);
        assert(exportCount === 1, 'fixture function count');
        const [exportNameLength, exportNameStart] = readUInt(raw, exportName);
        const symbolVersion = exportNameStart + exportNameLength;
        const [targetIndex, afterTarget] = readUInt(raw, symbolVersion + 16);
        const [signatureIndex, typeCounts] = readUInt(raw, afterTarget + 2);
        let tablePos = tableStart;
        const readTableIndex = () => {
            const [n, next] = readUInt(raw, tablePos);
            tablePos = next;
            return n;
        };
        const symbolCount = readTableIndex();
        assert(targetIndex < symbolCount, 'fixture target index');
        tablePos += symbolCount * 16;
        const typeCount = readTableIndex();
        for (let j = 0; j < typeCount; j++) {
            tablePos += 16;
            const length = readTableIndex();
            tablePos += length;
        }
        const signatureCount = readTableIndex();
        assert(signatureIndex < signatureCount, 'fixture signature index');
        for (let j = 0; j < signatureCount; j++) {
            tablePos += 16;
            const length = readTableIndex();
            if (j === signatureIndex) {
                const [args, argStart] = readUInt(raw, tablePos);
                assert(args === 1 && argStart + 2 === tablePos + length && raw[argStart] === 1 && raw[argStart + 1] === 1, 'fixture signature');
            }
            tablePos += length;
        }
        assert(tablePos === tableEnd, 'fixture table length');
        const [typeExports, typeImportsStart] = readUInt(raw, typeCounts);
        const [typeImports, dependencies] = readUInt(raw, typeImportsStart);
        const [dependencyCount, afterDependencies] = readUInt(raw, dependencies);
        assert(typeExports === 0 && typeImports === 0 && dependencyCount === 0, 'fixture type/dependency counts');
        const replaceLink = (start, end, replacement) => {
            const payload = join(raw.slice(link.payloadStart, start), replacement, raw.slice(end, link.end));
            return join(raw.slice(0, link.lengthStart), uint(payload.length), payload, raw.slice(link.end));
        };
        await instance(LINKED_APP, LOGIC_CONTRACT, [], 'missing library: numbers');
        await instance(LINKED_APP, LOGIC_CONTRACT, [['wrong', raw]], null, null, 100000, null, null, 'invalid library identity');
        const anonymous = replaceLink(identityFlag, releaseFlag, bytes(0));
        await instance(LINKED_APP, LOGIC_CONTRACT, [['numbers', anonymous]], null, null, 100000, null, null, 'invalid library identity');
        const newer = raw.slice();
        newer.set(le(1, 8), release + 8);
        const compatible = await instance(LINKED_APP, LOGIC_CONTRACT, [['numbers', newer]]);
        assert(equal(compatible.invoke(ids.Evaluate), completed(text('42'))), 'compatible library release');
        const incompatible = raw.slice();
        incompatible.set(le(2, 8), release);
        await instance(LINKED_APP, LOGIC_CONTRACT, [['numbers', incompatible]], 'library version mismatch: numbers');
        const wrongSymbol = raw.slice();
        wrongSymbol.set(le(2, 8), symbolVersion);
        await instance(LINKED_APP, LOGIC_CONTRACT, [['numbers', wrongSymbol]], 'missing library export: numbers.Magnitude@1.0');
        const edge = join(uint(path.length), path, le(1, 8), le(0, 8), le(0, 8));
        const cycle = replaceLink(dependencies, afterDependencies, join(uint(1), edge));
        await instance(LINKED_APP, LOGIC_CONTRACT, [['numbers', cycle]], 'cyclic library dependency');
        // Public NX# examples are real view-entry apps, not headless logic demos.
        /**
         * Mounts a public example in a dedicated test DOM container.
         * @param {string|Uint8Array} app - Application fixture.
         * @param {Array<[string, string|Uint8Array]>} libs - Optional aliased libraries.
         * @returns {Promise<Object>} Mounted guest and interaction helpers; rejects on load or mount failure.
         * @remarks Appends a DOM root and initializes its patch renderer.
         */
        async function example(app, libs = []) {
            const vm = await instance(app, UI_CONTRACT, libs);
            const root = document.createElement('div');
            document.body.append(root);
            const renderer = new PrivacyTestRenderer(root);
            let batch;
            /**
             * Consumes pending UI patches and refreshes the example renderer.
             * @returns {void}
             * @remarks Replaces the captured batch and mutates the DOM; ABI or renderer errors propagate.
             */
            function update() {
                batch = vm.op('nexa_ui_take');
                renderer.apply(batch);
            }
            vm.op('nexa_ui_mount');
            update();
            /**
             * Dispatches a typed event using the latest patch generation.
             * @param {number} node - Target node identifier.
             * @param {number|bigint} event - Event identifier.
             * @param {Uint8Array} args - Optional encoded arguments.
             * @returns {void}
             * @remarks Writes guest input, dispatches and refreshes; ABI errors propagate.
             */
            function dispatch(node, event, args = new Uint8Array()) {
                vm.input(join(batch.slice(0, 8), le(node, 8), le(event, 16), args));
                vm.op('nexa_ui_dispatch');
                update();
            }

            /**
             * Clicks an example control by its exact label.
             * @param {string} label - Expected visible label.
             * @returns {void}
             * @throws {Error} If the control is absent or dispatch fails.
             */
            function click(label) {
                const node = [...renderer.nodes.values()].find(/**
             * Locates an example control by visible text.
             * @param {Object} n - Renderer node.
             * @returns {boolean} Whether the label matches.
             */ n => n.label.textContent === label);
                assert(node, `missing ${label}`);
                dispatch(node.id, CLICK);
            }
            return {
                vm,
                root,
                renderer,
                update,
                dispatch,
                click,
                /**
                 * Unmounts the example and removes its DOM root.
                 * @returns {void}
                 * @remarks Consumes final patches before removal; ABI errors propagate.
                 */
                close() {
                    vm.op('nexa_ui_unmount');
                    update();
                    root.remove();
                }
            };
        }
        const dashboard = await example(DASHBOARD);
        assert(dashboard.root.textContent.includes('NX# Dashboard'), 'dashboard root mounted');
        dashboard.vm.op('nexa_clock_advance', 1000);
        assert(equal(dashboard.vm.op('nexa_poll'), bytes(0)), 'dashboard timer');
        dashboard.update();
        assert(dashboard.root.textContent.includes('Ticks: 1'), 'dashboard timer patch');
        dashboard.click('Increment');
        assert(dashboard.root.textContent.includes('Count: 11') && dashboard.root.textContent.includes('Shared clicks: 1'), 'independent state and shared store');
        dashboard.renderer.configure(redact, inactive);
        assert(!dashboard.root.textContent.includes('Private dashboard details'), 'dashboard sensitive content');
        dashboard.click('Toggle details');
        assert(dashboard.root.textContent.includes('Details hidden'), 'dashboard conditional view');
        dashboard.close();
        const eventArgs = await example(EVENT_ARGUMENTS);
        assert(eventArgs.root.textContent.includes('Count: 0'), 'event arguments not executed during mount');
        eventArgs.click('+1');
        eventArgs.click('+5');
        eventArgs.click('Increase step');
        eventArgs.click('Add step');
        assert(eventArgs.root.textContent.includes('Count: 9'), 'event parameters read current state');
        eventArgs.click('Reverse');
        eventArgs.click('Add row 20');
        eventArgs.click('Add row 10');
        assert(eventArgs.root.textContent.includes('Count: 39'), 'keyed event arguments after reorder');
        eventArgs.close();
        const editor = await example(JSON_EDITOR);
        const nameInput = [...editor.renderer.nodes.values()].find(/**
     * Identifies the public JSON editor input component.
     * @param {Object} n - Renderer node.
     * @returns {boolean} Whether it is the nonsensitive input.
     */ n => n.component === INPUT && !n.sensitive);
        assert(nameInput, 'JSON editor input');
        editor.dispatch(nameInput.id, CHANGE, text('Grace'));
        editor.click('Encode JSON');
        assert(editor.root.textContent.includes('"name":"Grace"') && editor.root.textContent.includes('Encoded'), 'JSON encoding in actual view');
        editor.click('Decode JSON');
        assert(editor.root.textContent.includes('Decoded') && editor.root.textContent.includes('Name: Grace'), 'JSON decode in actual view');
        editor.close();
        const libraryApp = await example(LIBRARY_APP, [["demo/widgets", DEMO_WIDGETS]]);
        libraryApp.click('Increment library component');
        assert(equal(libraryApp.vm.op('nexa_poll'), bytes(0)), 'library event delivered');
        libraryApp.update();
        assert(libraryApp.root.textContent.includes('Library count: 11') && libraryApp.root.textContent.includes('Last event: 11'), 'library component event in view');
        libraryApp.click('Calculate');
        assert(libraryApp.root.textContent.includes('Total: 42'), 'library function in view');
        libraryApp.close();
        const multi = await example(WINDOWS);
        multi.click('Start');
        multi.vm.op('nexa_clock_advance', 1000);
        assert(equal(multi.vm.op('nexa_poll'), bytes(0)), 'dynamic timer fired');
        multi.update();
        assert(multi.root.textContent.includes('Ticks: 1'), 'dynamic timer updated');
        multi.click('Stop');
        multi.vm.op('nexa_clock_advance', 1000);
        assert(equal(multi.vm.op('nexa_poll'), bytes(2)), 'cancelled timer remains idle');
        multi.vm.input(le(ids.Inspector, 16));
        const window1 = multi.vm.op('nexa_view_open');
        multi.update();
        multi.vm.input(le(ids.Inspector, 16));
        const window2 = multi.vm.op('nexa_view_open');
        multi.update();
        assert(!equal(window1, window2), 'independent window handles');
        assert(equal(multi.vm.op('nexa_view_roots').slice(0, 8), le(3, 8)), 'three roots one VM');
        multi.click('Increase');
        assert(multi.root.textContent.includes('Shared: 1') && multi.root.textContent.includes('Local: 2') && multi.root.textContent.includes('Local: 1'), 'shared store and independent window state');
        // A paused root rejects its own events while the other root remains usable.
        const roots = multi.vm.op('nexa_view_roots');
        const view = new DataView(roots.buffer);
        const firstRoot = Number(view.getBigUint64(8 + 16 + 8, true)), secondRoot = Number(view.getBigUint64(8 + 32 + 8, true));
        multi.vm.input(window1);
        multi.vm.op('nexa_view_suspend');
        multi.update();
        let blocked = false;
        try {
            multi.dispatch(firstRoot + 2, CLICK);
        }
        catch (e) {
            blocked = String(e).includes('window suspended');
        }
        assert(blocked, 'suspended window event rejected');
        multi.dispatch(secondRoot + 2, CLICK);
        assert(multi.root.textContent.includes('Shared: 2'), 'other root active');
        multi.vm.input(window1);
        multi.vm.op('nexa_view_resume');
        multi.update();
        multi.dispatch(firstRoot + 2, CLICK);
        assert(multi.root.textContent.includes('Shared: 3'), 'resumed window active');
        multi.vm.input(window1);
        multi.vm.op('nexa_view_close');
        multi.update();
        assert(equal(multi.vm.op('nexa_view_roots').slice(0, 8), le(2, 8)), 'closed one root');
        multi.close();
        const cancel = await instance(TASK_CANCEL, TASK_CANCEL_CONTRACT);
        cancel.op('nexa_ui_mount');
        const cancelBatch = cancel.op('nexa_ui_take');
        /**
         * Builds an event input for the cancellation fixture's mounted generation.
         * @param {number} node - Target node identifier.
         * @returns {Uint8Array} Generation, node and click event bytes.
         */
        const eventInput = node => join(cancelBatch.slice(0, 8), le(node, 8), le(CLICK, 16));
        cancel.input(eventInput(1));
        const task = cancel.op('nexa_ui_dispatch');
        assert(task[0] === 1, 'async callback pending');
        cancel.op('nexa_ui_take');
        cancel.input(eventInput(3));
        assert(cancel.e.nexa_ui_dispatch() !== 0, 'failed cancellation rolls back');
        assert(equal(cancel.op('nexa_pending_requests').slice(0, 8), le(1, 8)), 'failed cancellation preserves task');
        cancel.input(eventInput(2));
        cancel.op('nexa_ui_dispatch');
        cancel.op('nexa_ui_take');
        assert(equal(cancel.op('nexa_pending_requests'), le(0, 8)), 'guest cancellation removes task');
        cancel.input(join(task.slice(1, 9), int(42)));
        assert(cancel.e.nexa_resume() !== 0, 'guest-cancelled task rejects late response');
        const generic = await example(GENERIC_LIBRARY, [['demo/math', GENERIC_MATH]]);
        generic.click('Calculate');
        assert(generic.root.textContent.includes('Generic result: 42'), 'precompiled generic export');
        generic.close();
        const aggregate = await instance(AGGREGATE_APP, AGGREGATE_CONTRACT);
        const agg = aggregate.invoke(ids.Evaluate);
        assert(agg[0] === 1 && equal(agg.slice(9, 25), le(ECHO, 16)), 'aggregate request');
        aggregate.input(join(agg.slice(1, 9), int(42)));
        assert(aggregate.e.nexa_resume() !== 0, 'wrong aggregate result rejected');
        aggregate.input(join(agg.slice(1, 9), agg.slice(25)));
        assert(equal(aggregate.op('nexa_resume'), completed(int(42))), 'aggregate roundtrip');
        const granted = await instance(GRANTED_APP, AGGREGATE_CONTRACT, [['demo/bridge', GRANTED_LIB]]);
        const req = granted.invoke(ids.Evaluate);
        assert(req[0] === 1 && equal(req.slice(9, 25), le(ECHO_INT, 16)), 'library request');
        granted.input(req.slice(1, 9));
        assert(new TextDecoder().decode(granted.op('nexa_pending_origin')) === 'demo/bridge', 'library origin');
        granted.input(req.slice(1, 9));
        granted.op('nexa_task_cancel');
        granted.input(join(req.slice(1, 9), int(42)));
        assert(granted.e.nexa_resume() !== 0, 'cancelled continuation cannot resume');
        const noGrant = btoa(new TextDecoder().decode(decode(AGGREGATE_CONTRACT)).split('\n').filter(/**
     * Removes library host grants to construct a negative contract fixture.
     * @param {string} l - Contract line.
     * @returns {boolean} Whether the line should be retained.
     */ l => !l.startsWith('library-host')).join('\n'));
        await instance(GRANTED_APP, noGrant, [['demo/bridge', GRANTED_LIB]], 'library host function not granted');
        await instance(GRANTED_STATIC, noGrant, [], 'library host function not granted');
        const grantedInside = await instance(GRANTED_STATIC, AGGREGATE_CONTRACT);
        assert(grantedInside.invoke(ids.Evaluate)[0] === 1, 'contained library request');
        // A fresh instance can grow beyond the former 128 MiB ceiling.
        const { exports: growth } = await WebAssembly.instantiate(mod, {});
        const memoryPages = growth.memory.buffer.byteLength / 65536;
        if (memoryPages < 2049) growth.memory.grow(2049 - memoryPages);
        assert(growth.memory.buffer.byteLength / 65536 >= 2049, 'memory grows beyond former 128 MiB ceiling');
        const malformed = decode(APP);
        await instance(malformed.slice(0, malformed.length - 1), LOGIC_CONTRACT, [], null, 'truncated');
        // Mutate genuine NXBF and assert that malformed input is rejected without a WASM trap.
        const { exports: fuzz } = await WebAssembly.instantiate(mod, {});
        let rng = 0x9e3779b9;
        /**
         * Advances the deterministic xorshift state for repeatable malformed-input tests.
         * @returns {number} Next unsigned 32-bit value.
         * @remarks Mutates the captured RNG state.
         */
        const rand = () => {
            rng ^= rng << 13;
            rng ^= rng >>> 17;
            rng ^= rng << 5;
            return rng >>> 0;
        };
        for (let i = 0; i < 64; i++) {
            fuzz.nexa_reset();
            let raw = decode(i % 4 < 2 ? WINDOWS : EVENT_ARGUMENTS);
            if (i % 2 === 0) {
                // A cut exactly between sections can be a valid container. Cut within a section.
                const boundaries = new Set([5, ...sections(raw).map(section => section.end)]);
                let cut = rand() % raw.length;
                while (boundaries.has(cut)) cut--;
                raw = raw.slice(0, cut);
            }
            else {
                raw[rand() % raw.length] ^= 1 + (rand() % 255);
            }
            assert(fuzz.nexa_input_size(raw.length) === 0, 'fuzz input size');
            for (let j = 0; j < raw.length; j++)
                assert(fuzz.nexa_input_byte(j, raw[j]) === 0, 'fuzz input byte');
            const status = fuzz.nexa_load_app();
            assert(status === 0 || status === 1, 'invalid ABI status');
            if (i % 2 === 0)
                assert(status === 1, 'truncated NXBF accepted');
        }
        out.textContent = 'PASS: explicit event arguments, current state, keyed reorder; real WASM dynamic timers, windows, aggregate host roundtrip, library grants and origin, task cancellation, precompiled generic exports, memory limit; real WASM language, numeric values, interfaces, inferred generics, compact range, break/continue, switch, aliases, std, host ABI, independent instances, exported library types and UI, transitive graphs, cycle rejection, sensitive metadata, optional host provider, privacy state, shared stores, persistent snapshots and typed component events, required NX# root and public view examples';
        out.setAttribute('data-status', 'PASS');
    })().catch(/**
 * Reports an uncaught regression failure to the browser harness.
 * @param {Error} error - Rejection reason.
 * @returns {void}
 * @remarks Updates visible output and the FAIL status attribute.
 */ error => {
            const out = document.getElementById('result');
            out.textContent = 'FAIL: ' + error.message;
            out.setAttribute('data-status', 'FAIL');
        });
