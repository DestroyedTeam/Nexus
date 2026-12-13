interface Fence {
  marker: string;
  language?: string;
  contentStart: number;
}

export interface MarkdownBlock {
  start: number;
  text: string;
  language?: string;
  open?: boolean;
}

interface ScanState {
  body: string;
  blocks: MarkdownBlock[];
  scanned: number;
  start: number;
  fence?: Fence;
  container: boolean;
  blank: boolean;
  references: boolean;
}

// Only commit complete lines. The final line can still turn into a fence,
// a list continuation or a setext underline on the next token.
export function scanMarkdown(body: string, previous?: ScanState): ScanState {
  const state: ScanState = previous && body.startsWith(previous.body)
    ? { ...previous, body, blocks: previous.blocks.slice() }
    : { body, blocks: [], scanned: 0, start: 0, container: false, blank: false, references: false };
  const finish = (end: number, closeAt?: number) => {
    const { start, fence } = state;
    if (fence?.language && closeAt !== undefined) {
      state.blocks.push(codeBlock(body, start, fence, closeAt, false));
    } else {
      const text = body.slice(start, end).trimEnd();
      if (text) state.blocks.push({ start, text });
    }
    state.start = end;
    state.container = state.blank = false;
    state.fence = undefined;
  };
  for (let end = body.indexOf("\n", state.scanned); end >= 0; end = body.indexOf("\n", state.scanned)) {
    const at = state.scanned;
    const line = body.slice(at, end).replace(/\r$/, "");
    state.scanned = end + 1;
    if (state.fence) {
      if (closes(line, state.fence)) finish(end + 1, at);
      continue;
    }
    if (!line.trim()) {
      state.blank = true;
      if (!state.container) finish(end + 1);
      continue;
    }
    const item = /^ {0,3}(?:[-+*]|\d{1,9}[.)])(?:\s|$)/.test(line);
    const indented = /^[ \t]/.test(line);
    // Blank lines inside loose lists or indented code are not block boundaries.
    if (state.blank && !item && !indented) finish(at);
    state.blank = false;
    if (item || /^(?: {4}|\t)/.test(line)) state.container = true;
    if (/^ {0,3}\[[^\]]+\]:/.test(line)) state.references = true;
    const match = /^ {0,3}(`{3,}|~{3,})(.*)$/.exec(line);
    if (!match || (match[1][0] === "`" && match[2].includes("`"))) continue;
    if (state.container && indented) continue;
    finish(at);
    const info = match[2].trim();
    state.fence = {
      marker: match[1], contentStart: end + 1,
      // Delegate indented fences and rich info strings to CommonMark.
      language: !indented && /^[\w.+#-]*$/.test(info) ? info || "code" : undefined,
    };
  }
  return state;
}

function closes(line: string, fence: Fence) {
  const marker = /^ {0,3}(`{3,}|~{3,})[ \t]*$/.exec(line)?.[1];
  return marker?.startsWith(fence.marker);
}

function codeBlock(body: string, start: number, fence: Fence, end: number, open: boolean): MarkdownBlock {
  const text = body.slice(fence.contentStart, end).replace(/\r\n?/g, "\n").replace(/\n$/, "");
  return { start, language: fence.language, text, open };
}

export function markdownBlocks(state: ScanState): MarkdownBlock[] {
  const { body, blocks, scanned, start, fence } = state;
  const last = body.slice(scanned);
  // Link/footnote definitions have document scope, including forward references.
  if (state.references || (!fence && /^ {0,3}\[[^\]]+\]:/.test(last))) return [{ start: 0, text: body }];
  if (fence?.language) {
    const closed = closes(last, fence);
    return [...blocks, codeBlock(body, start, fence, closed ? scanned : body.length, !closed)];
  }
  const text = body.slice(start);
  return text.trim() ? [...blocks, { start, text }] : blocks;
}
