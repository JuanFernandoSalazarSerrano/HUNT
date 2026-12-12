import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { DESKTOP, ago, api, sse } from "./api";
import { AREAS_OF, AskModal, Ctx, FreeroamModal, IntelModal, PaneBoundary, SCREENS, SESSION_AREAS, TAPE_AREAS, useAsks, useGlobal, type Ask, type HuntCtx, type ScopFix } from "./ui";
import { usePipes } from "./pipes";
import Home from "./screens/Home";
import Wizard from "./screens/Wizard";
import Scope from "./screens/Scope";
import Recon from "./screens/Recon";
import Surf from "./screens/Surf";
import Urls from "./screens/Urls";
import Hunt from "./screens/Hunt";
import Hitl from "./screens/Hitl";
import Find from "./screens/Find";
import Agents from "./screens/Agents";
import Req from "./screens/Req";
import Logs from "./screens/Logs";
import Journal from "./screens/Journal";
import Paint from "./screens/Paint";
import Helm, { activeApprovals, useHelm } from "./screens/Helm";
import Prxy from "./screens/Prxy";
import AskScreen from "./screens/Ask";
import FindBar from "./find";

const VIEWS: Record<string, () => JSX.Element> = {
  HOME: Home, NEW: Wizard, SCOP: Scope, RECN: Recon, SURF: Surf, URLS: Urls, HUNT: Hunt, HITL: Hitl,
  FIND: Find, AGNT: Agents, REQ: Req, LOGS: Logs, JRNL: Journal, PAINT: Paint, HELM: Helm, PRXY: Prxy, ASK: AskScreen,
};
type Layout = "l1" | "l2" | "l4";

/** Its own component: a ticking clock in App would redraw every pane (and their big lists) every second. */
function Clock() {
  const [clock, setClock] = useState(() => new Date());
  useEffect(() => { const i = setInterval(() => setClock(new Date()), 1000); return () => clearInterval(i); }, []);
  return <span className="clock">{clock.toLocaleTimeString([], { hour12: false })}</span>;
}
type UI = { panes: string[]; focus: number; layout: Layout };
const DEFAULT_UI: UI = { panes: ["HOME", "RECN", "SURF", "HITL"], focus: 0, layout: "l4" };

const load = <T,>(k: string, d: T): T => { try { const v = localStorage.getItem(k); return v ? { ...d, ...JSON.parse(v) } : d; } catch { return d; } };
const save = (k: string, v: unknown) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch { /* private mode */ } };

/** Where a tape event takes you. */
const TAPE_DEST: Record<string, string> = { new: "SURF", block: "LOGS", wait: "HITL", cand: "FIND", done: "RECN", fail: "RECN",
  helm: "HELM", prxy: "PRXY", prxyfail: "PRXY" };

function Tape({ onPick }: { onPick: (e: any) => void }) {
  const t = useQuery({ queryKey: ["tape"], queryFn: () => api("/api/tape"), refetchInterval: 30000 });
  const items: any[] = t.data || [];
  if (!items.length) return <div className="tape"><div className="quiet">Nothing has happened yet. New hosts, blocks, finished runs and approvals waiting on you scroll here.</div></div>;
  const one = items.map((e, i) => (
    <span key={i} className={"item " + e.kind} onClick={() => onPick(e)} title={`${e.t}: ${e.text}, ${ago(e.ts)} ago`}>
      <span className="tk">{e.t.toUpperCase()}</span>{e.text}<span className="muted"> {ago(e.ts)}</span>
    </span>
  ));
  // the tape moves in 20 steps a second, not 60 frames: in WebKitGTK every frame is a repaint, and a 60 fps
  // crawl alone cost ~30% of a core (window idle otherwise). ~3 px per step at this speed.
  const dur = Math.max(30, items.length * 6);
  return (
    <div className="tape" aria-label="Event tape">
      <div className="track" style={{ ["--dur" as any]: `${dur}s`, ["--steps" as any]: dur * 20 }}>
        {one}{one.map((el, i) => <span key={"d" + i} aria-hidden="true" style={{ display: "contents" }}>{el}</span>)}
      </div>
    </div>
  );
}

