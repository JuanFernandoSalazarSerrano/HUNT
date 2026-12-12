import { Component, createContext, useContext, useEffect, useMemo, useRef, useState, type ErrorInfo, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { api, sse } from "./api";
import { MdView } from "./md";

export const SCREENS: { code: string; key?: string; title: string; needsSession?: boolean; tail?: boolean }[] = [
  { code: "HOME", key: "F1", title: "Sessions and next moves" },
  { code: "SCOP", key: "F2", title: "Scope and program rules", needsSession: true },
  { code: "RECN", key: "F3", title: "Recon pipelines", needsSession: true },
  { code: "SURF", key: "F4", title: "Attack surface", needsSession: true },
  { code: "URLS", key: "F5", title: "URLs, JS endpoints and parameters", needsSession: true },
  { code: "HUNT", key: "F6", title: "Hunt list, ranked by you", needsSession: true },
  { code: "HITL", key: "F7", title: "Approvals waiting on you" },
  { code: "HELM", key: "F12", title: "Steering every agent reads first" },
  { code: "PRXY", title: "Helper proxies and the OOB listener" },
  { code: "ASK", title: "Questions about HUNT or anything (Claude answers use tokens)" },
  { code: "FIND", key: "F8", title: "Findings, from candidate to report", needsSession: true },
  { code: "AGNT", key: "F9", title: "Claude agents (uses tokens)", needsSession: true },
  { code: "REQ", key: "F10", title: "Send one request through req", needsSession: true },
  { code: "PAINT", key: "F11", title: "Sketch board", tail: true },
  { code: "LOGS", title: "Command log and anti-bot blocks", needsSession: true },
  { code: "JRNL", title: "Journal and sittings", needsSession: true },
  { code: "NEW", title: "Start a session" },
];

export type Ask = { title: string; body?: ReactNode; fields?: { name: string; label: string; textarea?: boolean; required?: boolean; value?: string }[];
                    ok?: string; danger?: boolean };

export type HuntCtx = {
  cur: string | null;
  setCur: (t: string | null) => void;
  go: (code: string, opts?: { session?: string; newPane?: boolean }) => void;
  flash: (msg: string, err?: boolean) => void;
  ask: (a: Ask) => Promise<Record<string, string> | null>;
  reqUrl: string;
  setReqUrl: (u: string) => void;
  agentPreset: any;
  setAgentPreset: (p: any) => void;
  intel: (q: string) => void;
  /** Open SCOP on the thing an alert is about: a program.md field, a scope file, or the scope tester. */
  fix: (f: ScopFix) => void;
  scopFix: ScopFix | null;
  clearFix: () => void;
};
/** field: a program.md field key (programmd.py keys); tab: "in" / "out" / "program" / "raw"; probe: hosts for the tester. */
export type ScopFix = { field?: string; tab?: string; probe?: string; ignored?: boolean; n?: number };   // ignored: open the "ignored for now" list

/** The SCOP fix for an alert's text (HOME suggestions, pipeline refusals, the wizard's read-back), or null. */
export function fixFor(text: string): ScopFix | null {
  const t = text.toLowerCase();
  if (/no host in .*in-scope\.txt|in-scope\.txt (lists no host|is empty)|in-scope line/.test(t)) return { tab: "in" };
  if (/out-of-scope\.txt/.test(t)) return { tab: "out" };
  if (/program url/.test(t)) return { field: "program_url" };
  if (/\bstatus\b/.test(t)) return { field: "status" };
  if (/max tier/.test(t)) return { field: "max_tier" };
  if (/headers parsed/.test(t)) return { field: "headers" };
  if (/rate parsed|rate limit/.test(t)) return { field: "rate_limit" };
  if (/program\.md/.test(t)) return { tab: "form" };
  return null;
}

/** "Fix in SCOP" next to an alert: opens SCOP on the field or file the alert is about. */
export function FixButton({ f, label = "Fix in SCOP", text }: { f?: ScopFix | null; label?: string; text?: string }) {
  const { fix } = useHunt();
  const to = f || (text ? fixFor(text) : null);
  if (!to) return null;
  return <button className="btn sm" onClick={() => fix(to)} title="Open SCOP on the field or file this is about">{label}</button>;
}
export const Ctx = createContext<HuntCtx>(null as any);
export const useHunt = () => useContext(Ctx);

export function useGlobal() {
  return useQuery({ queryKey: ["state"], queryFn: () => api("/api/state"), refetchInterval: 10000 });
}

/** Permission questions agents are waiting on (permbridge.py). Polled every second while an agent runs. */
export function useAsks(): any[] {
  const g = useGlobal();
  const on = (g.data?.running || []).some((j: any) => j.kind === "agent");
  const q = useQuery({ queryKey: ["asks"], queryFn: () => api("/api/agents/asks"), refetchInterval: on ? 1000 : false, enabled: on });
  return on ? q.data?.asks || [] : [];
}

export function useT<T = any>(t: string | null, sub: string, path: string, extra: unknown[] = []) {
  return useQuery<T>({ queryKey: ["t", t, sub, ...extra], queryFn: () => api<T>(path), enabled: !!t });
}

/** Change feed areas (core events.rs AREAS) each session query reads. A query not listed here (an open file…)
 *  reloads on any change in its session. Keep in step with the core when a screen starts reading something new. */
export const AREAS_OF: Record<string, string[]> = {
  hosts: ["recon", "runs"], scans: ["scans"], list: ["recon"], summary: ["meta"], logs: ["logs"], journal: ["notes"],
  scope: ["scope", "meta"], verify: ["scope", "meta"], program: ["scope", "meta"], agents: ["find", "notes", "meta"], findings: ["find"], hunt: ["notes"],
  jobs: ["runs", "logs"],
};
/** What abc.py reads for the session list (everything but the busy logs/ folder), and what the tape shows. */
export const SESSION_AREAS = ["recon", "scans", "notes", "scope", "find", "meta", "runs"];
export const TAPE_AREAS = ["recon", "find", "meta", "runs"];

export function NeedSession() {
  const { go } = useHunt();
  return (
    <p className="prose">This screen works on one program. Pick a session on <a href="#" onClick={(e) => { e.preventDefault(); go("HOME"); }}>HOME</a>,
      or <a href="#" onClick={(e) => { e.preventDefault(); go("NEW"); }}>start a new one</a>.</p>
  );
}

export function Err({ e }: { e: unknown }) {
  if (!e) return null;
  return <div className="note red">{String((e as Error).message || e)}</div>;
}

export function Tabs({ tabs, on, set }: { tabs: [string, ReactNode][]; on: string; set: (s: string) => void }) {
  return (
    <div className="tabs">
      {tabs.map(([k, label]) => (
        <span key={k} className={"tab" + (on === k ? " on" : "")} onClick={() => set(k)}>{label}</span>
      ))}
    </div>
  );
}

/** Open modals, innermost last: Escape closes only the top one (a confirm opened from a modal). */
const modalStack: object[] = [];

/** One screen crashing must not blank the whole terminal (and the STOP key with it). */
export class PaneBoundary extends Component<{ code: string; children: ReactNode }, { err: Error | null }> {
  state = { err: null as Error | null };
  static getDerivedStateFromError(err: Error) { return { err }; }
  componentDidCatch(err: Error, info: ErrorInfo) { console.error(`${this.props.code} crashed`, err, info.componentStack); }
  render() {
    if (!this.state.err) return this.props.children;
    return (
      <div className="col">
        <div className="note red">{this.props.code} hit an error and stopped drawing: {this.state.err.message}</div>
        <p className="prose" style={{ margin: 0 }}>The rest of the terminal still works. Try the screen again; if it keeps failing, the browser console has the details.</p>
        <div><button className="btn" onClick={() => this.setState({ err: null })}>Try again</button></div>
      </div>
    );
  }
}

export function Modal({ title, children, footer, onClose, wide }: { title: string; children: ReactNode; footer?: ReactNode; onClose: () => void; wide?: boolean }) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const me = {};
    modalStack.push(me);
    const k = (e: KeyboardEvent) => { if (e.key === "Escape" && modalStack[modalStack.length - 1] === me) close.current(); };
    window.addEventListener("keydown", k);
    return () => { window.removeEventListener("keydown", k); modalStack.splice(modalStack.indexOf(me), 1); };
  }, []);
  return (
    <div className="modal-bg" onMouseDown={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div className={"modal" + (wide ? " wide" : "")}>
        <div className="mh"><span>{title}</span><span className="sp" /><button onClick={onClose} aria-label="Close">✕</button></div>
        <div className="mb">{children}</div>
        {footer && <div className="mf">{footer}</div>}
      </div>
    </div>
  );
}

