import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import { Err, NeedSession, useHunt, useT } from "../ui";

const STATUSES = ["todo", "next", "doing", "done", "dropped"];

// _k is a stable row id for React and the drag (never saved): the same file read twice gets the same ids,
// so a refresh doesn't remount the rows and steal focus from the field you're in
type Row = { asset: string; why: string; ideas: string; status: string; _k: number };
const keyed = (rs: any[]): Row[] => rs.map((r, i) => ({ ...r, _k: i }));

type Drag = { k: number; y: number; orig: Row[]; wasDirty: boolean; sc: HTMLElement | null; raf: number; wait: boolean; stop: (cancel: boolean) => void };

function scrollParent(el: HTMLElement | null): HTMLElement | null {
  for (let p = el?.parentElement; p; p = p.parentElement) {
    const o = getComputedStyle(p).overflowY;
    if ((o === "auto" || o === "scroll") && p.scrollHeight > p.clientHeight) return p;
  }
  return null;
}

export default function Hunt() {
  const { cur, flash, go, setAgentPreset } = useHunt();
  const qc = useQueryClient();
  const d = useT<any>(cur, "hunt", `/api/sessions/${cur}/hunt`);
  const [rows, setRows] = useState<Row[]>([]);
  const [dirty, setDirty] = useState(false);
  const [dragK, setDragK] = useState<number | null>(null);
  const tb = useRef<HTMLTableSectionElement>(null);
  const grips = useRef(new Map<number, HTMLButtonElement>());
  const drag = useRef<Drag | null>(null);
  const refocus = useRef<number | null>(null);
  useEffect(() => { if (d.data && !dirty) setRows(keyed(d.data.rows)); }, [d.data, dirty]);
  // a move has rendered: the drag may measure the rows again, and a keyboard move keeps focus on its rank
  useLayoutEffect(() => {
    if (drag.current) drag.current.wait = false;
    if (refocus.current != null) { grips.current.get(refocus.current)?.focus(); refocus.current = null; }
  }, [rows]);
  useEffect(() => () => drag.current?.stop(false), []);
  if (!cur) return <NeedSession />;

  const upd = (i: number, k: string, v: string) => { const r = [...rows]; r[i] = { ...r[i], [k]: v }; setRows(r); setDirty(true); };
  const place = (k: number, to: number) => {
    setRows((rs) => {
      const from = rs.findIndex((r) => r._k === k);
      if (from < 0 || to < 0 || to >= rs.length || to === from) return rs;
      const r = [...rs]; const [x] = r.splice(from, 1); r.splice(to, 0, x); return r;
    });
    setDirty(true);
  };

  // the dragged row follows the pointer: it swaps with a neighbour once the pointer passes that row's middle
  const track = () => {
    const s = drag.current, body = tb.current;
    if (!s || !body || s.wait) return;
    const trs = Array.from(body.rows);
    const from = trs.findIndex((tr) => tr.dataset.k === String(s.k));
    if (from < 0) return;
    const mid = (j: number) => { const b = trs[j].getBoundingClientRect(); return b.top + b.height / 2; };
    let to = from;
    while (to > 0 && s.y < mid(to - 1)) to--;
    while (to < trs.length - 1 && s.y > mid(to + 1)) to++;
    if (to !== from) { s.wait = true; place(s.k, to); }
  };
  const frame = () => {
    const s = drag.current;
    if (!s) return;
    if (s.sc) {  // near the top or bottom edge of a long list, scroll it
      const b = s.sc.getBoundingClientRect(), E = 40;
      if (s.y < b.top + E) s.sc.scrollTop -= Math.ceil((b.top + E - s.y) / 4);
      else if (s.y > b.bottom - E) s.sc.scrollTop += Math.ceil((s.y - b.bottom + E) / 4);
    }
    track();
    s.raf = requestAnimationFrame(frame);
  };
  const start = (e: React.PointerEvent<HTMLButtonElement>, k: number) => {
    if (e.button !== 0 || rows.length < 2) return;
    e.preventDefault();
    e.currentTarget.focus();
    const mv = (ev: PointerEvent) => { s.y = ev.clientY; };
    const up = () => s.stop(false);
    const key = (ev: KeyboardEvent) => { if (ev.key === "Escape") { ev.preventDefault(); ev.stopPropagation(); s.stop(true); } };
    const s: Drag = {
      k, y: e.clientY, orig: rows, wasDirty: dirty, sc: scrollParent(e.currentTarget), raf: 0, wait: false,
      stop: (cancel) => {
        if (drag.current !== s) return;
        cancelAnimationFrame(s.raf);
        drag.current = null;
        setDragK(null);
        document.body.classList.remove("dragging");
        window.removeEventListener("pointermove", mv);
        window.removeEventListener("pointerup", up);
        window.removeEventListener("pointercancel", up);
        window.removeEventListener("blur", up);
        window.removeEventListener("keydown", key, true);
        if (cancel) { setRows(s.orig); setDirty(s.wasDirty); }
        requestAnimationFrame(() => grips.current.get(k)?.focus());
      },
    };
    drag.current = s;
    setDragK(k);
    document.body.classList.add("dragging");
    window.addEventListener("pointermove", mv);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    window.addEventListener("blur", up);
    window.addEventListener("keydown", key, true);
    s.raf = requestAnimationFrame(frame);
  };
  const keyMove = (e: React.KeyboardEvent, i: number, k: number) => {
    const to = e.key === "ArrowUp" ? i - 1 : e.key === "ArrowDown" ? i + 1 : e.key === "Home" ? 0 : e.key === "End" ? rows.length - 1 : null;
    if (to === null || drag.current) return;
    e.preventDefault(); e.stopPropagation();
    if (to < 0 || to >= rows.length || to === i) return;
    refocus.current = k;
    place(k, to);
  };

  const saveIt = async () => {
    try {
      await api(`/api/sessions/${cur}/hunt`, { method: "PUT", body: { rows: rows.map(({ _k, ...r }) => r) } });
      setDirty(false); flash("Hunt list saved to notes/attack-surface.md."); qc.invalidateQueries({ queryKey: ["t", cur, "hunt"] });
    } catch (e: any) { flash(e.message, true); }
  };
  const nextKey = () => rows.reduce((m, r) => Math.max(m, r._k), -1) + 1;
  return (
    <div className="col">
      <div className="row">
        <span className="prose">Where to spend time, best first. Drag a row by its rank to move it. The mapper proposes the order and you have the final say: hunters only run after you review it.</span>
        <span className="sp" />
        <button className="btn" onClick={() => { setRows([...rows, { asset: "", why: "", ideas: "", status: "todo", _k: nextKey() }]); setDirty(true); }}>Add row</button>
        <button className="btn pri" disabled={!dirty} onClick={saveIt}>{dirty ? "Save changes" : "Saved"}</button>
        {dirty && <button className="btn" onClick={() => { setDirty(false); setRows(keyed(d.data?.rows || [])); }}>Discard changes</button>}
      </div>
      <Err e={d.error} />
      <table className="t">
        <thead><tr><th className="n">Rank</th><th>Asset or feature</th><th>Why it's interesting</th><th>Ideas to test</th><th>Status</th><th></th></tr></thead>
        <tbody ref={tb}>
          {rows.map((r, i) => (
            <tr key={r._k} data-k={r._k} className={dragK === r._k ? "drag" : undefined}>
              <td className="n">
                <button className="grip" ref={(el) => { if (el) grips.current.set(r._k, el); else grips.current.delete(r._k); }}
                  aria-label={`Rank ${i + 1}. Drag to move it, or press the up and down arrow keys`}
                  title={rows.length > 1 ? "Drag to change the rank (or click it and press ↑ ↓, Home, End). Esc cancels a drag" : undefined}
                  onPointerDown={(e) => start(e, r._k)} onKeyDown={(e) => keyMove(e, i, r._k)}>
                  <i aria-hidden="true" />{i + 1}
                </button>
              </td>
              <td><input className="in" style={{ width: "100%" }} value={r.asset} onChange={(e) => upd(i, "asset", e.target.value)} /></td>
              <td><input className="in" style={{ width: "100%" }} value={r.why} onChange={(e) => upd(i, "why", e.target.value)} /></td>
              <td><input className="in" style={{ width: "100%" }} value={r.ideas} onChange={(e) => upd(i, "ideas", e.target.value)} /></td>
              <td><select className="in" value={STATUSES.includes(r.status) ? r.status : "todo"} onChange={(e) => upd(i, "status", e.target.value)}>{STATUSES.map((s) => <option key={s}>{s}</option>)}</select></td>
              <td style={{ whiteSpace: "nowrap" }}>
                <button className="btn sm" title="Open the hunter agent on this item" disabled={dirty} onClick={() => { setAgentPreset({ agent: "hunter", asset: r.asset }); go("AGNT"); }}>Hunt</button>
                <button className="btn sm danger" aria-label="Remove row" onClick={() => { setRows(rows.filter((_, k) => k !== i)); setDirty(true); }}>✕</button>
              </td>
            </tr>
          ))}
          {!rows.length && <tr><td colSpan={6} className="muted">The hunt list is empty. Add hosts from SURF, add rows here, or open the mapper agent to propose a ranking.</td></tr>}
        </tbody>
      </table>
    </div>
  );
}
