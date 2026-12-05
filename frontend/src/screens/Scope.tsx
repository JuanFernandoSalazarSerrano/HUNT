import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import { Err, NeedSession, Tabs, useHunt, useT } from "../ui";

type Check = { id: string; level: "red" | "yellow" | "info"; field: string | null; text: string };
type Prog = { values: Record<string, any>; found: string[]; hash: string; exists: boolean; labels: Record<string, string>;
              choices: Record<string, string[]>; checks: Check[] };

/** The program.md fields the form edits (80-terminal/programmd.py FIELDS). */
const KEYS = ["platform", "program_url", "type", "status", "safe_harbor", "rewards", "rate_limit", "headers", "user_agent", "banned",
              "path_limits", "evasion", "max_tier", "approve_fuzz", "approve_parambf", "approve_nuclei_full", "approve_ports_full",
              "approve_accounts", "accounts_on", "rules", "oos_types", "focus"];
const BOXES: [string, string][] = [["approve_fuzz", "Content fuzzing (ffuf / feroxbuster)"], ["approve_parambf", "Parameter brute force (arjun / x8)"],
  ["approve_nuclei_full", "Full nuclei run (never dos, intrusive, fuzz)"], ["approve_ports_full", "Full port range scan"]];
const FILE: Record<string, string> = { in: "in-scope.txt", out: "out-of-scope.txt", program: "program.md" };
const REW: [string, string][] = [["crit", "Critical"], ["high", "High"], ["med", "Medium"], ["low", "Low"]];

const toForm = (v: Record<string, any>) => ({ ...v, headers: (v.headers || []).join("\n"), rewards: { ...(v.rewards || {}) } });
const fromForm = (f: Record<string, any>, k: string) => (k === "headers" ? String(f.headers || "").split("\n").map((x) => x.trim()).filter(Boolean) : f[k]);
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
function show(k: string, v: any): string {
  if (typeof v === "boolean") return v ? "yes" : "no";
  if (Array.isArray(v)) return v.length ? v.join(", ") : "none";
  if (k === "rewards") return REW.map(([r, l]) => `${l} ${v?.[r] || "-"}`).join(", ");
  const s = String(v ?? "").replace(/\s+/g, " ").trim();
  return s ? (s.length > 70 ? s.slice(0, 70) + "…" : s) : "empty";
}