export default function App() {
  const qc = useQueryClient();
  const g = useGlobal();
  const asks = useAsks();
  const [cur, setCurRaw] = useState<string | null>(() => { try { return localStorage.getItem("hunt.cur"); } catch { return null; } });
  const [ui, setUi] = useState<UI>(() => load(`hunt.ui.${cur || "_"}`, DEFAULT_UI));
  const [cmd, setCmd] = useState("");
  const [menuOpen, setMenuOpen] = useState(false);
  const [menuSel, setMenuSel] = useState(0);
  const [msg, setMsg] = useState<{ t: string; err?: boolean } | null>(null);
  const [asking, setAsking] = useState<{ a: Ask; res: (v: Record<string, string> | null) => void } | null>(null);
  const [reqUrl, setReqUrl] = useState("");
  const [agentPreset, setAgentPreset] = useState<any>(null);
  const [scopFix, setScopFix] = useState<ScopFix | null>(null);
  const cmdRef = useRef<HTMLInputElement>(null);
  const sessQ = useQuery({ queryKey: ["sessions"], queryFn: () => api("/api/sessions") });
  const names: string[] = useMemo(() => sessQ.data?.sessions?.map((s: any) => s.target) || [], [sessQ.data]);

  useEffect(() => { save(`hunt.ui.${cur || "_"}`, ui); }, [ui, cur]);

  const flash = useCallback((t: string, err?: boolean) => { setMsg({ t, err }); }, []);
  const ask = useCallback((a: Ask) => new Promise<Record<string, string> | null>((res) => setAsking({ a, res })), []);

  // desktop window: closing it also ends whatever watches the jobs and the proxies HUNT started, so it asks first
  useEffect(() => {
    if (!DESKTOP) return;
    let open = false;
    const un = listen<{ jobs: number; proxies: string[] }>("close-requested", async (e) => {
      invoke("close_seen").catch(() => undefined);
      if (open) return;
      open = true;
      const n = e.payload.jobs, px = e.payload.proxies || [];
      const what = [n ? `${n} job${n === 1 ? "" : "s"}` : "", px.length ? `${px.length} prox${px.length === 1 ? "y" : "ies"}` : ""].filter(Boolean).join(" and ");
      const r = await ask({
        title: `Close HUNT? ${what} ${n + px.length === 1 ? "is" : "are"} running`,
        body: <div className="col">
          {n > 0 && <p className="prose" style={{ margin: 0 }}>Closing stops the job{n === 1 ? "" : "s"} the way STOP does: SIGTERM, then SIGKILL after 5 seconds. What {n === 1 ? "it" : "they"} wrote so far stays under LOGS.</p>}
          {px.length > 0 && <p className="prose" style={{ margin: 0 }}>{n ? "It also stops" : "Closing stops"} the prox{px.length === 1 ? "y" : "ies"} HUNT started: {px.join(", ")}. Burp traffic routed through {px.length === 1 ? "it" : "them"} stops working. Proxies started outside HUNT stay up.</p>}
          <p className="prose" style={{ margin: 0 }}>Cancel keeps HUNT open and everything running.</p>
        </div>,
        ok: "Stop and close", danger: true,
      });
      open = false;
      if (r) invoke("quit").catch((err) => flash(String(err), true));
    });
    return () => { un.then((f) => f()); };
  }, [ask, flash]);

  const setCur = useCallback((t: string | null) => {
    setCurRaw(t);
    try { t ? localStorage.setItem("hunt.cur", t) : localStorage.removeItem("hunt.cur"); } catch { /* */ }
    setUi(load(`hunt.ui.${t || "_"}`, DEFAULT_UI));
    if (t) api(`/api/sessions/${t}/open`, { method: "POST" }).catch(() => undefined);   // starts (or continues) a sitting
  }, []);

  const go = useCallback((code: string, opts?: { session?: string }) => {
    if (opts?.session) setCur(opts.session);
    setUi((u) => {
      if (code === "NEW") return { ...u, layout: "l1", focus: 0, panes: ["NEW", ...u.panes.slice(1)] };
      const panes = [...u.panes];
      const leavingWizard = panes[u.focus] === "NEW" && u.layout === "l1";
      panes[u.focus] = code;
      return { ...u, panes, layout: leavingWizard ? "l4" : u.layout };
    });
  }, [setCur]);

  // file-change feed → refetch only what changed. Keys: "global", "proxies", "@ask", "@manual", "<session>/<area>" (desktop core),
  // or a plain "<session>" (the old Python server) meaning everything in that session.
  useEffect(() => {
    const es = sse("/api/events");
    es.onmessage = (e) => {
      const keys: string[] = JSON.parse(e.data);
      const changed = new Map<string, Set<string> | null>(); // session → areas (null = all)
      let tape = false;
      for (const k of keys) {
        if (k === "global") { tape = true; ["state", "sessions", "hitl", "helm", "pipelines"].forEach((q) => qc.invalidateQueries({ queryKey: [q] })); continue; }
        if (k === "@ask") { qc.invalidateQueries({ queryKey: ["ask"] }); continue; }
        if (k === "@manual") { ["ask-info", "ask-find", "ask-section"].forEach((q) => qc.invalidateQueries({ queryKey: [q] })); continue; }
        if (k === "proxies") { tape = true; qc.invalidateQueries({ queryKey: ["proxies"] }); qc.invalidateQueries({ queryKey: ["state"] }); continue; }
        const [t, area] = k.split("/");
        if (!area) changed.set(t, null);
        else if (changed.get(t) !== null) changed.set(t, (changed.get(t) || new Set<string>()).add(area));
      }
      let sessions = false;
      for (const [t, areas] of changed) {
        const hit = (list: string[]) => areas === null || list.some((a) => areas.has(a));
        qc.invalidateQueries({ predicate: (q) => q.queryKey[0] === "t" && q.queryKey[1] === t && hit(AREAS_OF[String(q.queryKey[2])] || [...(areas || [])]) });
        if (hit(SESSION_AREAS)) sessions = true;
        if (hit(TAPE_AREAS)) tape = true;
        if (hit(["meta"])) qc.invalidateQueries({ queryKey: ["helm", t] });   // the session's HELM.md sits at its root
      }
      if (sessions) qc.invalidateQueries({ queryKey: ["sessions"] });
      if (tape) qc.invalidateQueries({ queryKey: ["tape"] });
    };
    return () => es.close();
  }, [qc]);

  const stopOn = !!g.data?.stop;
  const helmQ = useHelm(cur);
  const helmOn = !!helmQ.data && (!helmQ.data.global?.empty || (!!helmQ.data.session && !helmQ.data.session.empty));
  const helmN = activeApprovals(helmQ.data);
  const pipesQ = usePipes();
  const pipeList = useMemo(() => pipesQ.data?.pipelines || [], [pipesQ.data]);
  const PIPES = useMemo(() => pipeList.map((p) => p.name), [pipeList]);
  const toggleStop = async () => {
    if (stopOn) {
      const ok = await ask({ title: "Release STOP?", body: <p>Agents, pipelines and req will be able to send traffic to targets again.</p>, ok: "Release STOP", danger: true });
      if (!ok) return;
    }
    try {
      const r = await api("/api/stop", { body: { on: !stopOn } });
      flash(r.stop ? `STOP is on. ${r.killed} running job${r.killed === 1 ? "" : "s"} killed.` : "STOP released.");
      qc.invalidateQueries({ queryKey: ["state"] });
    } catch (e: any) { flash(e.message, true); }
  };

  // every command the line understands, for autocomplete
  const commands = useMemo(() => {
    const c: [string, string][] = [];
    for (const s of SCREENS) c.push([s.code, s.title]);
    for (const n of names) {
      c.push([n.toUpperCase(), "switch to this session"]);
      for (const s of SCREENS.filter((x) => x.needsSession)) c.push([`${n.toUpperCase()} ${s.code}`, `${s.title} for ${n}`]);
    }
    for (const p of pipeList.filter((x) => x.exists)) {
      c.push([`RUN ${p.name.toUpperCase()}`, `${p.label}: start this free pipeline (${p.tier})`]);
      for (const f of p.flags) c.push([`RUN ${p.name.toUpperCase()} ${f.toUpperCase()}`, `${p.label} with ${f}`]);
    }
    c.push(["ASK ", "ask a question about HUNT or anything (Claude, from the manual: uses tokens)"],
      ["TEACH ", "ask this session's teacher about the agents' work (AGNT: uses tokens)"],
      ["INTEL ", "look up a CVE, product, package or technology version in SecurityContext (free)"], ["STOP", stopOn ? "release the kill switch" : "kill switch: halt all active work"], ["FREE", "new freeroam session: a lab or CTF, no setup"],
      ["LAYOUT 1", "one pane"], ["LAYOUT 2", "two panes"], ["LAYOUT 4", "four panes"], ["CLOSE", "end this sitting and write the journal entry"], ["HELP", "list the commands"]);
    return c;
  }, [names, stopOn, pipeList]);
  const matches = useMemo(() => {
    const q = cmd.trim().toUpperCase();
    if (!q) return [];
    return commands.filter(([k]) => k.startsWith(q) && k !== q).slice(0, 8);
  }, [cmd, commands]);
  useEffect(() => setMenuSel(0), [cmd]);

  const runCmd = async (raw: string) => {
    const toks = raw.trim().replace(/<GO>/gi, "").split(/\s+/).filter(Boolean);
    if (!toks.length) return;
    const up = toks.map((t) => t.toUpperCase());
    try {
      if (up[0] === "HELP" || up[0] === "?") {
        flash("<session> <screen>, <screen>, RUN <pipeline>, ASK <question>, TEACH <question> (this session's teacher, in AGNT), INTEL <cve|product|package|tech version>, FREE (new freeroam session), STOP, LAYOUT 1|2|4, 1 to 4 to focus a pane, CLOSE, Ctrl+F to find on screen"); return;
      }
      if (up[0] === "STOP") { await toggleStop(); return; }
      if (up[0] === "FREE") { setFreeOpen(true); return; }
      if (up[0] === "ASK" && toks.length > 1) {
        const question = raw.trim().replace(/<GO>/gi, "").replace(/^ask\s+/i, "");
        go("ASK");
        await api("/api/ask", { body: { q: question } });
        qc.invalidateQueries({ queryKey: ["ask"] });
        return;
      }
      if (up[0] === "TEACH") {
        if (!cur) throw new Error("TEACH needs a session: open one first (type its name)");
        const question = raw.trim().replace(/<GO>/gi, "").replace(/^teach\s*/i, "");
        setAgentPreset({ agent: "teacher", q: question, send: !!question });
        go("AGNT"); return;
      }
      if (up[0] === "INTEL") {
        const what = raw.trim().replace(/<GO>/gi, "").split(/\s+/).slice(1).join(" ");
        if (!what) throw new Error("INTEL <what>: a CVE id, vendor:product@version, npm/name@version, owner/repo, or a technology and version (nginx 1.18.0)");
        setIntelQ(what); return;
      }
      if (up[0] === "LAYOUT" && ["1", "2", "4"].includes(up[1])) { setUi((u) => ({ ...u, layout: ("l" + up[1]) as Layout, focus: 0 })); return; }
      if (/^[1-4]$/.test(up[0]) && toks.length === 1) { setUi((u) => ({ ...u, focus: +up[0] - 1, layout: +up[0] > 2 ? "l4" : u.layout === "l1" && +up[0] > 1 ? "l2" : u.layout })); return; }
      if (up[0] === "CLOSE") {
        if (!cur) throw new Error("Pick a session first.");
        await api(`/api/sessions/${cur}/close`, { method: "POST" }); flash("Sitting closed. Journal entry written."); return;
      }
      if (up[0] === "RUN") {
        if (!cur) throw new Error("Pick a session first.");
        const name = toks[1]?.toLowerCase();
        if (!PIPES.includes(name)) throw new Error(PIPES.length ? `RUN needs one of: ${PIPES.join(", ")} (the list is pipelines.conf, RECN → Edit pipelines)` : "pipelines.conf lists no pipeline: add one in RECN → Edit pipelines.");
        const j = await api(`/api/sessions/${cur}/run`, { body: { name, flags: toks.slice(2).filter((t) => t.startsWith("--")).map((t) => t.toLowerCase()), tunables: {} } });
        flash(`Started ${j.label}.`); go("RECN"); return;
      }
      let session: string | undefined;
      let rest = up;
      const sessions: any = await qc.fetchQuery({ queryKey: ["sessions"], queryFn: () => api("/api/sessions"), staleTime: 5000 });
      const all: string[] = sessions?.sessions?.map((s: any) => s.target) || [];
      if (all.includes(toks[0].toLowerCase())) { session = toks[0].toLowerCase(); rest = up.slice(1); }
      const code = rest[0] || (session ? "HOME" : "");
      if (!SCREENS.some((s) => s.code === code)) throw new Error(`"${raw}" isn't a command. Type HELP for the list.`);
      go(code, { session });
    } catch (e: any) { flash(e.message, true); }
  };

  // keyboard: F-keys → screens, "/" → command line, Alt+1..4 → pane focus
  useEffect(() => {
    const k = (e: KeyboardEvent) => {
      const s = SCREENS.find((x) => x.key === e.key);
      if (s && !e.shiftKey && !e.ctrlKey) { e.preventDefault(); go(s.code); return; }
      if (e.altKey && /^[1-4]$/.test(e.key)) { e.preventDefault(); setUi((u) => ({ ...u, focus: +e.key - 1 })); return; }
      const tag = (e.target as HTMLElement)?.tagName;
      if (e.key === "/" && !["INPUT", "TEXTAREA", "SELECT"].includes(tag)) { e.preventDefault(); cmdRef.current?.focus(); }
    };
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [go]);

  const [intelQ, setIntelQ] = useState<string | null>(null);
  const [freeOpen, setFreeOpen] = useState(false);
  const fix = useCallback((f: ScopFix) => { setScopFix({ ...f, n: Date.now() }); go("SCOP"); }, [go]);
  const clearFix = useCallback(() => setScopFix(null), []);
  const ctx: HuntCtx = { cur, setCur, go, flash, ask, reqUrl, setReqUrl, agentPreset, setAgentPreset, intel: setIntelQ, fix, scopFix, clearFix };
  const n = ui.layout === "l1" ? 1 : ui.layout === "l2" ? 2 : 4;
  const running = g.data?.running || [];
  const focusCode = ui.panes[ui.focus];
  const sessionKeys = SCREENS.filter((s) => s.needsSession || s.tail);
  const globalKeys = SCREENS.filter((s) => !s.needsSession && !s.tail);
  const fkey = (s: (typeof SCREENS)[number]) => (
    <button key={s.code} className={"fkey" + (s.needsSession ? "" : " global") + (s.key ? "" : " nokey") + (focusCode === s.code ? " active" : "")} onClick={() => go(s.code)}
      title={s.key ? `${s.title} (${s.key})` : `${s.title}: type ${s.code} in the command line`}>
      {s.key && <span className="k">{s.key}</span>}<span className="n">{s.code}</span>
    </button>
  );

  return (
    <Ctx.Provider value={ctx}>
      <div className="app">
        <div className="status">
          <span className="mark">HUNT</span>
          <span className="stat"><span className="lb">Session</span><span className="v">{cur || "none"}</span></span>
          <span className="stat"><span className="lb">Waiting on you</span><span className={"v" + (g.data?.pending ? " alert" : "")}>{g.data?.pending ?? "…"}</span></span>
          {asks.length > 0 && <span className="stat click" onClick={() => go("AGNT")} title="An agent is waiting for your yes or no (AGNT)">
            <span className="lb">Agent asks</span><span className="v alert">{asks.length}</span>
          </span>}
          <span className="stat hide-sm"><span className="lb">Blocks</span><span className={"v" + (g.data?.blocks ? " alert" : "")}>{g.data?.blocks ?? "…"}</span></span>
          <span className="stat hide-sm click" onClick={() => go("HELM")} title="HELM: the steering every agent reads first (F12)">
            <span className="lb">HELM</span>
            <span className={"v" + (helmN ? " warn" : "")}>{helmOn ? (helmN ? `${helmN} approval${helmN === 1 ? "" : "s"}` : "steering") : <span className="muted">empty</span>}</span>
          </span>
          {g.data?.proxies_up != null && <span className="stat hide-sm click" onClick={() => go("PRXY")} title="Helper proxies and the OOB listener (PRXY)">
            <span className="lb">Proxies</span><span className={"v" + (g.data.proxies_up ? " go" : " dim")}>{g.data.proxies_up} up</span>
          </span>}
          <span className="stat grow"><span className="lb">Running</span>
            {running.length
              ? running.map((j: any, i: number) => <span key={j.id} className="v go">{i ? " · " : ""}{j.target} {j.label}</span>)
              : <span className="muted">nothing</span>}
          </span>
          {g.isError && <span className="stat"><span className="v alert">Backend unreachable: is run.sh still running?</span></span>}
          <Clock />
          <button className="freekey" onClick={() => setFreeOpen(true)} title="Freeroam: a one-click lab/CTF session — every host in scope, no approvals (AGENTS.md §13)">
            FREE
          </button>
          <button className={"stopkey" + (stopOn ? " on" : "")} onClick={toggleStop} title="Kill switch: creates 00-hitl/STOP and kills running jobs">
            {stopOn ? "STOP is on: release" : "STOP"}
          </button>
        </div>
        <Tape onPick={(e) => go(e.kind === "new" && e.text.includes("endpoints") ? "URLS" : TAPE_DEST[e.kind] || "HOME",
          names.includes(e.t) ? { session: e.t } : undefined)} />
        <div className="fkeys">
          {globalKeys.map(fkey)}
          <span className="sep" />
          {sessionKeys.map(fkey)}
          <span className="lay" role="group" aria-label="Pane layout">
            {(["l1", "l2", "l4"] as Layout[]).map((l) => (
              <button key={l} className={ui.layout === l ? "on" : ""} title={`${l.slice(1)} pane${l === "l1" ? "" : "s"}`}
                onClick={() => setUi({ ...ui, layout: l, focus: Math.min(ui.focus, l === "l1" ? 0 : l === "l2" ? 1 : 3) })}>{l.slice(1)}</button>
            ))}
          </span>
        </div>
        <div className={"panes " + ui.layout}>
          {ui.panes.slice(0, n).map((code, i) => {
            const V = VIEWS[code] || Home;
            const meta = SCREENS.find((s) => s.code === code);
            return (
              <section key={i} className={"pane" + (ui.focus === i ? " focus" : "")} onMouseDown={() => ui.focus !== i && setUi({ ...ui, focus: i })} aria-label={meta?.title}>
                <div className="ph">
                  <span className="num">{i + 1}</span>
                  <select value={code} aria-label={`Screen in pane ${i + 1}`} onChange={(e) => { const p = [...ui.panes]; p[i] = e.target.value; setUi({ ...ui, panes: p, focus: i }); }}>
                    {SCREENS.map((s) => <option key={s.code} value={s.code}>{s.code}</option>)}
                  </select>
                  <span className="title">{meta?.title}</span>
                  {meta?.needsSession && cur && <span className="who">{cur}</span>}
                </div>
                {/* keyed by session: a screen's local state (selected job, filters) never leaks into another program */}
                <div className="pb"><PaneBoundary key={`${code}:${meta?.needsSession ? cur : ""}`} code={code}><V /></PaneBoundary></div>
              </section>
            );
          })}
        </div>
        <form className="cmd" onSubmit={(e) => {
          e.preventDefault();
          const pick = menuOpen && matches.length && menuSel > 0 ? matches[menuSel - 1][0] : cmd;
          runCmd(pick); setCmd(""); setMenuOpen(false);
        }}>
          {menuOpen && matches.length > 0 && (
            <div className="menu" role="listbox">
              {matches.map(([k, d], i) => (
                <div key={k} className={menuSel === i + 1 ? "on" : ""} onMouseDown={(e) => { e.preventDefault(); runCmd(k); setCmd(""); setMenuOpen(false); }}>
                  <b>{k}</b><span>{d}</span>
                </div>
              ))}
            </div>
          )}
          <span className="prompt">{(cur || "hunt").toUpperCase()}</span>
          <input ref={cmdRef} value={cmd} spellCheck={false} aria-label="Command" style={/^(intel|ask)\s/i.test(cmd) ? { textTransform: "none" } : undefined}
            placeholder="Type a command, like SURF or RUN map. Press / to jump here."
            onChange={(e) => { setCmd(e.target.value); setMenuOpen(true); }}
            onFocus={() => setMenuOpen(true)} onBlur={() => setTimeout(() => setMenuOpen(false), 120)}
            onKeyDown={(e) => {
              if (e.key === "Escape") { setMenuOpen(false); cmdRef.current?.blur(); }
              if (e.key === "ArrowDown" && matches.length) { e.preventDefault(); setMenuSel((s) => Math.min(matches.length, s + 1)); }
              if (e.key === "ArrowUp" && matches.length) { e.preventDefault(); setMenuSel((s) => Math.max(0, s - 1)); }
              if (e.key === "Tab" && matches.length) { e.preventDefault(); setCmd(matches[Math.max(0, menuSel - 1)][0] + " "); }
            }} />
          {msg && <span className={"msg" + (msg.err ? " err" : "")} title={msg.t}>{msg.t}</span>}
          <button className="gokey" type="submit">&lt;GO&gt;</button>
        </form>
      </div>
      {asking && <AskModal a={asking.a} done={(v) => { asking.res(v); setAsking(null); }} />}
      {intelQ && <IntelModal key={intelQ} q={intelQ} onClose={() => setIntelQ(null)} onAsk={setIntelQ} />}
      {freeOpen && <FreeroamModal onClose={() => setFreeOpen(false)} onCreated={(name) => { setFreeOpen(false); qc.invalidateQueries({ queryKey: ["sessions"] }); flash(`Freeroam session ${name} started. Go.`); go("HOME", { session: name }); }} />}
      <FindBar />
    </Ctx.Provider>
  );
}
