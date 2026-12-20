import { copyText, item, openMenu } from "../../Studio/menuActions";
import { tr, useLocale } from "../../../i18n/index.ts";
import { Check, Copy } from "lucide-react";
import { Children, isValidElement, memo, useMemo, useState, type ReactNode } from "react";
import Markdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import type { ProjectVersion } from "../../../types/schema";
import type { Trace, Turn } from "../agentStore";
import { AudioCard } from "../AudioCard";
import { GeneratedAudioCard } from "../GeneratedMedia";
import { CandidateCard } from "../CandidateCard";
import { QuestionPrompt, QuestionReply } from "../QuestionDock";
import { RenderAudio } from "../RenderAudio";
import { timelineBlocks } from "../turnTimeline";
import { hasUnclosedFence, NODE_MARKER_EXACT_RE, type ChatNode } from "../turnDocument";
import { StepGroupNode } from "./StepGroupNode";
import { ThinkingNode } from "./ThinkingNode";

export function splitMarkdownBlocks(markdown: string): string[] {
  if (!markdown) return [];
  const lines = markdown.split(/\r?\n/);
  const blocks: string[] = [];
  let current: string[] = [];
  let fenceChar: "`" | "~" | null = null;
  let fenceLen = 0;

  const flush = () => {
    const joined = current.join("\n").trim();
    if (joined) blocks.push(joined);
    current = [];
  };

  for (const line of lines) {
    const trimmed = line.trim();
    if (!fenceChar) {
      if (NODE_MARKER_EXACT_RE.test(trimmed)) {
        flush();
        blocks.push(trimmed);
        continue;
      }
      const fenceMatch = /^(`{3,}|~{3,})(.*)$/.exec(line.trimStart());
      if (fenceMatch && !(fenceMatch[1][0] === "`" && fenceMatch[2].includes("`"))) {
        fenceChar = fenceMatch[1][0] as "`" | "~";
        fenceLen = fenceMatch[1].length;
        current.push(line);
        continue;
      }
      if (trimmed === "") {
        flush();
        continue;
      }
      current.push(line);
    } else {
      current.push(line);
      const closeRe = new RegExp(`^\\${fenceChar}{${fenceLen},}[ \\t]*$`);
      if (closeRe.test(line.trimStart())) {
        fenceChar = null;
        fenceLen = 0;
      }
    }
  }
  flush();
  return blocks;
}

function CodeBlock({ children }: { children: ReactNode }) {
  const [copied, setCopied] = useState(false);
  const child = Children.toArray(children)[0];
  let language = "";
  let rawCode = "";

  if (isValidElement<{ className?: string; children?: ReactNode }>(child)) {
    const match = /language-([^\s]+)/.exec(child.props.className ?? "");
    if (match) language = match[1];
    rawCode = String(child.props.children ?? "").replace(/\n$/, "");
  }

  return (
    <div className="chat-code-block" onContextMenu={e => openMenu(e,
      [[item(Copy, tr("agent.copyCode"), () => copyText(rawCode))]])}>
      <div className="chat-code-head">
        <span className="mono">{language || "code"}</span>
        <button
          type="button"
          className="chat-code-copy"
          aria-label={tr("agent.copyCode")}
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(rawCode);
              setCopied(true);
              window.setTimeout(() => setCopied(false), 1600);
            } catch {
              // ignore clipboard errors
            }
          }}
        >
          {copied ? <Check size={12} /> : <Copy size={12} />}
          <span>{copied ? tr("common.copied") : tr("common.copy")}</span>
        </button>
      </div>
      <pre>{children}</pre>
    </div>
  );
}

const proseComponents: Components = {
  pre: ({ children }) => <CodeBlock>{children}</CodeBlock>,
  a: ({ href, children }) => (
    <a href={href} target="_blank" rel="noreferrer">
      {children}
    </a>
  ),
};

export const ProseBlock = memo(function ProseBlock({ text }: { text: string }) {
  useLocale();
  return (
    <div className="agent-prose">
      <Markdown
        remarkPlugins={[remarkGfm]}
        skipHtml
        disallowedElements={["img", "iframe"]}
        components={proseComponents}
      >
        {text}
      </Markdown>
    </div>
  );
});

const NodeRenderer = memo(function NodeRenderer({
  node,
  trace,
  active,
  projectVersion,
}: {
  node: ChatNode;
  trace?: Trace[];
  active: boolean;
  projectVersion: ProjectVersion | null;
}) {
  useLocale();
  switch (node.kind) {
    case "thinking":
      return <ThinkingNode node={node} turnActive={active} />;
    case "toolOutput":
      return <QuestionPrompt trace={trace ?? []} callId={node.callId} active={active} />;
    case "answer":
      return <QuestionReply trace={trace ?? []} callId={node.callId} active={active} />;
    case "step":
      return (
        <StepGroupNode
          node={node}
          trace={trace ?? []}
          active={active}
          projectVersion={projectVersion}
        />
      );
    case "chart":
      return (
        <div className="chat-node-media">
          <AudioCard chart={node.chart} />
        </div>
      );
    case "audio":
      return (
        <div className="chat-node-media">
          <GeneratedAudioCard audio={node.audio} />
        </div>
      );
    case "warning":
      return (
        <div className="chat-node-warning" role="alert">
          {node.text}
        </div>
      );
  }
});

export const ChatMarkdown = memo(function ChatMarkdown({
  turn,
  active,
  projectVersion,
}: {
  turn: Turn;
  active: boolean;
  projectVersion: ProjectVersion | null;
}) {
  useLocale();
  const blocks = useMemo(() => timelineBlocks(splitMarkdownBlocks(turn.markdown), turn),
    [turn.markdown, turn.nodes, turn.trace]);

  if (!blocks.length) return null;

  return (
    <div className="chat-doc">
      {blocks.map((block, index) => {
        if (typeof block !== "string") {
          if (block.kind === "candidate") return <CandidateCard key={block.id} candidateId={block.candidateId} turnId={turn.id} />;
          if (block.kind === "render") return <RenderAudio key={block.id} {...block.previews} />;
          const isStep = block.kind === "step";
          const withTrace = isStep || block.kind === "toolOutput" || block.kind === "answer";
          return (
            <NodeRenderer
              key={block.id}
              node={block}
              trace={withTrace ? turn.trace : undefined}
              active={withTrace || block.kind === "thinking" ? active : false}
              projectVersion={isStep ? projectVersion : null}
            />
          );
        }

        const isLast = index === blocks.length - 1;
        const displayText =
          active && isLast && hasUnclosedFence(block) ? `${block}\n\`\`\`` : block;

        return <ProseBlock key={`b_${index}`} text={displayText} />;
      })}
    </div>
  );
});