export function AskModal({ a, done }: { a: Ask; done: (v: Record<string, string> | null) => void }) {
  const [vals, setVals] = useState<Record<string, string>>(() => Object.fromEntries((a.fields || []).map((f) => [f.name, f.value || ""])));
  const missing = (a.fields || []).some((f) => f.required && !vals[f.name]?.trim());
  return (
    <Modal title={a.title} onClose={() => done(null)}
      footer={<>
        <button className="btn ghost" onClick={() => done(null)}>Cancel</button>
        <button className={"btn " + (a.danger ? "danger" : "pri")} disabled={missing} onClick={() => done(vals)}>{a.ok || "OK"}</button>
      </>}>
      {a.body}
      <div className="col" style={{ marginTop: a.body ? 8 : 0 }}>
        {(a.fields || []).map((f, i) => (
          <label key={f.name} className="f">{f.label}{f.required ? " *" : ""}
            {f.textarea
              ? <textarea className="in" rows={4} autoFocus={i === 0} value={vals[f.name]} onChange={(e) => setVals({ ...vals, [f.name]: e.target.value })} />
              : <input className="in" autoFocus={i === 0} value={vals[f.name]} onChange={(e) => setVals({ ...vals, [f.name]: e.target.value })}
                  onKeyDown={(e) => { if (e.key === "Enter" && !missing) done(vals); }} />}
          </label>
        ))}
      </div>
    </Modal>
  );
}

