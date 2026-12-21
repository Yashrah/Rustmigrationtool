export function previewInspectorConfig(env: NodeJS.ProcessEnv) {
  if (!env.VERCEL || !["preview", "production"].includes(env.VERCEL_ENV ?? "") || env.BOARD_INSPECTOR_ENABLED !== "true") {
    return undefined;
  }
  return true;
}
