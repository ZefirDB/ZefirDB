interface BrowserImports {
    is_web_worker(): boolean;
    lookup_file(ptr: number, len: number): number;
    read(handle: number, ptr: number, len: number, offset: number): number;
    read_async(handle: number, ptr: number, len: number, offset: number, c: number): any;
    write(handle: number, ptr: number, len: number, offset: number): number;
    write_async(handle: number, ptr: number, len: number, offset: number, c: number): any;
    sync(handle: number): number;
    sync_async(handle: number, c: number): any;
    truncate(handle: number, len: number): number;
    truncate_async(handle: number, len: number, c: number): any;
    size(handle: number): number;
}
declare function mainImports(worker: Worker, completeOpfs: (c: any, r: any) => void): BrowserImports;
declare function workerImports(opfs: OpfsDirectory, memory: WebAssembly.Memory): BrowserImports;
declare class OpfsDirectory {
    fileByPath: Map<String, {
        handle: number;
        sync: FileSystemSyncAccessHandle;
    }>;
    fileByHandle: Map<number, FileSystemSyncAccessHandle>;
    fileHandleNo: number;
    constructor();
    registerFile(path: string): Promise<void>;
    unregisterFile(path: string): Promise<void>;
    lookupFileHandle(path: string): number | null;
    read(handle: number, buffer: Uint8Array, offset: number): number;
    write(handle: number, buffer: Uint8Array, offset: number): number;
    sync(handle: number): number;
    truncate(handle: number, size: number): number;
    size(handle: number): number;
}
declare function waitForWorkerResponse(worker: Worker, id: number, timeoutMs?: number): Promise<any>;
declare function registerFileAtWorker(worker: Worker, path: string): Promise<void>;
declare function unregisterFileAtWorker(worker: Worker, path: string): Promise<void>;
declare function isWebWorker(): boolean;
declare function setupWebWorker(): void;
declare function setupMainThread(wasmFile: ArrayBuffer, factory: () => Worker): Promise<any>;
declare class IONotifier {
    private waiters;
    waitForCompletion(): Promise<void>;
    notify(): void;
}
declare const ioNotifier: IONotifier;
export { OpfsDirectory, workerImports, mainImports as MainDummyImports, waitForWorkerResponse, registerFileAtWorker, unregisterFileAtWorker, isWebWorker, setupWebWorker, setupMainThread, ioNotifier };
//# sourceMappingURL=index.d.ts.map