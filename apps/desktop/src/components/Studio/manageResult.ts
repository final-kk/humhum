import type { ManageResult } from "../../../agent/manage.ts";
import { tr } from "../../i18n/index.ts";

export function manageMessage(result: ManageResult): string {
  const { status, capabilities } = result;
  switch (status.kind) {
    case "search": return tr("connection.searchResult", { count: status.count, ms: status.ms });
    case "fetch": return tr("connection.fetchResult", { count: status.bytes, ms: status.ms });
    case "script": return tr("connection.scriptLoaded");
    case "usage": return tr("connection.usageOpened");
    case "login": return tr("connection.verified");
    case "no_session": return tr("connection.noSession");
    case "signed_out": return tr("connection.signedOut");
    case "local_only": return tr("connection.localOnly");
    case "catalog": return result.models
      ? tr("connection.synced", { count: result.models.length })
      : tr("connection.missingResult");
    case "capabilities":
      if (!capabilities) return tr("connection.missingResult");
      if (!capabilities.connectionVerified) return tr("connection.unverified");
      return capabilities.nativeSearch ? tr("connection.nativeVerified") : tr("connection.nativeRetry");
    case "chat":
      if (!capabilities) return tr("connection.missingResult");
      return [
        tr("connection.toolsVerified"),
        capabilities.nativeSearch ? tr("connection.nativeVerified")
          : capabilities.searchUnavailable ? tr("connection.nativeUnavailable") : tr("connection.noNative"),
        status.image_failed ? tr("connection.imageFailed") : "",
      ].filter(Boolean).join(" ");
    case "listen": return status.text;
    case "decision": return tr("connection.decisionResult", { answer: status.answer });
    case "audio": return tr("connection.audioReturned");
  }
}
