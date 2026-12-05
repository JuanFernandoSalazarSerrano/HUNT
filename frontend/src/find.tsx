import { useCallback, useEffect, useRef, useState } from "react";

/** Ctrl+F: find any text on screen, in every pane, the tape excepted (it never stops moving), modals included.
 *  Matches are painted with the CSS Custom Highlight API, so React's DOM is never touched. Enter or ↓ goes to the
 *  next match, Shift+Enter or ↑ to the previous one, Escape closes. The text you selected (if any) is searched first. */

const HL = typeof CSS !== "undefined" && "highlights" in CSS && typeof (window as any).Highlight === "function";
const MAX = 3000;
const SKIP = ".findbar, .tape, [aria-hidden='true'], script, style, noscript, select, option, textarea, input";

function visible(el: Element, memo: Map<Element, boolean>): boolean {
  let v = memo.get(el);
  if (v === undefined) {
    const e = el as any;
    v = typeof e.checkVisibility === "function" ? e.checkVisibility({ visibilityProperty: true }) : el.getClientRects().length > 0;
    memo.set(el, !!v);
  }
  return !!v;
}

function search(needle: string, cased: boolean): Range[] {
  const root = document.getElementById("root") || document.body;
  const n = cased ? needle : needle.toLowerCase();
  const out: Range[] = [];
  const memo = new Map<Element, boolean>();
  const skip = new Map<Element, boolean>();
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode(t) {
      const p = t.parentElement;
      if (!p || !t.nodeValue || t.nodeValue.length < n.length) return NodeFilter.FILTER_REJECT;
      let s = skip.get(p);
      if (s === undefined) { s = !!p.closest(SKIP); skip.set(p, s); }
      return s || !visible(p, memo) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT;
    },
  });
  for (let t = walker.nextNode() as Text | null; t && out.length < MAX; t = walker.nextNode() as Text | null) {
    const hay = cased ? t.nodeValue! : t.nodeValue!.toLowerCase();
    for (let i = hay.indexOf(n); i >= 0 && out.length < MAX; i = hay.indexOf(n, i + n.length)) {
      const r = document.createRange();
      r.setStart(t, i);
      r.setEnd(t, i + n.length);
      out.push(r);
    }
  }
  return out;
}

/** What the person had selected: page text, or the selected part of an input. One line, at most 200 characters. */
function selectedText(): { text: string; range: Range | null } {
  const a = document.activeElement as HTMLInputElement | HTMLTextAreaElement | null;
  if (a && (a.tagName === "INPUT" || a.tagName === "TEXTAREA") && !a.closest(".findbar") && a.selectionStart != null && a.selectionEnd! > a.selectionStart) {
    return { text: a.value.slice(a.selectionStart, a.selectionEnd!), range: null };
  }
  const s = window.getSelection();
  return { text: s?.toString() || "", range: s && s.rangeCount && !s.isCollapsed ? s.getRangeAt(0) : null };
}

/** WebKit paints no highlight on text sitting directly in a button or in a flex/grid box (a checkbox label):
 *  those matches outline their box instead. */
const boxOf = new WeakMap<Element, Element | null>();
function box(r: Range): Element | null {
  const p = r.startContainer.parentElement;
  if (!p) return null;
  let b = boxOf.get(p);
  if (b === undefined) {
    b = p.closest("button") || (/flex|grid/.test(getComputedStyle(p).display) ? p : null);
    boxOf.set(p, b);
  }
  return b;
}
const marked = new Set<Element>();
function markBoxes(ranges: Range[], cur: number) {
  for (const b of marked) b.removeAttribute("data-find");
  marked.clear();
  for (const r of ranges) { const b = box(r); if (b) { b.setAttribute("data-find", "hit"); marked.add(b); } }
  const c = ranges[cur] && box(ranges[cur]);
  if (c) c.setAttribute("data-find", "cur");
}

function paint(ranges: Range[], cur: number) {
  markBoxes(ranges, cur);
  if (!HL) return;
  const H = (window as any).Highlight;
  const reg = (CSS as any).highlights;
  reg.set("hunt-find", new H(...ranges));
  if (ranges[cur]) reg.set("hunt-find-cur", new H(ranges[cur]));
  else reg.delete("hunt-find-cur");
}

function clear() {
  markBoxes([], 0);
  if (HL) { (CSS as any).highlights.delete("hunt-find"); (CSS as any).highlights.delete("hunt-find-cur"); }
}

function reveal(r: Range | undefined) {
  if (!r) return;
  const el = r.startContainer.parentElement;
  el?.scrollIntoView({ block: "center", inline: "nearest" });
  if (!HL) {                                       // no highlight support: show the match as the selection instead
    const s = window.getSelection();
    s?.removeAllRanges();
    s?.addRange(r);
  }
}

