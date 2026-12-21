const repositoryPattern = /^https:\/\/[a-z0-9.-]+(?::\d+)?(?:\/[\w.-]+){2,}\/?$/i;

export function parseRepository(body: unknown): string | undefined {
  if (!body || typeof body !== "object" || !("repoUrl" in body)) return;
  const { repoUrl } = body;
  if (typeof repoUrl !== "string" || repoUrl.length > 256 || !repositoryPattern.test(repoUrl)) {
    return;
  }

  const parts = repoUrl.replace(/\/$/, "").split("/").slice(3);
  if (parts.some((part) => part === "." || part === ".." || part === ".git")) return;

  const url = URL.parse(repoUrl);
  if (!url || url.href.length > 256 || !/[a-z0-9]/.test(url.hostname)) return;
  if (url.hostname === "github.com" && parts.length !== 2) return;
  return url.href.replace(/\/$/, "");
}
