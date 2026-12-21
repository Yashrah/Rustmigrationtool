// Collapse mutually recursive units before ordering them. Both passes are
// iterative so a long import chain cannot exhaust the JS call stack.
export function dependencyGroups(graph: Map<string, string[]>): string[][] {
  const reverse = new Map<string, string[]>();
  for (const key of graph.keys()) reverse.set(key, []);
  for (const [key, dependencies] of graph) {
    for (const dependency of dependencies) reverse.get(dependency)?.push(key);
  }

  // Postorder on the reverse graph, then components on the original graph,
  // gives a topological order with prerequisites before consumers (Kosaraju).
  const seen = new Set<string>();
  const order: string[] = [];
  for (const key of reverse.keys()) {
    if (seen.has(key)) continue;
    seen.add(key);
    const stack = [{ key, next: 0 }];
    while (stack.length) {
      const frame = stack[stack.length - 1];
      if (!frame) break;
      const child = reverse.get(frame.key)?.[frame.next++];
      if (child === undefined) {
        order.push(frame.key);
        stack.pop();
      } else if (!seen.has(child)) {
        seen.add(child);
        stack.push({ key: child, next: 0 });
      }
    }
  }

  seen.clear();
  const groups: string[][] = [];
  for (const key of order.reverse()) {
    if (seen.has(key)) continue;
    const group: string[] = [];
    const pending = [key];
    while (pending.length) {
      const current = pending.pop();
      if (current === undefined || seen.has(current)) continue;
      seen.add(current);
      group.push(current);
      for (const dependency of graph.get(current) ?? []) pending.push(dependency);
    }
    groups.push(group.sort());
  }
  return groups;
}
