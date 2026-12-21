// Rust port of __UNIT__, written by `migrate bind`.
//
// call(item) takes the same JSON-style case as the parity check and returns
// what the original returns. Where the original throws, this throws an error
// of the same class (a PortError carrying that name when it is not a global).
// callMany(items) does a whole list in one crossing into Rust and gives
// { ok: result } or { err: class name } for each.
import { createRequire } from "node:module";

const native = createRequire(import.meta.url)("./native.node");

export class PortError extends Error {}

function raise(name) {
  const kind = globalThis[name];
  if (typeof kind === "function" && (kind === Error || kind.prototype instanceof Error)) {
    return new kind();
  }
  const error = new PortError(name);
  Object.defineProperty(error.constructor, "name", { value: name });
  return error;
}

const text = (value) => JSON.stringify(value) ?? "null";

export function call(item) {
  try {
    return JSON.parse(native.call(text(item)));
  } catch (error) {
    throw raise(error.message);
  }
}

export const callMany = (items) => JSON.parse(native.callMany(text(items)));
