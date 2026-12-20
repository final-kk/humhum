import type { ToolSpec, StartRequest } from "../../protocol.ts";
import { ReferenceReads } from "../../references/tools.ts";
import { controls, instructions } from "./prompt.ts";

export function scriptSurface(start: StartRequest, specs: ToolSpec[]) {
  const split = !!start.searchAsTools;
  const api = specs.filter((s) => s.name!=="ask_user" && (!split || !ReferenceReads.has(s.name)));
  const exposed = [...controls, ...specs.filter(s=>s.name==="ask_user"), ...(split ? specs.filter((s) => ReferenceReads.has(s.name)) : [])];
  const listening = api.some(s => s.name === "listen");
  const system =
    instructions(split) +
    api.filter(t => ["judge_audio", "generate_music_clip"].includes(t.name))
      .map(t => "\nstudio." + (t.name === "judge_audio" ? "judgeAudio" : "generateMusicClip") + " " + t.description).join("") +
    "\nEnabled external reference methods: " +
    (api
      .filter((t) => ReferenceReads.has(t.name))
      .map(
        (t) =>
          ({
            list_sources: "sources.list",
            pin_source: "sources.pin",
            unpin_source: "sources.unpin",
            analyze_source: "sources.analyze",
            transcribe_source: "sources.transcribe",
            find_sources: "sources.search",
            native_search: "sources.native",
            inspect_source: "sources.inspect",
            read_source: "sources.fetch",
          })[t.name],
      )
      .join(", ") || "none") +
    ". " +
    (listening && start.settings.nativeListen
      ? "Native listening is enabled. studio.listen, audio.listen, reviewFull and compare queue audio for your next model step. A queued receipt has status='queued' and no text. Finish the script, then listen and decide before making dependent edits. Anonymous labels still share this conversation. Check memory for coverage."
      : listening && start.settings.listen
        ? "Listening model enabled. studio.listen and audio.listen return verdict text."
        : "Listening unavailable.");
  return { api: api.filter(s => s.name !== "working_memory"), exposed, system };
}
