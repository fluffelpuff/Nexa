/**
 * Serializes asynchronous host commands through a dedicated WebAssembly worker.
 * @module
 */
import { ABI_FINGERPRINT } from './fingerprint.js';
import { Abi, VmError, type Call } from './abi.js';
import { NsiProvider, type NsiCommand } from './nsi.js';
const providers: NsiProvider[] = [];
let abi: Abi | undefined, busy = false, stopped = false;
const scope = self as unknown as DedicatedWorkerGlobalScope;

/**
 * Processes one worker initialization or ABI command batch.
 * @param data - Command payload destructured from the incoming MessageEvent.
 * @returns Promise<void> after posting an output or error response.
 * @remarks Serializes commands using the busy flag, verifies matching source fingerprints, initializes the ABI once, and transfers output buffers. Reports caught VM errors separately from fatal transport errors.
 */
scope.onmessage = async ({ data }) => {
    // Do not allow overlapping commands to access the same VM input and output buffers.
    if (busy) {
        scope.postMessage({ id: data.id, fingerprint: ABI_FINGERPRINT, fatal: true, error: 'concurrent worker command' });
        return;
    }
    busy = true;
    try {
        // Reject mismatched SDK and worker builds before initializing or calling the VM.
        if (data.fingerprint !== ABI_FINGERPRINT)
            throw Error('Nexa SDK/worker fingerprint mismatch; deploy matching assets');
        if (stopped) throw Error('worker shut down');
        if (data.nsiShutdown === true) {
            stopped = true;
            const errors: string[] = [];
            // Every initialized provider gets one attempt, even if another fails.
            for (const [index, provider] of providers.entries()) {
                try { provider.shutdown(); }
                catch (error) { errors.push(`provider ${index}: ${error instanceof Error ? error.message : String(error)}`); }
            }
            providers.length = 0;
            if (errors.length) throw new VmError('nsi_shutdown', errors.join('; '));
            scope.postMessage({ id: data.id, fingerprint: ABI_FINGERPRINT, outputs: [] });
            return;
        }
        if (data.module) {
            if (abi)
                throw Error('worker already initialized');
            abi = await Abi.create(data.module);
            scope.postMessage({ id: data.id, fingerprint: ABI_FINGERPRINT, outputs: [] });
        }
        else {
            if (!abi)
                throw Error('worker not initialized');
            if (data.nsiModule) {
                let manifest: Uint8Array;
                try {
                    const provider = await NsiProvider.create(data.nsiModule, data.nsiImports);
                    // Retain even a provider whose manifest fails, for partial-init shutdown.
                    providers.push(provider);
                    manifest = provider.manifest();
                } catch (error) {
                    throw new VmError('nsi_provider', error instanceof Error ? error.message : String(error));
                }
                scope.postMessage({ id: data.id, fingerprint: ABI_FINGERPRINT, outputs: [manifest] }, [manifest.buffer]);
                return;
            }
            if (data.nsiCommand) {
                const command = data.nsiCommand as NsiCommand;
                const provider = providers[command.provider];
                if (!provider) throw Error('unknown NSI provider');
                // Provider errors are distinguishable from a VM transport failure.
                let output: Uint8Array;
                try { output = provider.invoke(command.operation, command.token, command.row, command.input); }
                catch (error) { throw new VmError('nsi_provider', error instanceof Error ? error.message : String(error)); }
                scope.postMessage({ id: data.id, fingerprint: ABI_FINGERPRINT, outputs: [output] }, [output.buffer]);
                return;
            }
            const calls = data.calls as Call[];
            if (!Array.isArray(calls))
                throw Error('invalid worker calls');
            const outputs = calls.map(c => abi!.call(c));
            // Transfer ownership of the output buffers instead of copying them.
            scope.postMessage({ id: data.id, fingerprint: ABI_FINGERPRINT, outputs }, outputs.map(x => x.buffer));
        }
    }
    catch (e) {
        scope.postMessage({ id: data.id, fingerprint: ABI_FINGERPRINT, error: e instanceof Error ? e.message : String(e), operation: e instanceof VmError ? e.operation : undefined, fatal: !(e instanceof VmError) });
    }
    // Release the command lock on both success and failure.
    finally {
        busy = false;
    }
};
