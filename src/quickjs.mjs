import { readFileSync } from "node:fs";

const read = file => readFileSync(new URL(file, import.meta.url));
const operations = JSON.parse(read("../operations.json"));
const source = read("bundle.js").toString();

export function instantiate(load, imports) {
  function write(text) {
    const bytes = Buffer.from(text);
    const ptr = core.cabi_realloc(0, 0, 1, bytes.length);
    new Uint8Array(core.memory.buffer, ptr, bytes.length).set(bytes);
    return [ptr, bytes.length];
  }
  function string(ptr, len) {
    return Buffer.from(core.memory.buffer, ptr, len).toString();
  }
  function lower(api, names) {
    return {
      call(op, ptr, len, result) {
        let response, error = 0;
        try {
          response = api.call(names[op], string(ptr, len));
        } catch (reason) {
          error = 1;
          response = String(reason);
        }
        const [start, size] = write(response);
        new Uint32Array(core.memory.buffer, result, 3).set([error, start, size]);
      },
    };
  }
  const core = new WebAssembly.Instance(load("../quickjs.wasm"), {
    wasi_snapshot_preview1: {
      clock_time_get(id, precision, ptr) {
        const ns = id === 0 ? BigInt(Date.now()) * 1000000n : process.hrtime.bigint();
        new DataView(core.memory.buffer).setBigUint64(ptr, ns, true);
        return 0;
      },
    },
    "maypop:baas/host@0.1.0": lower(imports["maypop:baas/host"], operations),
    "maypop:baas/feed@0.1.0": lower(imports["maypop:baas/feed"], ["post", "remove"]),
  }).exports;
  core._initialize();
  return {
    handle(input) {
      const ptr = core.handle(...write(input + "\n" + source));
      const [start, size] = new Uint32Array(core.memory.buffer, ptr, 2);
      return string(start, size);
    },
  };
}
