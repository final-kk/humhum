import { mkdir, writeFile } from "node:fs/promises";
import { join, isAbsolute } from "node:path";

// Only seed a fresh, isolated test daemon. A reused fixture owns its resource roots.
export async function seedPaths(config, collection, plugins = []) {
  if (![config, collection, ...plugins].every(p => isAbsolute(p))) throw Error("Expected absolute resource roots");
  await mkdir(config, { recursive: true });
  const paths = {
    project_directory: collection, import_directory: collection,
    adapter_search_paths: [], vst3_preset_search_paths: [], vst3_search_paths: plugins,
    include_default_vst3_paths: plugins.length === 0,
    diffsinger_search_paths: [], include_default_diffsinger_paths: true,
  };
  try {
    await writeFile(join(config, "paths.json"), JSON.stringify(paths), { flag: "wx" });
  } catch (error) {
    if (error.code !== "EEXIST") throw error;
  }
}
