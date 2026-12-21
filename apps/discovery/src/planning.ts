import type { DiscoveryDocument } from "./contract.ts";

export async function sendToPlanning(
  document: DiscoveryDocument,
  url: string | undefined = process.env.PLANNING_URL,
): Promise<{ sent: false } | { sent: true; status: number; plan: unknown }> {
  if (!url) return { sent: false };
  const target = new URL(url);
  if (
    target.protocol !== "https:" &&
    !(target.protocol === "http:" && ["127.0.0.1", "localhost", "[::1]"].includes(target.hostname))
  ) {
    throw new Error("Planning requires HTTPS outside localhost");
  }
  const response = await fetch(target, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    redirect: "error",
    body: JSON.stringify(document),
    signal: AbortSignal.timeout(240_000),
  });
  if (!response.ok) {
    throw new Error(`Planning responded with HTTP ${response.status}`);
  }
  const plan = await response.json();
  if (
    !plan ||
    typeof plan.planId !== "string" ||
    !Array.isArray(plan.tasks) ||
    plan.tasks.length === 0 ||
    !plan.board?.taskIds ||
    !plan.tasks.every(
      (task: { id?: unknown }) =>
        typeof task?.id === "string" && typeof plan.board.taskIds[task.id] === "string",
    )
  ) {
    throw new Error("Planning did not confirm Board publication");
  }
  return { sent: true, status: response.status, plan };
}
