const escape = (text: string) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");

function emphasis(text: string): string {
  return text
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/__([^_]+)__/g, "<strong>$1</strong>")
    .replace(/(^|[^*])\*([^*\s][^*]*)\*/g, "$1<em>$2</em>");
}

function inline(source: string): string {
  const tokens = /`([^`]+)`|\[([^\[\]]+)\]\((https?:\/\/[^)\s]+)\)/g;
  const fragments: string[] = [];
  const text = escape(source).replace(tokens, (_, code, label, href) => {
    const fragment = code !== undefined
      ? `<code>${code}</code>`
      : `<a href="${href}" target="_blank" rel="noreferrer">${emphasis(label)}</a>`;
    return `<${fragments.push(fragment) - 1}>`;
  });
  return emphasis(text).replace(/<(\d+)>/g, (_, index) => fragments[index]);
}

/** `ConversationAnswer.format`: Markdown blocks joined with blank lines, list items with single breaks. */
export function formatAnswer(source: string): string {
  const out: string[] = [];
  let previous: "none" | "text" | "list" | "header" = "none";
  let blank = false;
  for (const raw of source.split("\n")) {
    const line = raw.trimEnd();
    if (!line.trim()) {
      blank = true;
      continue;
    }
    const header = /^(#{1,6})\s+(.*)$/.exec(line);
    const bullet = /^\s*[-*+]\s+(.*)$/.exec(line);
    const ordered = /^\s*(\d+)[.)]\s+(.*)$/.exec(line);
    const kind = header ? "header" : bullet || ordered ? "list" : "text";
    if (kind === "text" && previous === "text" && !blank) {
      out.push(" " + inline(line.trim()));
      blank = false;
      continue;
    }
    if (previous !== "none") out.push((kind === "list" && previous === "list") || previous === "header" ? "<br>" : "<br><br>");
    if (header) out.push(`<span class="${header[1].length === 1 ? "h1" : "h2"}">${inline(header[2])}</span>`);
    else if (bullet) out.push(`• ${inline(bullet[1])}`);
    else if (ordered) out.push(`${ordered[1]}. ${inline(ordered[2])}`);
    else out.push(inline(line.trim()));
    previous = kind;
    blank = false;
  }
  return out.join("");
}
