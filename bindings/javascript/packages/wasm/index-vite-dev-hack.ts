import { isWebWorker, setupMainThread, setupWebWorker } from "@zefirdb/wasm-common";
import { zefirdbWasm } from "./wasm-inline.js";

let napiModule = {
  exports: {
    Database: {} as any,
    Opfs: {} as any,
    OpfsFile: {} as any,
    Statement: {} as any,
    initThreadPool: {} as any,
  }
};

export let MainWorker = null;
if (isWebWorker()) {
  setupWebWorker();
} else {
  // Vite has issues with loading wasm modules and worker in dev server: https://github.com/vitejs/vite/issues/8427
  // So, the mitigation for dev server only is:
  // 1. inline wasm binary in the source code in order to avoid issues with loading it from the file
  // 2. use same file as worker entry point
  const __wasmFile = await zefirdbWasm();

  napiModule = await setupMainThread(__wasmFile, () => {
    const worker = new Worker(import.meta.url, {
      name: 'zefirdb-database',
      type: 'module',
    })
    MainWorker = worker;
    return worker
  });
}

export default napiModule.exports
export const Database = napiModule.exports.Database
export const Opfs = napiModule.exports.Opfs
export const OpfsFile = napiModule.exports.OpfsFile
export const Statement = napiModule.exports.Statement
export const initThreadPool = napiModule.exports.initThreadPool
