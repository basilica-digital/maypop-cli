import { transpile } from "@bytecodealliance/jco-transpile";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, resolve, sep } from "node:path";

const [, component, destination] = process.argv;
const { files } = await transpile(component, { name: "guest", instantiation: "sync" });
for (const [file, bytes] of Object.entries(files)) {
  const path = resolve(destination, file);
  if (!path.startsWith(destination + sep)) throw new Error("Invalid component output");
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, bytes);
}
