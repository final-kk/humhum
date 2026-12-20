import { tr } from "../i18n/index.ts";
import { useProjectStore } from "../store/projectStore";
import type { ActiveProject, ProjectSettings } from "../types/schema";

export function joinPath(parent: string, leaf: string) {
  return parent.replace(/[/\\]+$/, "") + (parent.includes("\\") ? "\\" : "/") + leaf;
}

export function projectCollection() {
  const snapshot = useProjectStore.getState().settingsSnapshot;
  return snapshot?.settings.paths.project_directory ?? snapshot?.default_projects_dir;
}

export async function rememberExport(project: ActiveProject, settings: ProjectSettings["export"]) {
  const current = useProjectStore.getState();
  if (current.activeProject?.instance_id !== project.instance_id) throw new Error(tr("errors.projectChanged"));
  await current.updateProjectSettings({ export: settings });
}