export function freeroamDefaultName(): string {
  const d = new Date();
  const z = (n: number) => String(n).padStart(2, "0");
  return `free-${z(d.getMonth() + 1)}${z(d.getDate())}-${z(d.getHours())}${z(d.getMinutes())}`;
}

export function slugify(s: string): string {
  return s.toLowerCase().replace(/[^a-z0-9._-]+/g, "-").replace(/^-+/, "").slice(0, 63);
}

/** Freeroam (AGENTS.md §13): one click — name + optional lab/CTF targets — and go. No scope config, no
 *  approvals, no rate cap. Shared by the FREE key (App) and the NEW wizard's first step. */
export function FreeroamModal({ onClose, onCreated }: { onClose: () => void; onCreated: (name: string) => void }) {
  const [name, setName] = useState(freeroamDefaultName);
  const [targets, setTargets] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState("");
  const start = async () => {
    const nm = slugify(name);
    if (!nm) { setErr("give the session a name"); return; }
    setBusy(true); setErr("");
    try {
      const list = targets.split(/[\n,]+/).map((t) => t.trim()).filter(Boolean);
      await api("/api/sessions/freeroam", { body: { name: nm, targets: list } });
      onCreated(nm);
    } catch (e: any) { setErr(e.message || String(e)); setBusy(false); }
  };
  return (
    <Modal title="Freeroam — a lab or CTF" onClose={onClose}
      footer={<>
        <button className="btn ghost" onClick={onClose}>Cancel</button>
        <button className="btn pri" disabled={busy || !slugify(name)} onClick={start}>{busy ? "Starting…" : "Start"}</button>
      </>}>
      <p className="prose" style={{ marginTop: 0 }}>
        No program to set up: every host is in scope, payload tools need no approval, and there is no HITL queue.
        STOP, request logging and the out-of-scope fence still apply, and real users' data, money and third parties
        stay off-limits (AGENTS.md §13). For your own labs and CTFs — not bug-bounty programs.
      </p>
      <div className="col">
        <label className="f">Session name
          <input className="in" autoFocus value={name} spellCheck={false}
            onChange={(e) => setName(slugify(e.target.value))}
            onKeyDown={(e) => { if (e.key === "Enter" && slugify(name)) start(); }} />
        </label>
        <label className="f">Targets <span className="muted">(one IP, host, host:port or URL per line: the pipelines start from these, ports and paths kept;
          lab names must resolve on this machine, e.g. in /etc/hosts)</span>
          <textarea className="in" rows={4} spellCheck={false} value={targets} placeholder={"10.10.10.5\nbox.htb:8080\nhttp://10.10.10.7:5000/app"}
            onChange={(e) => setTargets(e.target.value)} />
        </label>
      </div>
      {err && <div className="note red" style={{ marginTop: 8 }}>{err}</div>}
    </Modal>
  );
}

