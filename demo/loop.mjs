export async function verificationLoop({ migrate, compare, decide, replan, onFailure, onPass, onPause, maxFailures = 5 }) {
  const history = [];
  let feedback = "";
  for (let attempt = 1; attempt <= maxFailures; attempt++) {
    await migrate(attempt, feedback);
    const issues = await compare(attempt);
    if (!Array.isArray(issues)) throw new Error("Verification must return a list of issues");
    if (issues.length === 0) {
      await onPass(attempt, history);
      return { status: "passed", attempts: attempt, failures: history.length };
    }
    history.push({ attempt, issues });
    await onFailure(attempt, issues);
    if (attempt === maxFailures) {
      await onPause(history);
      return { status: "human_review", attempts: attempt, failures: history.length };
    }
    const decision = await decide(attempt, issues);
    if (!decision || !["plan", "migrate"].includes(decision.next) || typeof decision.reason !== "string") throw new Error("Verification agent returned an invalid decision");
    feedback = `${JSON.stringify(issues, null, 2)}\nVerifier: ${decision.reason}`;
    if (decision.next === "plan") feedback += `\nRevised plan: ${await replan(attempt, feedback)}`;
  }
  throw new Error("Unreachable verification state");
}
