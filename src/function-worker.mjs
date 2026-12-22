import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { parentPort, workerData } from "node:worker_threads";
import { instantiate } from "./guest.js";

const { input, buffer } = workerData;
const size = new Int32Array(buffer, 0, 1);
function call(op, args) {
  Atomics.store(size, 0, 0);
  parentPort.postMessage({ op, args });
  Atomics.wait(size, 0, 0);
  const length = Atomics.load(size, 0);
  const result = Buffer.from(buffer, 4, Math.abs(length)).toString();
  if (length < 0) throw result;
  return result;
}

const interfaces = {
  "maypop:baas/host": { call },
  "maypop:baas/feed": { call: (op, args) => call(`feed-${op}`, args) },
  "wasi:clocks/monotonic-clock": { now: () => process.hrtime.bigint() },
  "wasi:clocks/wall-clock": {
    now() {
      const ms = Date.now();
      return { seconds: BigInt(Math.floor(ms / 1000)), nanoseconds: (ms % 1000) * 1e6 };
    },
  },
  "wasi:random/random": {
    getRandomBytes: (length) => randomBytes(Number(length)),
    getRandomU64: () => randomBytes(8).readBigUInt64LE(),
  },
  "wasi:filesystem/preopens": { getDirectories: () => [] },
};
const imports = new Proxy(interfaces, {
  get(target, key) {
    return new Proxy(target[key] ?? {}, {
      get(api, name) {
        return api[name] ?? function unsupported() {
          throw new Error(`Unavailable offline: ${key}.${name}`);
        };
      },
    });
  },
});
const guest = instantiate(
  (file) => new WebAssembly.Module(readFileSync(new URL(file, import.meta.url))),
  imports,
);
parentPort.postMessage({ result: guest.handle(JSON.stringify(input)) });
