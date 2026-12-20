import { tr } from "../../i18n/index.ts";
import type { AudioGeneration } from "../../../agent/protocol.ts";
import type { EnabledModel } from "../../../agent/modelCatalog.ts";

export interface MusicSource {
  action:"reference"|"continue"|"info";
  clipId?:string;
  generation?:AudioGeneration;
}
export function showMusic(source:MusicSource){
  window.dispatchEvent(new CustomEvent("humhum-music-source",{detail:source}));
}
export function continuationIssue(active:EnabledModel|undefined,g?:AudioGeneration){
  if(!g?.continuation_id)return tr("music.noContinuation");
  if(!active?.spec.music?.continuation||active.id.providerId!==g.provider_id||active.id.slug!==g.model||active.spec.protocol!==g.protocol)
    return tr("music.selectModel", { name: g.model });
}
