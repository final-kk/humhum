import { decodeBuffer } from "encoding-sniffer";
import { parse, type DefaultTreeAdapterTypes as Tree } from "parse5";

const excluded = new Set(["script", "style", "noscript", "template", "svg"]);

// Documents can be deeper than the JavaScript call stack. Skip excluded subtrees
// consistently for page validation, text extraction and link discovery.
function* visibleNodes(root: Tree.Document | Tree.Element) {
  const pending = root.childNodes.slice().reverse();
  while (pending.length) {
    const node = pending.pop()!;
    if ("tagName" in node) {
      if (excluded.has(node.tagName)) continue;
      yield node;
      for (let i = node.childNodes.length - 1; i >= 0; i--) pending.push(node.childNodes[i]);
    } else if (node.nodeName === "#text") {
      yield node;
    }
  }
}

function textContent(root?: Tree.Element) {
  if (!root) return "";
  const parts: string[] = [];
  for (const node of visibleNodes(root)) {
    if ("value" in node) parts.push(node.value);
  }
  return parts.join("").trim();
}

function attribute(node: Tree.Element, name: string) {
  return node.attrs.find(attr => attr.name === name)?.value;
}

export function readHtml(bytes: Buffer, contentType?: string) {
  const charset = contentType?.match(/charset\s*=\s*["']?([a-z0-9._-]+)/i)?.[1];
  const document = parse(decodeBuffer(bytes, { defaultEncoding: "UTF-8", transportLayerEncodingLabel: charset }));
  let title: Tree.Element | undefined;
  let heading: Tree.Element | undefined;
  let main: Tree.Element | undefined;
  let body: Tree.Element | undefined;
  let password = false;
  const links: { href: string; label: string }[] = [];

  for (const node of visibleNodes(document)) {
    if (!("tagName" in node)) continue;
    switch (node.tagName) {
      case "title": title ??= node; break;
      case "h1": heading ??= node; break;
      case "body": body ??= node; break;
      case "article":
      case "main": main ??= node; break;
      case "input":
        password ||= attribute(node, "type")?.toLowerCase() === "password";
        break;
      case "a":
      case "img": {
        const href = attribute(node, node.tagName === "a" ? "href" : "src");
        if (href !== undefined) links.push({ href, label: textContent(node) || attribute(node, "alt") || "" });
        break;
      }
    }
  }

  return {
    title: textContent(title),
    heading: textContent(heading),
    text: textContent(main ?? body).replace(/\s+/g, " "),
    links,
    password,
  };
}
