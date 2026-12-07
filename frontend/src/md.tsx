import { Fragment, useMemo, useSyncExternalStore, type ReactNode } from "react";
import { openExternal } from "./api";

/* Markdown for HUNT's screens, built as React elements. On purpose, no library and no HTML:
   - nothing in a file ever becomes markup, so a payload copied from a target into a candidate stays text;
   - images are never loaded (that would make the window fetch from a target, outside req and scope-check);
   - a link shows where it goes when its text says something else, and only http(s) links open (in your browser);
   - HTML comments stay visible (dimmed), so a request you approve can't hide a line from you. */

export type MdCtx = {
  /** [§id] links to the manual. */
  open?: (id: string) => void;
  /** A workspace path in the text (backticked, or a relative link) opens in the file viewer. */
  file?: (path: string) => void;
  /** The workspace path of the file shown: relative links and session paths (recon/…, findings/…) resolve from it. */
  base?: string;
};

/** A workspace path the screens can open: a session file (50-targets/<t>/…) or a HITL request (00-hitl/<box>/<file>.md).
 *  A trailing ":12" or ":12-30" (a line number) is dropped. */
export function openablePath(code: string): string | null {
  const p = code.trim().replace(/:\d+(-\d+)?$/, "");
  if (/^50-targets\/[A-Za-z0-9][A-Za-z0-9._-]*\/[^\s`*?]+[^/\s`*?]$/.test(p) && !p.includes("..")) return p;
  if (/^00-hitl\/(pending|approved|rejected)\/[^/\s`]+\.md$/.test(p)) return p;
  return null;
}

const SESSION_PATH = /^(recon|scans|findings|evidence|reports|notes|logs|wordlists|scope)\/|^(SUMMARY|program|HELM)\.md$/;

function join(dir: string, rel: string): string | null {
  const parts = dir ? dir.split("/") : [];
  for (const x of rel.split("/")) {
    if (x === "." || x === "") continue;
    if (x === "..") { if (!parts.length) return null; parts.pop(); } else parts.push(x);
  }
  return parts.join("/");
}

/** The workspace path a piece of text points to, if HUNT can open it. */
function resolvePath(raw: string, ctx: MdCtx): string | null {
  const s = raw.trim().replace(/:\d+(-\d+)?$/, "").replace(/^\.\//, "");
  if (!s || /^[a-z][a-z0-9+.-]*:/i.test(s) || s.startsWith("/")) return null;
  const direct = openablePath(s);
  if (direct) return direct;
  const base = ctx.base || "";
  const sess = /^50-targets\/[^/]+/.exec(base);
  if (sess && SESSION_PATH.test(s)) return openablePath(`${sess[0]}/${s}`);
  if (base && (raw.trim().startsWith("./") || s.startsWith("../") || /\.md$/i.test(s))) {
    const p = join(base.split("/").slice(0, -1).join("/"), s);
    return p ? openablePath(p) : null;
  }
  return null;
}

/* ---------- blocks ---------- */

type Align = "left" | "right" | "center" | undefined;
type Item = { task: boolean | null; blocks: Block[] };
type Block =
  | { k: "h"; n: number; text: string }
  | { k: "p"; text: string }
  | { k: "code"; lang: string; text: string }
  | { k: "hr" }
  | { k: "quote"; blocks: Block[] }
  | { k: "list"; ordered: boolean; start: number; tight: boolean; items: Item[] }
  | { k: "table"; head: string[]; align: Align[]; rows: string[][] }
  | { k: "comment"; text: string }
  | { k: "front"; rows: [string, string][] };

const FENCE = /^( {0,3})(`{3,}|~{3,})[ \t]*([^`\s]*)[^`]*$/;
const ATX = /^ {0,3}(#{1,6})(?:[ \t]+|$)(.*?)(?:[ \t]+#+)?[ \t]*$/;
const HR = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE = /^ {0,3}>/;
const ITEM = /^( {0,3})([-*+]|\d{1,9}[.)])([ \t]+|$)/;
const ITEM_WITH_TEXT = /^ {0,3}([-*+]|\d{1,9}[.)])[ \t]+\S/;
const COMMENT = /^ {0,3}<!--/;

const indentOf = (l: string) => l.length - l.trimStart().length;

/** A table row's cells. A | inside `code` or escaped as \| stays in the cell. */
function splitRow(line: string): string[] {
  let t = line.trim();
  if (t.startsWith("|")) t = t.slice(1);
  if (t.endsWith("|") && !t.endsWith("\\|")) t = t.slice(0, -1);
  const cells: string[] = [];
  let cur = "";
  for (let i = 0; i < t.length; i++) {
    const c = t[i];
    if (c === "\\" && t[i + 1] === "|") { cur += "|"; i++; continue; }
    if (c === "`") {
      let n = 1;
      while (t[i + n] === "`") n++;
      const close = findRun(t, i + n, n);
      const end = close < 0 ? i + n : close + n;
      cur += t.slice(i, end);
      i = end - 1;
      continue;
    }
    if (c === "|") { cells.push(cur.trim()); cur = ""; continue; }
    cur += c;
  }
  cells.push(cur.trim());
  return cells;
}

function delimRow(line: string): Align[] | null {
  if (!line.includes("|") || !line.includes("-")) return null;
  const cells = splitRow(line);
  if (!cells.every((c) => /^:?-+:?$/.test(c))) return null;
  return cells.map((c) => (c.startsWith(":") && c.endsWith(":") ? "center" : c.endsWith(":") ? "right" : c.startsWith(":") ? "left" : undefined));
}

function tableStart(lines: string[], i: number): Align[] | null {
  if (!lines[i]?.includes("|") || i + 1 >= lines.length) return null;
  const al = delimRow(lines[i + 1]);
  return al && al.length === splitRow(lines[i]).length ? al : null;
}

/** Does this line end a paragraph (it starts another block)? */
function startsBlock(lines: string[], i: number): boolean {
  const l = lines[i];
  return FENCE.test(l) || ATX.test(l) || HR.test(l) || QUOTE.test(l) || COMMENT.test(l) || ITEM_WITH_TEXT.test(l) || !!tableStart(lines, i);
}

/** YAML front matter (the finding and HITL templates start with it): key: value rows. */
function frontMatter(lines: string[]): [Block | null, number] {
  if (lines[0]?.trim() !== "---") return [null, 0];
  let end = -1;
  for (let j = 1; j < Math.min(lines.length, 100); j++) if (/^(---|\.\.\.)\s*$/.test(lines[j])) { end = j; break; }
  if (end < 2) return [null, 0];
  const body = lines.slice(1, end);
  const KEY = /^([A-Za-z0-9_.-]+)[ \t]*:(.*)$/;
  if (!body.some((l) => KEY.test(l)) || body.some((l) => l.trim() && !KEY.test(l) && !/^[ \t]/.test(l) && !/^\s*[#-]/.test(l))) return [null, 0];
  const rows: [string, string][] = [];
  for (const l of body) {
    if (!l.trim()) continue;
    const m = KEY.exec(l);
    if (m) rows.push([m[1], m[2].trim()]);
    else if (rows.length && /^[ \t]/.test(l)) rows[rows.length - 1][1] += "\n" + l.trim();
    else rows.push(["", l.trim()]);
  }
  return [{ k: "front", rows }, end + 1];
}

/** Items continue a list only with the same marker: the same bullet, or the same . or ) after the number. */
const kind = (marker: string) => (/\d/.test(marker) ? marker.slice(-1) : marker);

function parseList(lines: string[], i: number): [Block, number] {
  const first = kind(ITEM.exec(lines[i])![2]);
  const ordered = /\d/.test(ITEM.exec(lines[i])![2]);
  const start = ordered ? parseInt(ITEM.exec(lines[i])![2], 10) : 1;
  const items: Item[] = [];
  let tight = true;
  while (i < lines.length) {
    const m = ITEM.exec(lines[i]);
    if (!m || kind(m[2]) !== first) break;
    const l = lines[i];
    const markerEnd = m[1].length + m[2].length;
    const rest = l.slice(markerEnd);
    let pad = m[3].length;
    if (!rest.trim() || pad > 4) pad = 1;
    const col = markerEnd + pad;
    const body: string[] = [rest.trim() ? l.slice(col) : ""];
    i++;
    let blank = false;
    while (i < lines.length) {
      const c = lines[i];
      if (!c.trim()) { body.push(""); blank = true; i++; continue; }
      if (indentOf(c) >= col) { body.push(c.slice(col)); blank = false; i++; continue; }
      if (blank || ITEM.test(c) || startsBlock(lines, i)) break;
      body.push(c.trimStart());
      i++;
    }
    let trailing = 0;
    while (body.length > 1 && !body[body.length - 1].trim()) { body.pop(); trailing++; }
    if (body.slice(1).some((x) => !x.trim())) tight = false;
    const task = /^\[([ xX])\](?:[ \t]+|$)/.exec(body[0]);
    if (task) body[0] = body[0].slice(task[0].length);
    items.push({ task: task ? task[1] !== " " : null, blocks: parse(body) });
    if (trailing) {
      const n = i < lines.length ? ITEM.exec(lines[i]) : null;
      if (n && kind(n[2]) === first) tight = false;
      else break;
    }
  }
  return [{ k: "list", ordered, start, tight, items }, i];
}

function parse(lines: string[], top = false): Block[] {
  const out: Block[] = [];
  let i = 0;
  if (top) {
    const [fm, next] = frontMatter(lines);
    if (fm) { out.push(fm); i = next; }
  }
  while (i < lines.length) {
    const l = lines[i];
    if (!l.trim()) { i++; continue; }
    let m: RegExpExecArray | null;
    if ((m = FENCE.exec(l))) {
      const ind = m[1].length, fence = m[2];
      const close = new RegExp(`^ {0,3}${fence[0] === "`" ? "`" : "~"}{${fence.length},}[ \\t]*$`);
      const buf: string[] = [];
      i++;
      while (i < lines.length && !close.test(lines[i])) {
        buf.push(lines[i].slice(Math.min(ind, indentOf(lines[i]))));
        i++;
      }
      i++;
      out.push({ k: "code", lang: m[3], text: buf.join("\n") });
      continue;
    }
    if ((m = ATX.exec(l))) { out.push({ k: "h", n: m[1].length, text: m[2].trim() }); i++; continue; }
    if (HR.test(l)) { out.push({ k: "hr" }); i++; continue; }
    if (COMMENT.test(l)) {
      const buf: string[] = [];
      while (i < lines.length) { buf.push(lines[i]); i++; if (buf[buf.length - 1].includes("-->")) break; }
      out.push({ k: "comment", text: buf.join("\n").trim() });
      continue;
    }
    if (QUOTE.test(l)) {
      const buf: string[] = [];
      while (i < lines.length) {
        const c = lines[i];
        if (QUOTE.test(c)) buf.push(c.replace(/^ {0,3}> ?/, ""));
        else if (c.trim() && buf[buf.length - 1]?.trim() && !startsBlock(lines, i)) buf.push(c);
        else break;
        i++;
      }
      out.push({ k: "quote", blocks: parse(buf) });
      continue;
    }
    if (ITEM.test(l)) { const [b, next] = parseList(lines, i); out.push(b); i = next; continue; }
    if (indentOf(l) >= 4) {
      const buf: string[] = [];
      while (i < lines.length && (!lines[i].trim() || indentOf(lines[i]) >= 4)) { buf.push(lines[i].slice(Math.min(4, indentOf(lines[i])))); i++; }
      while (buf.length && !buf[buf.length - 1].trim()) buf.pop();
      out.push({ k: "code", lang: "", text: buf.join("\n") });
      continue;
    }
    const al = tableStart(lines, i);
    if (al) {
      const head = splitRow(l);
      const rows: string[][] = [];
      i += 2;
      while (i < lines.length && lines[i].trim() && lines[i].includes("|") && !FENCE.test(lines[i]) && !QUOTE.test(lines[i])) {
        const r = splitRow(lines[i]);
        rows.push(head.map((_, j) => r[j] ?? ""));
        i++;
      }
      out.push({ k: "table", head, align: al, rows });
      continue;
    }
    const buf = [l.trimStart()];
    i++;
    let heading = 0;
    while (i < lines.length && lines[i].trim()) {
      if (/^ {0,3}=+[ \t]*$/.test(lines[i])) { heading = 1; i++; break; }
      if (/^ {0,3}-+[ \t]*$/.test(lines[i])) { heading = 2; i++; break; }
      if (startsBlock(lines, i)) break;
      buf.push(lines[i].trimStart());
      i++;
    }
    out.push(heading ? { k: "h", n: heading, text: buf.join(" ").trim() } : { k: "p", text: buf.join("\n").trimEnd() });
  }
  return out;
}

/* ---------- inline ---------- */

/** Index of the next run of exactly n backticks at or after `from`, or -1. */
function findRun(s: string, from: number, n: number): number {
  let j = s.indexOf("`", from);
  while (j >= 0) {
    let r = 1;
    while (s[j + r] === "`") r++;
    if (r === n) return j;
    j = s.indexOf("`", j + r);
  }
  return -1;
}

const PUNCT = /[!-/:-@[-`{-~]/;
const ENT: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " " };

function decode(s: string): string {
  if (!s.includes("&")) return s;
  return s.replace(/&(#\d{1,7}|#x[0-9a-f]{1,6}|[a-z]{2,5});/gi, (m, e: string) => {
    if (e[0] !== "#") return ENT[e.toLowerCase()] ?? m;
    const n = e[1] === "x" || e[1] === "X" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
    return n > 0 && n <= 0x10ffff && !(n >= 0xd800 && n <= 0xdfff) ? String.fromCodePoint(n) : m;
  });
}

/** Where emphasis opened at `from` with `d` delimiter characters closes (the start of the closing delimiter), or -1. */
function findClose(s: string, from: number, c: string, d: number): number {
  for (let j = from; j < s.length; j++) {
    const ch = s[j];
    if (ch === "\\") { j++; continue; }
    if (ch === "`") {
      let n = 1;
      while (s[j + n] === "`") n++;
      const close = findRun(s, j + n, n);
      j = (close < 0 ? j + n : close + n) - 1;
      continue;
    }
    if (ch !== c) continue;
    let r = 1;
    while (s[j + r] === c) r++;
    const ok = j > from && !/\s/.test(s[j - 1]) && (d === 2 ? r >= 2 : r === 1 || r >= 3) &&
               (c !== "_" || !/[\p{L}\p{N}]/u.test(s[j + r] || " "));
    if (ok) return j + r - d;
    j += r - 1;
  }
  return -1;
}

function emphasis(s: string, i: number, ctx: MdCtx): [ReactNode, number] | null {
  const c = s[i];
  let n = 1;
  while (s[i + n] === c) n++;
  const d = c === "~" ? 2 : n >= 2 ? 2 : 1;
  if (c === "~" && n !== 2) return null;
  const after = s[i + d] || " ";
  if (/\s/.test(after)) return null;
  if (c === "_" && i > 0 && /[\p{L}\p{N}]/u.test(s[i - 1])) return null;
  const close = findClose(s, i + d, c, d);
  if (close < 0) return null;
  const inner = inline(s.slice(i + d, close), ctx);
  const node = c === "~" ? <del>{inner}</del> : d === 2 ? <strong>{inner}</strong> : <em>{inner}</em>;
  return [node, close + d];
}

type Link = { label: string; url: string; end: number };

/** [label](url "title") starting at s[i] === "[". */
function parseLink(s: string, i: number): Link | null {
  let depth = 0, j = i;
  for (; j < s.length; j++) {
    const c = s[j];
    if (c === "\\") { j++; continue; }
    if (c === "`") {
      let n = 1;
      while (s[j + n] === "`") n++;
      const close = findRun(s, j + n, n);
      j = (close < 0 ? j + n : close + n) - 1;
      continue;
    }
    if (c === "[") depth++;
    else if (c === "]" && --depth === 0) break;
  }
  if (j >= s.length || s[j + 1] !== "(") return null;
  let k = j + 2;
  while (s[k] === " ") k++;
  let url: string;
  if (s[k] === "<") {
    const e = s.indexOf(">", k);
    if (e < 0) return null;
    url = s.slice(k + 1, e);
    k = e + 1;
  } else {
    const st = k;
    let p = 0;
    for (; k < s.length; k++) {
      const c = s[k];
      if (c === "\\") { k++; continue; }
      if (c === "(") p++;
      else if (c === ")") { if (p === 0) break; p--; }
      else if (/\s/.test(c)) break;
    }
    url = s.slice(st, k);
  }
  while (s[k] === " ") k++;
  if (s[k] === '"' || s[k] === "'") {
    const e = s.indexOf(s[k], k + 1);
    if (e < 0) return null;
    k = e + 1;
    while (s[k] === " ") k++;
  }
  if (s[k] !== ")") return null;
  return { label: s.slice(i + 1, j), url: url.replace(/\\([!-/:-@[-`{-~])/g, "$1").trim(), end: k + 1 };
}

function fileLink(path: string, label: ReactNode, ctx: MdCtx): ReactNode {
  return <a href="#" className="md-file" title={`Open ${path}`} onClick={(e) => { e.preventDefault(); ctx.file!(path); }}>{label}</a>;
}

function linkNode(url: string, label: ReactNode, ctx: MdCtx, showUrl: boolean): ReactNode {
  if (/^https?:\/\//i.test(url)) {
    return <>
      <a href="#" className="md-link" title={`Opens in your browser: ${url}`}
         onClick={(e) => { e.preventDefault(); openExternal(url).catch(() => undefined); }}>{label}</a>
      {showUrl && <span className="md-url"> ({url})</span>}
    </>;
  }
  if (url.startsWith("#")) return <>{label}</>;
  const path = ctx.file ? resolvePath(url, ctx) : null;
  if (path) return fileLink(path, label, ctx);
  return <>{label}{url && <span className="md-url"> ({url})</span>}</>;
}

function codeNode(code: string, ctx: MdCtx): ReactNode {
  const path = ctx.file ? resolvePath(code, ctx) : null;
  return path ? fileLink(path, <code>{code}</code>, ctx) : <code>{code}</code>;
}

function inline(s: string, ctx: MdCtx): ReactNode[] {
  const out: ReactNode[] = [];
  let text = "";
  const push = (n: ReactNode) => { if (text) { out.push(decode(text)); text = ""; } out.push(n); };
  let i = 0;
  while (i < s.length) {
    const c = s[i];
    if (c === "\\" && s[i + 1] === "\n") { push(<br />); i += 2; continue; }
    if (c === "\\" && i + 1 < s.length && PUNCT.test(s[i + 1])) { text += s[i + 1]; i += 2; continue; }
    if (c === "\n") {
      const hard = / {2,}$/.test(text);
      text = text.replace(/ +$/, "");
      if (hard) push(<br />); else text += " ";
      i++;
      continue;
    }
    if (c === "`") {
      let n = 1;
      while (s[i + n] === "`") n++;
      const close = findRun(s, i + n, n);
      if (close < 0) { text += s.slice(i, i + n); i += n; continue; }
      let code = s.slice(i + n, close).replace(/\n/g, " ");
      if (code.length > 2 && code.startsWith(" ") && code.endsWith(" ") && code.trim()) code = code.slice(1, -1);
      push(codeNode(code, ctx));
      i = close + n;
      continue;
    }
    if (c === "<") {
      const rest = s.slice(i, i + 4000);
      const cm = /^<!--[\s\S]*?-->/.exec(rest);
      if (cm) { push(<span className="md-comment">{cm[0]}</span>); i += cm[0].length; continue; }
      const br = /^<br\s*\/?>/i.exec(rest);
      if (br) { push(<br />); i += br[0].length; continue; }
      const al = /^<((?:https?:\/\/)[^\s<>]+)>/i.exec(rest);
      if (al) { push(linkNode(al[1], al[1], ctx, false)); i += al[0].length; continue; }
      text += c;
      i++;
      continue;
    }
    if (c === "!" && s[i + 1] === "[") {
      const L = parseLink(s, i + 1);
      if (L) {
        push(<span className="md-img" title="Images are never loaded: HUNT doesn't fetch from targets.">[image: {decode(L.label) || "no description"}]<span className="md-url"> ({L.url})</span></span>);
        i = L.end;
        continue;
      }
    }
    if (c === "[") {
      const cite = /^\[§([A-Za-z0-9-]+)\]/.exec(s.slice(i, i + 80));
      if (cite && ctx.open) {
        const id = cite[1];
        push(<a href="#" className="qa-cite" title="Open this section of the manual" onClick={(e) => { e.preventDefault(); ctx.open!(id); }}>§{id}</a>);
        i += cite[0].length;
        continue;
      }
      const L = parseLink(s, i);
      if (L) { push(linkNode(L.url, inline(L.label, ctx), ctx, L.label.trim() !== L.url)); i = L.end; continue; }
    }
    if (c === "*" || c === "_" || c === "~") {
      const em = emphasis(s, i, ctx);
      if (em) { push(em[0]); i = em[1]; continue; }
      let n = 1;
      while (s[i + n] === c) n++;
      text += s.slice(i, i + n);
      i += n;
      continue;
    }
    text += c;
    i++;
  }
  if (text) out.push(decode(text));
  return out.map((n, k) => <Fragment key={k}>{n}</Fragment>);
}

/** One line of Markdown, such as a title taken from a file's heading: `code`, **bold**, links as text. */
export function MdInline({ text }: { text: string }) {
  return <>{inline(text, {})}</>;
}

/* ---------- render ---------- */

function render(bs: Block[], ctx: MdCtx, tight = false): ReactNode[] {
  return bs.map((b, k) => {
    switch (b.k) {
      case "h": {
        const H = `h${b.n}` as "h1";
        return <H key={k} className="md-h">{inline(b.text, ctx)}</H>;
      }
      case "p":
        return tight ? <Fragment key={k}>{inline(b.text, ctx)}</Fragment> : <p key={k}>{inline(b.text, ctx)}</p>;
      case "code":
        return <pre key={k} className="md-pre">{b.lang && <span className="md-lang">{b.lang}</span>}<code>{b.text}</code></pre>;
      case "hr":
        return <hr key={k} />;
      case "quote":
        return <blockquote key={k}>{render(b.blocks, ctx)}</blockquote>;
      case "list": {
        const items = b.items.map((it, j) => (
          <li key={j} className={it.task === null ? undefined : "md-task"}>
            {it.task !== null && <span className={"md-check" + (it.task ? " on" : "")} aria-label={it.task ? "done" : "not done"}>{it.task ? "☑" : "☐"} </span>}
            {render(it.blocks, ctx, b.tight)}
          </li>));
        return b.ordered ? <ol key={k} start={b.start !== 1 ? b.start : undefined}>{items}</ol> : <ul key={k}>{items}</ul>;
      }
      case "table":
        return (
          <div key={k} className="md-tablewrap">
            <table className="md-table">
              <thead><tr>{b.head.map((h, j) => <th key={j} style={{ textAlign: b.align[j] }}>{inline(h, ctx)}</th>)}</tr></thead>
              <tbody>{b.rows.map((r, j) => <tr key={j}>{r.map((x, n) => <td key={n} style={{ textAlign: b.align[n] }}>{inline(x, ctx)}</td>)}</tr>)}</tbody>
            </table>
          </div>);
      case "comment":
        return <div key={k} className="md-comment">{b.text}</div>;
      case "front":
        return (
          <table key={k} className="md-front">
            <tbody>{b.rows.map(([key, v], j) => <tr key={j}><th>{key}</th><td>{v}</td></tr>)}</tbody>
          </table>);
    }
  });
}

function lines(text: string): string[] {
  return text.replace(/\r\n?/g, "\n").split("\n").map((l) => l.replace(/^\t+/, (t) => "    ".repeat(t.length)));
}

/** A Markdown text, formatted. */
export function Markdown({ text, className, ...ctx }: MdCtx & { text: string; className?: string }) {
  const blocks = useMemo(() => parse(lines(text), true), [text]);
  return <div className={"md" + (className ? " " + className : "")}>{render(blocks, ctx)}</div>;
}

/* "Raw" is one choice for every view, remembered across restarts. */
let rawPref = (() => { try { return localStorage.getItem("md-raw") === "1"; } catch { return false; } })();
const subs = new Set<() => void>();
function useRaw(): [boolean, (v: boolean) => void] {
  const raw = useSyncExternalStore((cb) => { subs.add(cb); return () => { subs.delete(cb); }; }, () => rawPref);
  return [raw, (v) => {
    rawPref = v;
    try { localStorage.setItem("md-raw", v ? "1" : "0"); } catch { /* private mode: this window only */ }
    subs.forEach((f) => f());
  }];
}

/** A Markdown file as HUNT shows it: formatted, with a Raw switch to see it exactly as written. */
export function MdView({ text, className, ...ctx }: MdCtx & { text: string; className?: string }) {
  const [raw, setRaw] = useRaw();
  return (
    <div className={"md-view" + (className ? " " + className : "")}>
      <button className="btn sm ghost md-rawbtn" onClick={() => setRaw(!raw)}
              title={raw ? "Show it formatted" : "Show the file exactly as written, character for character"}>{raw ? "Formatted" : "Raw"}</button>
      {raw ? <pre className="md-raw">{text}</pre> : <Markdown text={text} {...ctx} />}
    </div>
  );
}
