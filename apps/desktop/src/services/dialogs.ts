import { tr } from "../i18n/index.ts";
interface Content {
  title: string;
  message: string;
  detail?: string;
}

interface Confirmation extends Content {
  confirmLabel: string;
  cancelLabel?: string;
  danger?: boolean;
}

type Prompt = (Confirmation & { kind: "confirm" }) | (Content & { kind: "error" });
interface Request {
  id: number;
  prompt: Prompt;
  resolve(value: boolean): void;
}

// Each Tauri window owns its own queue. A late click on a previous dialog must
// never answer a new request, even if both requests have the same text.
export function createDialogService() {
  const queue: Request[] = [];
  const notices: (() => string)[] = [];
  const listeners = new Set<() => void>();
  let serial = 0;
  const publish = () => listeners.forEach(listener => listener());
  function enqueue(render: () => Prompt) {
    return new Promise<boolean>(resolve => {
      // Keep request identity and focus stable while another window changes the language.
      queue.push({ id: ++serial, get prompt() { return render(); }, resolve });
      if (queue.length === 1) publish();
    });
  }
  function answer(id: number, accepted: boolean) {
    const request = queue[0];
    if (request?.id !== id) return;
    queue.shift();
    publish();
    request.resolve(accepted);
  }
  return {
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => { listeners.delete(listener); };
    },
    current: (): Request | undefined => queue[0],
    notice: (): string | undefined => notices[0]?.(),
    notifyError(message: () => string) {
      if (notices.some(item => item() === message())) return;
      notices.push(message);
      publish();
    },
    dismissNotice() {
      notices.shift();
      publish();
    },
    confirmAction: (render: () => Confirmation) => enqueue(() => ({ ...render(), kind: "confirm" })),
    async showBlockingError(render: () => Content) {
      await enqueue(() => ({ ...render(), kind: "error" }));
    },
    answer,
    cancelAll() {
      const requests = queue.splice(0);
      if (requests.length) publish();
      for (const request of requests) request.resolve(false);
    },
  };
}

export const dialogs = createDialogService();
export const { confirmAction, showBlockingError } = dialogs;

export function confirmUnsavedChanges(action: "close" | "quit", name?: string) {
  return confirmAction(() => ({
    title: action === "quit" ? tr("errors.quit") : tr("errors.closeProject"),
    message: tr("errors.unsavedChanges", { target: name ? tr("common.quoted", { text: name }) : tr("common.currentProject") }),
    confirmLabel: action === "quit" ? tr("errors.quitAnyway") : tr("errors.closeAnyway"),
    cancelLabel: tr("common.keepEditing"),
    danger: true,
  }));
}
