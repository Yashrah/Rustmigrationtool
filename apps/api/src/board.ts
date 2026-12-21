import { createTasksInChunks, type TaskBatches, type TaskInBatch } from "@vercel/board";
import type { Plan } from "./planner.ts";

export function boardPublisher(board: TaskBatches, channel = "migrations") {
  return async (plan: Plan) => {
    const { repoUrl, commit } = plan.source;
    const tasks: TaskInBatch[] = plan.tasks.map((task) => {
      const text = [
        task.title,
        [repoUrl, commit].filter(Boolean).join(" @ "),
        `Verification units: ${JSON.stringify(task.units)}`,
        task.instructions,
      ]
        .filter(Boolean)
        .join("\n\n");
      return {
        key: task.id,
        needs: task.dependsOn.map((key) => ({ key })),
        noSync: true,
        // Keep long route lists and recursive groups in full in the API plan.
        text:
          text.length <= 10000
            ? text
            : `${text.slice(0, 9900).toWellFormed()}…\n\nSee the saved plan for the full task.`,
        labels: {
          kind: "rust-migration",
          task_type: task.kind,
          plan_id: plan.planId,
          step: task.id,
          stage: String(task.stage),
          ...(repoUrl && { repo_url: repoUrl }),
        },
      };
    });
    const roots = await createTasksInChunks(board, channel, tasks, { id: `plan-${plan.planId}` });
    const taskIds: Record<string, string> = {};
    for (const [index, task] of plan.tasks.entries()) {
      const root = roots[index];
      if (!root) throw new Error("Board did not return every task");
      taskIds[task.id] = root.id;
    }
    return { channel, taskIds };
  };
}

export type PublishPlan = ReturnType<typeof boardPublisher>;
