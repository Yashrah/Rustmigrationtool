import { createHash } from "node:crypto";
import { lstat, readdir, readFile, writeFile } from "node:fs/promises";
import { join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

async function rustHash(root) {
  const hash = createHash("sha256");
  async function visit(dir) {
    const entries = (await readdir(dir)).sort();
    for (const name of entries) {
      if (dir === root && (name === "target" || name === ".git")) continue;
      const path = join(dir, name);
      const info = await lstat(path);
      if (info.isSymbolicLink()) throw new Error("Rust workspace cannot contain symbolic links");
      if (info.isDirectory()) await visit(path);
      else if (info.isFile()) {
        const data = await readFile(path);
        hash.update(JSON.stringify(relative(root, path).split(sep).join("/")));
        hash.update(String(data.length));
        hash.update("\0");
        hash.update(data);
      } else throw new Error("Unsupported file in Rust workspace");
    }
  }
  await visit(root);
  return hash.digest("hex");
}

export async function writeReceipt(work, task, commit, runId, scope) {
  const rust = resolve(work, "rust");
  const receipt = { task, commit, rust, rustHash: await rustHash(rust), runId, scope };
  await writeFile(join(work, "verification-passed.json"), JSON.stringify(receipt));
}

export async function checkReceipt(work, task, commit, rust) {
  if (!task || !commit) throw new Error("A verified Board task and source commit are required");
  const receipt = JSON.parse(await readFile(join(work, "verification-passed.json"), "utf8"));
  if (
    receipt.task !== task ||
    receipt.commit !== commit ||
    receipt.rust !== resolve(rust) ||
    receipt.rustHash !== (await rustHash(resolve(rust)))
  ) {
    throw new Error("Verification receipt does not match this task, source or Rust workspace");
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [, , action, work, task, commit, rust] = process.argv;
  if (action !== "check" || !work || !rust) {
    console.error("Usage: receipt.mjs check WORK TASK COMMIT RUST");
    process.exitCode = 1;
  } else
    checkReceipt(work, task, commit, rust).catch((error) => {
      console.error(`Verification required: ${error.message}`);
      process.exitCode = 1;
    });
}
