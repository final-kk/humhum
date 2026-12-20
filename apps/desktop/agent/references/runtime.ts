import { createRequire } from "node:module";
import { dirname, resolve } from "node:path";

export const readerResources = () => [
  process.env.HUMHUM_AGENT_READER_ROOT,
  resolve(dirname(process.execPath), "agent-readers"),
  ...(typeof __dirname === "string" ? [resolve(__dirname, "../../apps/desktop")] : []),
  resolve(process.cwd(), "apps/desktop"),
  process.cwd(),
].filter((directory): directory is string => !!directory)
  .map(directory => createRequire(resolve(directory, "package.json")));
