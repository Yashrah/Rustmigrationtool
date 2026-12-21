import { discover } from "./discover.ts";
import { sendToPlanning } from "./planning.ts";

const repoUrl = process.argv[2];
if (!repoUrl) {
  console.error("usage: node src/cli.ts <repoUrl>");
  process.exit(2);
}

try {
  const { document, documentPath, detailsPath } = await discover(repoUrl);
  const result = await sendToPlanning(document);
  console.log(
    JSON.stringify({
      documentPath,
      detailsPath,
      summary: document.summary,
      sent: result.sent,
      status: result.sent ? result.status : null,
    }),
  );
} catch (error) {
  console.error(
    JSON.stringify({
      error: error instanceof Error ? error.message : String(error),
    }),
  );
  process.exit(1);
}
