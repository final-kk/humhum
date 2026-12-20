import { tr, useLocale } from "../../../i18n/index.ts";
import { Brain, ChevronRight, Copy } from "lucide-react";
import { copyText, item, openMenu } from "../../Studio/menuActions";
import { memo, useMemo, useState } from "react";
import type { ChatNode } from "../turnDocument";
import { ProseBlock, splitMarkdownBlocks } from "./ChatMarkdown";

type ThinkingChatNode = Extract<ChatNode, { kind: "thinking" }>;

export const ThinkingNode = memo(function ThinkingNode({
  node,
  turnActive,
}: {
  node: ThinkingChatNode;
  turnActive: boolean;
}) {
  useLocale();
  const isLive = turnActive && node.streaming;
  const [open, setOpen] = useState(isLive);
  const blocks = useMemo(
    () => (open ? splitMarkdownBlocks(node.text) : []),
    [open, node.text]
  );

  return (
    <section className="chat-thinking" data-live={isLive || undefined} data-open={open || undefined}
      onContextMenu={event => openMenu(event, [
        [item(ChevronRight, tr(open ? "context.collapseDetails" : "context.expand"), () => setOpen(value => !value))],
        [item(Copy, tr("common.copy"), () => copyText(node.text), { disabled: !node.text })],
      ])}>
      <button
        type="button"
        className="chat-thinking-head"
        aria-expanded={open}
        onClick={() => setOpen((value) => !value)}
      >
        <span className="chat-thinking-icon" aria-hidden="true">
          {isLive ? <span className="chat-live-dot" /> : <Brain size={13} />}
        </span>
        <span className="chat-thinking-label">{isLive?tr("agent.receiving"):tr("agent.reasoning")}</span>
        <ChevronRight size={13} className="chat-chev" />
      </button>

      {open && (
        <div className="chat-thinking-body">
          {blocks.map((block, index) => (
            <ProseBlock key={`tb-${index}`} text={block} />
          ))}
        </div>
      )}
    </section>
  );
});
