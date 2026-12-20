import { useProjectStore } from "../../store/projectStore";
import type { BeatRange } from "../../types/schema";

export async function setCycle(loop_region: BeatRange | null) {
  const { controlTransport, loopEnabled, executeCommand, projectVersion } = useProjectStore.getState();
  const ok = await executeCommand({ type: "set_loop_region", loop_region }, projectVersion ?? undefined);
  if (ok && loopEnabled !== !!loop_region) await controlTransport({ type: "set_loop", enabled: !!loop_region, range: null });
}
