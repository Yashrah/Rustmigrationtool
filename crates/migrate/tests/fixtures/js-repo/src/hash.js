/** 32-bit FNV-1a hash of a string's UTF-16 code units. */
export function fnv1a(text) {
  if (typeof text !== "string") throw new TypeError("text must be a string");
  let hash = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    hash ^= text.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return hash >>> 0;
}