export default function Scope() {
  const { cur, flash, ask, scopFix, clearFix } = useHunt();
  const qc = useQueryClient();
  const s = useT<any>(cur, "scope", `/api/sessions/${cur}/scope`);
  const v = useT<any>(cur, "verify", `/api/sessions/${cur}/verify`);
  const prog = useT<Prog>(cur, "program", `/api/sessions/${cur}/program`);
  const [tab, setTab] = useState("form");
  const [txt, setTxt] = useState<Record<string, string>>({});
  const [probe, setProbe] = useState("");
  const [res, setRes] = useState<any[]>([]);
  const [form, setForm] = useState<Record<string, any> | null>(null);
  const [loaded, setLoaded] = useState<{ values: Record<string, any>; hash: string } | null>(null);
  const [notes, setNotes] = useState(false);
  const [hl, setHl] = useState<string | null>(null);
  const refs = useRef<Record<string, HTMLElement | null>>({});
  const area = useRef<HTMLTextAreaElement>(null);
  const r = (k: string) => (el: HTMLElement | null) => { refs.current[k] = el; };

  const changed = form && loaded ? KEYS.filter((k) => !same(fromForm(form, k), loaded.values[k])) : [];
  const formDirty = changed.length > 0;
  const rawDirty = (k: string) => !!s.data && txt[k] !== undefined && txt[k] !== s.data[k];

  useEffect(() => { if (s.data) setTxt({ in: s.data.in, out: s.data.out, program: s.data.program }); }, [s.data]);
  // the file changed (saved here, edited by hand, another pane): reload the form unless you're in the middle of an edit
  useEffect(() => {
    if (prog.data && (!loaded || !formDirty)) { setLoaded({ values: prog.data.values, hash: prog.data.hash }); setForm(toForm(prog.data.values)); }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [prog.data]);
  const shownCur = useRef(cur);                  // another session: forget this one's form (not on first mount)
  useEffect(() => { if (shownCur.current !== cur) { shownCur.current = cur; setForm(null); setLoaded(null); setRes([]); } }, [cur]);

  const test = async (items: string) => {
    try { const x = await api(`/api/sessions/${cur}/scope/test`, { body: { items: items.split(/\s+/) } }); setRes(x.rows); }
    catch (e: any) { flash(e.message, true); }
  };

  /** Go to what an alert is about: a field of the form, a scope file, or the tester. */
  const jump = (f: { field?: string | null; tab?: string; probe?: string }) => {
    if (f.probe) { setProbe(f.probe); test(f.probe); }
    const t = f.field ? (f.field === "in" || f.field === "out" ? f.field : "form") : f.tab || (f.probe ? null : "form");
    if (t) setTab(t);
    const key = f.field && f.field !== "in" && f.field !== "out" ? f.field : null;
    setTimeout(() => {
      const el = key ? refs.current[key] : t && t !== "form" ? area.current : null;
      if (!el) return;
      el.scrollIntoView({ block: "center" });
      el.focus();
      if (key) { setHl(key); setTimeout(() => setHl((h) => (h === key ? null : h)), 2500); }
    }, 60);
  };
  // "Fix in SCOP" from another screen (HOME, a pipeline refusal, REQ, the wizard)
  useEffect(() => {
    if (!scopFix || !cur || !prog.data || !form) return;     // wait until the form is drawn, so the field exists
    jump(scopFix);
    clearFix();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scopFix?.n, cur, !!prog.data, !!form]);

  if (!cur) return <NeedSession />;

  const saveFile = async () => {
    const ok = await ask({ title: `Save ${FILE[tab]}?`, body: <p>You are the human owner of this file. The previous version is kept in <code>scope/.history/</code>.</p>, ok: "Save file" });
    if (!ok) return;
    try { await api(`/api/sessions/${cur}/scope/${tab}`, { method: "PUT", body: { text: txt[tab] } }); flash("Saved. The old version is in scope/.history/."); qc.invalidateQueries({ queryKey: ["t", cur] }); }
    catch (e: any) { flash(e.message, true); }
  };
  const saveForm = async () => {
    if (!form || !loaded) return;
    const L = prog.data?.labels || {};
    const ok = await ask({
      title: `Save ${changed.length} change${changed.length === 1 ? "" : "s"} to program.md?`,
      body: <div className="col">
        <table className="t"><tbody>{changed.map((k) => (
          <tr key={k}><td className="amber">{L[k] || k}</td><td className="muted">{show(k, loaded.values[k])}</td><td>→</td><td>{show(k, fromForm(form, k))}</td></tr>))}</tbody></table>
        <p className="prose" style={{ margin: 0 }}>Only these lines of <code>program.md</code> change, and its change log gets a line. The previous version is kept in <code>scope/.history/</code>. req, scope-check, the pipelines and agents read the new values from their next request.</p>
      </div>,
      ok: "Save program.md",
    });
    if (!ok) return;
    const vals = Object.fromEntries(changed.map((k) => [k, fromForm(form, k)]));
    try {
      const x = await api(`/api/sessions/${cur}/program`, { method: "PUT", body: { base: loaded.hash, values: vals } });
      setLoaded({ values: { ...loaded.values, ...vals }, hash: x.hash });
      flash(x.changed.length ? `Saved ${x.changed.join(", ")}. The old program.md is in scope/.history/.` : "Nothing changed: the file already says that.");
      qc.invalidateQueries({ queryKey: ["t", cur] });
    } catch (e: any) { flash(e.message, true); }
  };

  const c = v.data;
  const checks = prog.data?.checks || [];
  const fixes = checks.filter((x) => x.level !== "info");
  const info = checks.filter((x) => x.level === "info");
  const set = (k: string, val: any) => setForm((f) => ({ ...(f || {}), [k]: val }));
  const ch = prog.data?.choices || {};
  const stale = prog.data && loaded && formDirty && prog.data.hash !== loaded.hash;

  const sel = (k: string) => (
    <select className="in" ref={r(k)} value={form?.[k] ?? ""} onChange={(e) => set(k, e.target.value)}>
      {!(ch[k] || []).includes(form?.[k]) && <option value="">{form?.[k] || "not set"}</option>}
      {(ch[k] || []).map((o) => <option key={o} value={o}>{o}</option>)}
    </select>
  );
  const inp = (k: string, ph = "", type = "text") => (
    <input className="in" ref={r(k)} type={type} value={form?.[k] ?? ""} placeholder={ph} spellCheck={false} onChange={(e) => set(k, e.target.value)} />
  );
  const area2 = (k: string, rows: number, ph = "") => (
    <textarea className="in" ref={r(k)} rows={rows} value={form?.[k] ?? ""} placeholder={ph} spellCheck={false} onChange={(e) => set(k, e.target.value)} />
  );

  return (
    <div className="col scop" style={{ height: "100%" }}>
      <Err e={s.error || prog.error} />
      {c && <div className="row">
        <span className="tag link" onClick={() => jump({ field: "status" })} title="Change the status">status <b className={c.status === "active" ? "green" : "red"}>{c.status}</b></span>
        <span className="tag link" onClick={() => jump({ field: "max_tier" })} title="Change the max autonomous tier">tier <b>{c.max_tier}</b></span>
        <span className="tag link" onClick={() => jump({ field: "rate_limit" })} title="Change the rate limit">rate <b>{c.rate}</b> req/s ({c.rate_source})</span>
        <span className="tag link" onClick={() => jump({ field: "headers" })} title="Change the required headers">headers <b>{Object.keys(c.headers).length ? Object.entries(c.headers).map(([k, x]) => `${k}: ${x}`).join(", ") : "none"}</b></span>
        <span className="tag link" onClick={() => jump({ field: "evasion" })} title="Change whether anti-bot evasion is allowed">evasion <b className={c.evasion ? "amber" : ""}>{c.evasion ? "yes" : "no"}</b></span>
        <span className="tag link" onClick={() => jump({ tab: "in" })} title="Edit the scope lists">rules <b>{c.in_rules}</b> in · <b>{c.out_rules}</b> out</span>
      </div>}

      {prog.data && <div className="checks">
        {fixes.map((x) => <Line key={x.id} x={x} jump={jump} />)}
        {notes && info.map((x) => <Line key={x.id} x={x} jump={jump} />)}
        <div className="row">
          {!fixes.length && <span className="green">Nothing to fix: req, scope-check and the pipelines read what the form shows.</span>}
          {info.length > 0 && <button className="btn sm ghost" onClick={() => setNotes(!notes)}>{notes ? "Hide" : "Show"} {info.length} note{info.length === 1 ? "" : "s"} (defaults and template text)</button>}
        </div>
      </div>}

      <div className="scop-grid">
        <div className="col scop-left">
          <Tabs tabs={[["form", <>Program{formDirty ? " ●" : ""}</>], ["in", <>in-scope.txt{rawDirty("in") ? " ●" : ""}</>], ["out", <>out-of-scope.txt{rawDirty("out") ? " ●" : ""}</>],
                       ["program", <>program.md text{rawDirty("program") ? " ●" : ""}</>]]} on={tab} set={setTab} />
          {tab === "form" ? (
            !form ? <div className="muted">Reading program.md…</div> : <FormState.Provider value={{ hl, changed }}><div className="pform-wrap">
              {!prog.data?.exists && <div className="note">There's no program.md yet. Saving the form writes one.</div>}
              {stale && <div className="note red">program.md changed on disk while you were editing.
                <button className="btn sm" onClick={() => { setLoaded({ values: prog.data!.values, hash: prog.data!.hash }); setForm(toForm(prog.data!.values)); }}>Load the new version</button> (drops your edits), or save to get the conflict explained.</div>}
              <h3>Program{form.started && <span className="muted"> · started {form.started}</span>}</h3>
              <div className="pform">
                <F k="platform" label="Platform" hint="Empty: unknown">{inp("platform", "e.g. hackerone")}</F>
                <F k="program_url" label="Program URL" wide hint={form.program_url && !/^https?:\/\/\S+$/.test(form.program_url) ? <span className="red">Starts with https://</span> : undefined}>{inp("program_url", "e.g. https://hackerone.com/acme")}</F>
                <F k="status" label="Status" hint="Only active lets pipelines and agents run">{sel("status")}</F>
                <F k="type" label="Type">{sel("type")}</F>
                <F k="safe_harbor" label="Safe harbor">{sel("safe_harbor")}</F>
                <F k="rewards" label="Rewards" wide>
                  <span className="row" ref={r("rewards")} tabIndex={-1}>{REW.map(([rk, rl]) => (
                    <input key={rk} className="in" style={{ width: 96 }} placeholder={rl} title={rl} value={form.rewards?.[rk] ?? ""}
                      onChange={(e) => set("rewards", { ...form.rewards, [rk]: e.target.value })} />))}</span>
                </F>
              </div>

              <h3>Testing rules</h3>
              <div className="pform">
                <F k="rate_limit" label="Rate limit (req/s)" hint="Empty: agents use 5">{inp("rate_limit", "not stated", "number")}</F>
                <F k="user_agent" label="Required User-Agent" hint="Empty: none required">{inp("user_agent", "none required")}</F>
                <F k="headers" label="Required headers" wide hint={'One per line, "Name: value". req, the pipelines and agents add them to every request.'}>{area2("headers", 2, "none. e.g. X-Bug-Bounty: yourname")}</F>
                <F k="banned" label="Banned tests / tools" wide>{inp("banned", "none stated. e.g. no automated scanners on checkout")}</F>
                <F k="path_limits" label="Path-level scope limits" wide hint="scope-check only checks hosts: paths are yours to respect">{inp("path_limits", "none. e.g. only /api/v2/* on api.example.com")}</F>
                <label className={"chk wide" + (hl === "evasion" ? " hl-field" : "")}>
                  <input type="checkbox" ref={r("evasion")} checked={!!form.evasion} onChange={(e) => set("evasion", e.target.checked)} />
                  WAF / anti-bot evasion allowed by the program's rules{changed.includes("evasion") && <span className="yellow"> ●</span>}
                </label>
              </div>

              <h3>Agent autonomy</h3>
              <div className="pform">
                <F k="max_tier" label="Max autonomous tier" wide hint="T0: passive only, no packets to the target. T1: light active (DNS, probing, crawling, safe nuclei).">{sel("max_tier")}</F>
                <div className="wide col" style={{ gap: 2 }}>
                  <span className="amber">Standing approvals: T2 work agents may do without asking, within the rate limit</span>
                  {BOXES.map(([k, l]) => (
                    <label key={k} className={"chk" + (hl === k ? " hl-field" : "")}>
                      <input type="checkbox" ref={r(k)} checked={!!form[k]} onChange={(e) => set(k, e.target.checked)} />{l}{changed.includes(k) && <span className="yellow"> ●</span>}
                    </label>))}
                  <label className={"chk" + (hl === "approve_accounts" ? " hl-field" : "")}>
                    <input type="checkbox" ref={r("approve_accounts")} checked={!!form.approve_accounts} onChange={(e) => set("approve_accounts", e.target.checked)} />
                    Testing with test accounts (IDOR / authz){changed.includes("approve_accounts") && <span className="yellow"> ●</span>}
                  </label>
                </div>
                <F k="accounts_on" label="…on these features" wide hint={form.approve_accounts && !String(form.accounts_on || "").trim() ? <span className="red">Say which features, or untick it</span> : "The accounts themselves stay in .secrets/targets/, never here"}>{inp("accounts_on", "e.g. profile, invoices, team settings")}</F>
              </div>

              <h3>Rules of engagement</h3>
              <F k="rules" label={<span className="muted">Paste the program's rules verbatim.{form.rules_copied ? ` Copied ${form.rules_copied}.` : ""} Saving new text stamps today's date.</span>} wide>{area2("rules", 8)}</F>

              <h3>Known issues and focus</h3>
              <div className="pform">
                <F k="oos_types" label="Out-of-scope bug types / known issues" wide>{area2("oos_types", 3, "none. e.g. - clickjacking on static pages")}</F>
                <F k="focus" label="Focus areas" wide hint="New features, high-reward assets, what the program says it cares about">{area2("focus", 3)}</F>
              </div>

              <div className="savebar row">
                <button className="btn pri" disabled={!formDirty || rawDirty("program")} onClick={saveForm}>Save program.md</button>
                <button className="btn ghost" disabled={!formDirty} onClick={() => loaded && setForm(toForm(loaded.values))}>Undo changes</button>
                {formDirty && <span className="yellow">{changed.length} unsaved change{changed.length === 1 ? "" : "s"}</span>}
                {rawDirty("program") && <span className="red">The program.md text tab has unsaved edits: save or undo them first.</span>}
              </div>
            </div></FormState.Provider>
          ) : (
            <>
              <textarea ref={area} className="in" style={{ flex: 1, minHeight: 260, fontFamily: "inherit" }} value={txt[tab] ?? ""} onChange={(e) => setTxt({ ...txt, [tab]: e.target.value })} spellCheck={false} />
              <div className="row">
                <button className="btn pri" disabled={!rawDirty(tab) || (tab === "program" && formDirty)} onClick={saveFile}>Save file</button>
                {rawDirty(tab) && <span className="yellow">Unsaved changes</span>}
                {tab === "program" && formDirty && <span className="red">The Program tab has unsaved changes: save or undo them first.</span>}
                {tab !== "program" && <span className="soft">One per line: <code>example.com</code> · <code>*.example.com</code> (not the apex) · <code>192.0.2.10</code> · <code>198.51.100.0/24</code>{tab === "out" ? ". Out of scope always wins." : ""}</span>}
              </div>
            </>
          )}
        </div>
        <div className="col">
          <h3>Is it in scope?</h3>
          <textarea className="in" rows={6} value={probe} onChange={(e) => setProbe(e.target.value)} placeholder={"Hosts, URLs or IPs, separated by spaces or new lines.\napi.acme.com https://x.acme.com/login 10.0.0.1"} />
          <div><button className="btn go" onClick={() => test(probe)}>Check hosts</button></div>
          <table className="t"><tbody>
            {res.map((x) => <tr key={x.item}><td className={x.in ? "green" : "red"}>{x.in ? "IN " : "OUT"}</td><td>{x.item}</td><td className="muted">{x.why}</td></tr>)}
          </tbody></table>
          {res.some((x) => !x.in) && <div className="soft">To change that, edit <a href="#" onClick={(e) => { e.preventDefault(); jump({ tab: "in" }); }}>in-scope.txt</a> or <a href="#" onClick={(e) => { e.preventDefault(); jump({ tab: "out" }); }}>out-of-scope.txt</a>, then check again.</div>}
        </div>
      </div>
    </div>
  );
}

/** What F needs from the form: the field being pointed at, and the fields with unsaved edits. */
const FormState = createContext<{ hl: string | null; changed: string[] }>({ hl: null, changed: [] });

/** One labelled control of the form. `k` is the program.md field, so a "Fix" button can find it. Defined out here,
 *  not inside the screen: a component made during render would be a new type each time and lose the input's focus. */
function F({ k, label, hint, wide, children }: { k: string; label: ReactNode; hint?: ReactNode; wide?: boolean; children: ReactNode }) {
  const { hl, changed } = useContext(FormState);
  const ed = changed.includes(k);
  return (
    <label className={"f" + (wide ? " wide" : "") + (hl === k ? " hl-field" : "")}>
      <span>{label}{ed && <span className="yellow"> ●</span>}</span>{children}{hint && <span className="hint">{hint}</span>}
    </label>
  );
}

function Line({ x, jump }: { x: Check; jump: (f: { field?: string | null }) => void }) {
  return (
    <div className={"check " + x.level}>
      <span className="lv">{x.level === "red" ? "FIX" : x.level === "yellow" ? "ADD" : "NOTE"}</span>
      <span className="tx">{x.text}</span>
      {x.field && <button className="btn sm" onClick={() => jump({ field: x.field })}>Fix</button>}
    </div>
  );
}
