import { useCallback, useState } from "react";
import { useLocale } from "./index.ts";

type Message = string | (() => string);

// Translate app feedback during render so a notice can outlive a language change.
// Diagnostics from the host or external services are already text.
export function useMessage() {
  useLocale();
  const [value, store] = useState<Message>("");
  const set = useCallback((next?: Message) => store(() => next ?? ""), []);
  return [typeof value === "function" ? value() : value, set] as const;
}