export default function FindBar() {
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState("");
  const [cased, setCased] = useState(false);
  const [n, setN] = useState(0);
  const [cur, setCur] = useState(0);
  const ranges = useRef<Range[]>([]);
  const curRef = useRef(0);
  const input = useRef<HTMLInputElement>(null);
  const anchor = useRef<Range | null>(null);       // start at the selection the bar opened with

  const go = useCallback((i: number, scroll = true) => {
    const all = ranges.current;
    if (!all.length) { curRef.current = 0; setCur(0); paint([], 0); return; }
    const k = ((i % all.length) + all.length) % all.length;
    curRef.current = k;
    setCur(k);
    paint(all, k);
    if (scroll) reveal(all[k]);
  }, []);

  /** Search again. keep=true (the screen changed under us): stay on the same match if it still exists. */
  const run = useCallback((needle: string, isCased: boolean, keep: boolean) => {
    const before = keep ? ranges.current[curRef.current] : undefined;
    const all = needle ? search(needle, isCased) : [];
    ranges.current = all;
    setN(all.length);
    if (!all.length) { go(0, false); return; }
    let i = 0;
    if (before) {
      const same = all.findIndex((r) => r.startContainer === before.startContainer && r.startOffset === before.startOffset);
      i = same >= 0 ? same : Math.min(curRef.current, all.length - 1);
    } else if (anchor.current) {
      const a = anchor.current;
      const at = all.findIndex((r) => r.compareBoundaryPoints(Range.START_TO_START, a) >= 0);
      i = at >= 0 ? at : 0;
    }
    go(i, !keep);
  }, [go]);

  // Ctrl+F (Cmd+F) opens it with the selection; Ctrl+G / Ctrl+Shift+G step through matches from anywhere
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      const mod = e.ctrlKey || e.metaKey;
      if (mod && !e.altKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        const sel = selectedText();
        const text = sel.text.split("\n").map((x) => x.trim()).find(Boolean)?.slice(0, 200) || "";
        anchor.current = sel.range;
        setOpen(true);
        if (text) setQ(text);
        requestAnimationFrame(() => { input.current?.focus(); input.current?.select(); });
        if (text) run(text, cased, false);
        return;
      }
      if (open && mod && !e.altKey && e.key.toLowerCase() === "g") {
        e.preventDefault();
        go(curRef.current + (e.shiftKey ? -1 : 1));
      }
    };
    window.addEventListener("keydown", k, true);
    return () => window.removeEventListener("keydown", k, true);
  }, [open, cased, run, go]);

  // typing searches as you go
  useEffect(() => {
    if (!open) return;
    const t = setTimeout(() => run(q, cased, false), 120);
    return () => clearTimeout(t);
  }, [q, cased, open, run]);

  // the screen keeps changing (streams, refetches, scrolling lists): search again, staying on the same match
  useEffect(() => {
    if (!open || !q) return;
    let t: ReturnType<typeof setTimeout> | undefined;
    const mo = new MutationObserver((muts) => {
      if (muts.every((m) => (m.target instanceof Element ? m.target : m.target.parentElement)?.closest(".findbar"))) return;
      clearTimeout(t);
      t = setTimeout(() => run(q, cased, true), 250);
    });
    mo.observe(document.getElementById("root") || document.body, { subtree: true, childList: true, characterData: true });
    return () => { mo.disconnect(); clearTimeout(t); };
  }, [open, q, cased, run]);

  const close = () => { setOpen(false); ranges.current = []; setN(0); anchor.current = null; clear(); };
  useEffect(() => () => clear(), []);

  if (!open) return null;
  return (
    <div className="findbar" role="search" aria-label="Find on screen">
      <span className="amber">FIND</span>
      <input ref={input} className="in" value={q} spellCheck={false} aria-label="Text to find" placeholder="Text on screen"
        onChange={(e) => { anchor.current = null; setQ(e.target.value); }}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            go(curRef.current + (e.key === "ArrowUp" || (e.key === "Enter" && e.shiftKey) ? -1 : 1));
          } else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); }
        }} />
      <span className="count" aria-live="polite">{!q ? "" : n ? `${cur + 1} of ${n >= MAX ? `${MAX}+` : n}` : "no match"}</span>
      <button className="btn sm" disabled={!n} onClick={() => go(curRef.current - 1)} title="Previous match (↑ or Shift+Enter)" aria-label="Previous match">↑</button>
      <button className="btn sm" disabled={!n} onClick={() => go(curRef.current + 1)} title="Next match (↓ or Enter)" aria-label="Next match">↓</button>
      <button className={"btn sm" + (cased ? " pri" : "")} onClick={() => setCased(!cased)} aria-pressed={cased} title="Match case">Aa</button>
      <button className="btn sm ghost" onClick={close} title="Close (Escape)" aria-label="Close find">✕</button>
      <span className="muted hint" title="Long tables draw only the rows you can see: use a table's own filter box to search all of it.">?</span>
    </div>
  );
}
