import { mkdir, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import type { DiscoveryDocument } from "./contract.ts";
import { runEngine, runProfile, runRouteProfile } from "./engine.ts";
import { cloneRepo } from "./repo.ts";
import { recordJob, resolveOutDir } from "./store.ts";

export type DiscoverOptions = {
  outDir?: string;
  clone?: typeof cloneRepo;
  profile?: typeof runProfile;
  routeProfile?: typeof runRouteProfile;
  jobId?: string;
};

export type DiscoverResult = {
  document: DiscoveryDocument;
  documentPath: string;
  detailsPath: string;
  outDir: string;
};

function runDirectoryName(repoUrl: string, commit: string): string {
  const path = new URL(repoUrl).pathname.replace(/\/+$/, "").replace(/\.git$/, "");
  const [repo, owner] = path.split("/").filter(Boolean).reverse();
  const base = [owner, repo].filter(Boolean).join("-") || "repo";
  return `${base}-${commit.slice(0, 7)}`;
}

export async function discover(
  repoUrl: string,
  options: DiscoverOptions = {},
): Promise<DiscoverResult> {
  const clone = options.clone ?? cloneRepo;
  const profile = options.profile ?? runProfile;
  const routeProfile = options.routeProfile ?? runRouteProfile;
  const outDir = resolveOutDir(options.outDir);

  const cloned = await clone(repoUrl);
  const dir = join(outDir, runDirectoryName(repoUrl, cloned.commit));
  const documentPath = join(dir, "discovery.json");
  const detailsPath = join(dir, "discovery.details.json");
  try {
    await mkdir(dir, { recursive: true });
    const document = await runEngine(
      cloned.dir,
      { repoUrl, commit: cloned.commit },
      { out: documentPath, detailsOut: detailsPath },
    );
    const profileResult = await profile();
    if (profileResult !== undefined) {
      if ("profile" in profileResult) {
        document.profile = profileResult.profile;
      } else {
        document.profileError = profileResult.profileError;
      }
      await writeFile(documentPath, `${JSON.stringify(document, null, 2)}\n`);
    }
    const routeResult = await routeProfile({ repoDir: cloned.dir, detailsPath });
    if (routeResult !== undefined) {
      if ("routeProfile" in routeResult) {
        document.routeProfile = routeResult.routeProfile;
      } else {
        document.routeProfileError = routeResult.routeProfileError;
      }
      await writeFile(documentPath, `${JSON.stringify(document, null, 2)}\n`);
    }
    if (options.jobId !== undefined) {
      await recordJob(outDir, {
        jobId: options.jobId,
        repoUrl,
        commit: document.source.commit ?? "",
        generatedAt: document.generatedAt,
        documentPath,
      });
    }
    return { document, documentPath, detailsPath, outDir };
  } catch (error) {
    await rm(dir, { recursive: true, force: true });
    throw error;
  } finally {
    await cloned.cleanup();
  }
}