/** INTEL <what>: one SecurityContext lookup (30-automation/pipelines/vulnintel.py), shown as its Markdown text.
 *  Opened from the command line and from SURF's tech chips. Only the query leaves this machine, never a host. */
export function IntelModal({ q, onClose, onAsk }: { q: string; onClose: () => void; onAsk: (q: string) => void }) {
  const r = useQuery<{ query: string; rc: number | null; text: string; err: string }>({
    queryKey: ["intel", q], queryFn: () => api("/api/intel", { body: { q } }), staleTime: 10 * 60_000, retry: false });
  const [next, setNext] = useState("");
  const lines = (r.data?.text || "").split("\n");
  const cmds = lines.map((l) => /^<!-- (secctx .*) -->$/.exec(l)?.[1]).filter(Boolean) as string[];
  const ent: Record<string, string> = { "&gt;": ">", "&lt;": "<", "&amp;": "&", "&quot;": '"', "&#39;": "'" };
  const body = lines.filter((l) => !/^<!--.*-->$/.test(l)).join("\n").replace(/\n{3,}/g, "\n\n").replace(/&(gt|lt|amp|quot|#39);/g, (m) => ent[m]).trim();
  return (
    <Modal wide title={`INTEL ${q}`} onClose={onClose}
      footer={<>
        <input className="in" style={{ flex: 1 }} value={next} placeholder="Look up something else: CVE, vendor:product@version, npm/name@version, a technology and version"
          onChange={(e) => setNext(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && next.trim()) onAsk(next.trim()); }} />
        <button className="btn" disabled={!next.trim()} onClick={() => onAsk(next.trim())}>Look up</button>
        <button className="btn ghost" onClick={onClose}>Close</button>
      </>}>
      {r.isLoading && <div className="muted">Asking SecurityContext. Only "{q}" is sent, never a host or the program's name.</div>}
      {r.error && <div className="note red">{String((r.error as any).message || r.error)}</div>}
      {r.data && <>
        {cmds.map((c) => <div key={c} className="soft">$ {c}</div>)}
        {r.data.rc !== 0 && r.data.err && <div className="note red" style={{ whiteSpace: "pre-wrap" }}>{r.data.err}</div>}
        {body ? <MdView text={body} className="intel" /> : <div className="muted">No answer.</div>}
        <div className="soft">Intel is a lead, never a finding: confirm the version and the vulnerable feature on the service yourself.</div>
      </>}
    </Modal>
  );
}

/** Live output of one job, over SSE. */
export function JobLog({ jobId, height = 320, onEnd }: { jobId: string; height?: number | string; onEnd?: (j: any) => void }) {
  const [lines, setLines] = useState<string[]>([]);
  const [ended, setEnded] = useState<any>(null);
  const box = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  useEffect(() => {
    setLines([]); setEnded(null);
    const es = sse(`/api/jobs/${jobId}/stream`);
    let buf: string[] = [];
    let timer: any = null;
    const flush = () => { const b = buf; buf = []; timer = null; setLines((l) => (l.length + b.length > 6000 ? [...l, ...b].slice(-5000) : [...l, ...b])); };
    es.onmessage = (e) => { buf.push(JSON.parse(e.data)); if (!timer) timer = setTimeout(flush, 120); };
    es.addEventListener("end", (e: MessageEvent) => { flush(); const j = JSON.parse(e.data); setEnded(j); onEnd?.(j); es.close(); });
    es.addEventListener("gone", () => { setLines(["(this job is no longer in memory: its output is under LOGS, terminal jobs)"]); setEnded({}); es.close(); });
    return () => { es.close(); if (timer) clearTimeout(timer); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [jobId]);
  useEffect(() => { if (stick.current && box.current) box.current.scrollTop = box.current.scrollHeight; }, [lines]);
  // a pipeline that refused to start because of program.md or the scope (lib.sh pl_init): offer the fix
  const refused = ended ? lines.find((l) => /refused: (status is|scope\/in-scope\.txt is empty|program max tier)/.test(l)) : undefined;
  return (
    <div ref={box} className="log" style={{ height, overflow: "auto", background: "#030405", border: "1px solid var(--rule)", padding: 6 }}
      onScroll={(e) => { const el = e.currentTarget; stick.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40; }}>
      {lines.map((l, i) => (
        <div key={i} className={"l" + (l.startsWith("■") ? " sys" : l.startsWith("▶") ? " st" : l.startsWith("→") ? " tool" : "")}>{l || " "}</div>
      ))}
      {!ended && <div className="l amber">▌</div>}
      {ended && refused && <div className="row" style={{ marginTop: 6 }}><span className="yellow">{refused.replace(/^\|\s*\w+\s*\|\s*/, "").replace(/\s*\|\s*$/, "")}</span><FixButton text={refused} /></div>}
    </div>
  );
}

export type Col<T> = { key: string; label: string; w: string; render?: (r: T) => ReactNode; sort?: (r: T) => any };

/** Virtualized table for big lists (thousands of hosts / URLs). */
export function VList<T>({ rows, cols, onRow, rowH = 21, empty = "nothing yet" }: { rows: T[]; cols: Col<T>[]; onRow?: (r: T) => void; rowH?: number; empty?: string }) {
  const parent = useRef<HTMLDivElement>(null);
  const [sort, setSort] = useState<{ k: string; d: number } | null>(null);
  // screens build `cols` inline (a new array every render): read it through a ref so a sorted list of
  // thousands of rows is re-sorted when the rows or the sort change, not on every render
  const colsRef = useRef(cols);
  colsRef.current = cols;
  const sorted = useMemo(() => {
    if (!sort) return rows;
    const c = colsRef.current.find((x) => x.key === sort.k);
    const f = c?.sort || ((r: any) => r[sort.k]);
    return [...rows].sort((a, b) => { const x = f(a), y = f(b); return (x > y ? 1 : x < y ? -1 : 0) * sort.d; });
  }, [rows, sort]);
  const v = useVirtualizer({ count: sorted.length, getScrollElement: () => parent.current, estimateSize: () => rowH, overscan: 20 });
  const tpl = cols.map((c) => c.w).join(" ");
  return (
    <div ref={parent} style={{ height: "100%", overflow: "auto", minHeight: 120 }}>
      <div className="vhead" style={{ gridTemplateColumns: tpl }}>
        {cols.map((c) => (
          <span key={c.key} onClick={() => setSort(sort?.k === c.key ? { k: c.key, d: -sort.d } : { k: c.key, d: 1 })}>
            {c.label}{sort?.k === c.key ? (sort.d > 0 ? " ▲" : " ▼") : ""}
          </span>
        ))}
      </div>
      {!sorted.length && <div className="muted" style={{ padding: 6 }}>{empty}</div>}
      <div className="vlist" style={{ height: v.getTotalSize() }}>
        {v.getVirtualItems().map((it) => {
          const r = sorted[it.index];
          return (
            <div key={it.key} className="vrow" style={{ top: it.start, height: rowH, gridTemplateColumns: tpl, cursor: onRow ? "pointer" : undefined }}
              onClick={() => onRow?.(r)}>
              {cols.map((c) => <span key={c.key}>{c.render ? c.render(r) : String((r as any)[c.key] ?? "")}</span>)}
            </div>
          );
        })}
      </div>
    </div>
  );
}

export function Status({ s }: { s?: number | null }) {
  if (!s) return <span className="muted">-</span>;
  return <span className={"s" + String(s)[0]}>{s}</span>;
}

export function Sev({ s }: { s: string }) {
  return <span className={"sev-" + s}>{s}</span>;
}
