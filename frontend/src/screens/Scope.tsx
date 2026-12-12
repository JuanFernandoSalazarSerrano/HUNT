import { createContext, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import { Err, NeedSession, Tabs, useHunt, useT } from "../ui";

type Check = { id: string; level: "red" | "yellow" | "info"; field: string | null; text: string; ignored?: boolean };
type Prog = { values: Record<string, any>; found: string[]; hash: string; exists: boolean; labels: Record<string, string>;
              choices: Record<string, string[]>; checks: Check[];
              ignored: Record<string, number>; ignorable: string[]; ignore_labels: Record<string, string>;
              accounts: Record<string, { user: boolean; pass: boolean }>; accounts_file: string; accounts_mode_ok: boolean };
type Acc = { user: string; password: string; remove: boolean };

/** The program.md fields the form edits (80-terminal/programmd.py FIELDS). */
const KEYS = ["platform", "program_url", "type", "status", "safe_harbor", "rewards", "rate_limit", "headers", "user_agent", "banned",
              "path_limits", "evasion", "max_tier", "approve_fuzz", "approve_parambf", "approve_nuclei_full", "approve_ports_full",
              "approve_accounts", "accounts_on", "rules", "oos_types", "focus"];
const BOXES: [string, string][] = [["approve_fuzz", "Content fuzzing (ffuf / feroxbuster): not needed, content discovery is T1 now"], ["approve_parambf", "Parameter brute force (arjun / x8)"],
  ["approve_nuclei_full", "Full nuclei run (never dos, intrusive, fuzz)"], ["approve_ports_full", "Full port range scan"]];
const FILE: Record<string, string> = { in: "in-scope.txt", out: "out-of-scope.txt", program: "program.md" };
const REW: [string, string][] = [["crit", "Critical"], ["high", "High"], ["med", "Medium"], ["low", "Low"]];
const ACCS: [string, string][] = [["A", "attacker"], ["B", "victim"]];
const NO_ACC: Record<string, Acc> = { A: { user: "", password: "", remove: false }, B: { user: "", password: "", remove: false } };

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
/** What a test-account change does, in words: never the values. */
const accWhat = (a: Acc) => (a.remove ? "removed" : [a.user && "new user", a.password && "new password"].filter(Boolean).join(" + "));
const accHave = (h?: { user: boolean; pass: boolean }) => (h?.user || h?.pass ? `user ${h.user ? "set" : "not set"}, password ${h.pass ? "set" : "not set"}` : "not set");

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
  const [acc, setAcc] = useState<Record<string, Acc>>(NO_ACC);
  const [notes, setNotes] = useState(false);
  const [showIg, setShowIg] = useState(false);
  const [hl, setHl] = useState<string | null>(null);
  const refs = useRef<Record<string, HTMLElement | null>>({});
  const area = useRef<HTMLTextAreaElement>(null);
  const r = (k: string) => (el: HTMLElement | null) => { refs.current[k] = el; };

  const changed = form && loaded ? KEYS.filter((k) => !same(fromForm(form, k), loaded.values[k])) : [];
  const accChanged = ACCS.map(([l]) => l).filter((l) => acc[l].user || acc[l].password || acc[l].remove);
  const formDirty = changed.length > 0 || accChanged.length > 0;
  const rawDirty = (k: string) => !!s.data && txt[k] !== undefined && txt[k] !== s.data[k];

  useEffect(() => { if (s.data) setTxt({ in: s.data.in, out: s.data.out, program: s.data.program }); }, [s.data]);
  // the file changed (saved here, edited by hand, another pane): reload the form unless you're in the middle of an edit
  useEffect(() => {
    if (prog.data && (!loaded || !changed.length)) { setLoaded({ values: prog.data.values, hash: prog.data.hash }); setForm(toForm(prog.data.values)); }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [prog.data]);
  const shownCur = useRef(cur);                  // another session: forget this one's form (not on first mount)
  useEffect(() => { if (shownCur.current !== cur) { shownCur.current = cur; setForm(null); setLoaded(null); setAcc(NO_ACC); setRes([]); } }, [cur]);

  const test = async (items: string) => {
    try { const x = await api(`/api/sessions/${cur}/scope/test`, { body: { items: items.split(/\s+/) } }); setRes(x.rows); }
    catch (e: any) { flash(e.message, true); }
  };

  /** Go to what an alert is about: a field of the form, a scope file, the tester, or the ignored list. */
  const jump = (f: { field?: string | null; tab?: string; probe?: string; ignored?: boolean }) => {
    if (f.probe) { setProbe(f.probe); test(f.probe); }
    if (f.ignored) setShowIg(true);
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

  const IL = prog.data?.ignore_labels || {};
  /** "Ignore for now": takes effect at once (it's HUNT's note in session.json, not a program.md change). */
  const ignore = async (item: string, on: boolean) => {
    try {
      await api(`/api/sessions/${cur}/program`, { method: "PUT", body: { ignore: { [item]: on } } });
      flash(on ? `${IL[item] || item}: ignored for now. No reminders here or on HOME; the guardrails don't change.` : `${IL[item] || item}: reminders are back.`);
      qc.invalidateQueries({ queryKey: ["t", cur] });
      qc.invalidateQueries({ queryKey: ["sessions"] });
    } catch (e: any) { flash(e.message, true); }
  };

  const saveFile = async () => {
    const ok = await ask({ title: `Save ${FILE[tab]}?`, body: <p>You are the human owner of this file. The previous version is kept in <code>scope/.history/</code>.</p>, ok: "Save file" });
    if (!ok) return;
    try { await api(`/api/sessions/${cur}/scope/${tab}`, { method: "PUT", body: { text: txt[tab] } }); flash("Saved. The old version is in scope/.history/."); qc.invalidateQueries({ queryKey: ["t", cur] }); }
    catch (e: any) { flash(e.message, true); }
  };
  const saveForm = async () => {
    if (!form || !loaded) return;
    const L = prog.data?.labels || {};
    const n = changed.length + accChanged.length;
    const ok = await ask({
      title: `Save ${n} change${n === 1 ? "" : "s"}?`,
      body: <div className="col">
        <table className="t"><tbody>
          {changed.map((k) => (
            <tr key={k}><td className="amber">{L[k] || k}</td><td className="muted">{show(k, loaded.values[k])}</td><td>→</td><td>{show(k, fromForm(form, k))}</td></tr>))}
          {accChanged.map((l) => (
            <tr key={l}><td className="amber">Test account {l}</td><td className="muted">{accHave(prog.data?.accounts?.[l])}</td><td>→</td><td>{accWhat(acc[l])}</td></tr>))}
        </tbody></table>
        {changed.length > 0 && <p className="prose" style={{ margin: 0 }}>Only these lines of <code>program.md</code> change, and its change log gets a line. The previous version is kept in <code>scope/.history/</code>. req, scope-check, the pipelines and agents read the new values from their next request.</p>}
        {accChanged.length > 0 && <p className="prose" style={{ margin: 0 }}>The accounts go to <code>{prog.data?.accounts_file}</code>, readable only by you. Only the lines of the accounts you changed are rewritten; HUNT never shows them.</p>}
      </div>,
      ok: "Save",
    });
    if (!ok) return;
    const vals = Object.fromEntries(changed.map((k) => [k, fromForm(form, k)]));
    const body: Record<string, any> = { base: loaded.hash, values: vals };
    if (accChanged.length) body.accounts = Object.fromEntries(accChanged.map((l) => [l, acc[l]]));
    try {
      const x = await api(`/api/sessions/${cur}/program`, { method: "PUT", body });
      setLoaded({ values: { ...loaded.values, ...vals }, hash: x.hash });
      setAcc(NO_ACC);
      const done = [...x.changed, ...x.accounts_done];
      flash(done.length ? `Saved ${done.join(", ")}.${x.changed.length ? " The old program.md is in scope/.history/." : ""}` : "Nothing changed: the file already says that.");
      qc.invalidateQueries({ queryKey: ["t", cur] });
    } catch (e: any) { flash(e.message, true); }
  };

  const c = v.data;
  const checks = prog.data?.checks || [];
  const freeroam = checks.some((x: any) => x.id === "freeroam");
  const live = checks.filter((x) => !x.ignored);
  const fixes = live.filter((x) => x.level !== "info");
  const info = live.filter((x) => x.level === "info");
  const igChecks = checks.filter((x) => x.ignored);
  const igItems = Object.keys(prog.data?.ignored || {});
  const igQuiet = igItems.filter((k) => !igChecks.some((x) => x.field === k));      // ignored, with nothing to say right now
  const can = (k: string | null) => !!k && !!prog.data?.ignorable?.includes(k);
  const set = (k: string, val: any) => setForm((f) => ({ ...(f || {}), [k]: val }));
  const setA = (l: string, k: keyof Acc, val: any) => setAcc((a) => ({ ...a, [l]: { ...a[l], [k]: val } }));
  const ch = prog.data?.choices || {};
  const stale = prog.data && loaded && changed.length > 0 && prog.data.hash !== loaded.hash;
  const state = { hl, changed, ignored: prog.data?.ignored || {}, ignorable: prog.data?.ignorable || [], toggle: ignore };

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
  const box = (k: string, label: ReactNode, mark = true) => (          // mark: outline it on "Fix" (no: its item already is)
    <label key={k} className={"chk" + (mark && hl === k ? " hl-field" : "")}>
      <input type="checkbox" ref={r(k)} checked={!!form?.[k]} onChange={(e) => set(k, e.target.checked)} />{label}{changed.includes(k) && <span className="yellow"> ●</span>}
    </label>
  );

  return (
    <FormState.Provider value={state}>
    <div className="col scop" style={{ height: "100%" }}>
      <Err e={s.error || prog.error} />
      {freeroam && <div className="note free-note">
        <b>Freeroam session (AGENTS.md §13).</b> Every host is in scope and payload tools need no approval — for your own
        labs and CTFs, not bug-bounty programs. <b>Still on:</b> STOP, <code>req</code> logging, and the out-of-scope
        fence. Add lab targets or fence a host off in the <b>in-scope.txt</b> / <b>out-of-scope.txt</b> tabs below; the
        catch-alls (<code>*</code>, <code>0.0.0.0/0</code>, <code>::/0</code>) keep everything else in scope.
      </div>}
      {c && <div className="row">
        <span className="tag link" onClick={() => jump({ field: "status" })} title="Change the status">status <b className={c.status === "active" ? "green" : "red"}>{c.status}</b></span>
        <span className="tag link" onClick={() => jump({ field: "max_tier" })} title="Change the max autonomous tier">tier <b>{c.max_tier}</b></span>
        <span className="tag link" onClick={() => jump({ field: "rate_limit" })} title="Change the rate limit">rate <b>{c.rate}</b> req/s ({c.rate_source})</span>
        <span className="tag link" onClick={() => jump({ field: "headers" })} title="Change the required headers">headers <b>{Object.keys(c.headers).length ? Object.entries(c.headers).map(([k, x]) => `${k}: ${x}`).join(", ") : "none"}</b></span>
        <span className="tag link" onClick={() => jump({ field: "evasion" })} title="Change whether anti-bot evasion is allowed">evasion <b className={c.evasion ? "amber" : ""}>{c.evasion ? "yes" : "no"}</b></span>
        <span className="tag link" onClick={() => jump({ tab: "in" })} title="Edit the scope lists">rules <b>{c.in_rules}</b> in · <b>{c.out_rules}</b> out</span>
      </div>}

      {prog.data && <div className="checks">
        {fixes.map((x) => <Line key={x.id} x={x} jump={jump} ignore={can(x.field) ? ignore : undefined} />)}
        {notes && info.map((x) => <Line key={x.id} x={x} jump={jump} ignore={can(x.field) ? ignore : undefined} />)}
        {showIg && <>
          {igChecks.map((x) => <Line key={x.id} x={x} jump={jump} ignore={ignore} />)}
          {igQuiet.length > 0 && <div className="check info"><span className="lv">IGN</span>
            <span className="tx">Also ignored for now, with nothing to report: {igQuiet.map((k, i) => (
              <span key={k}>{i ? ", " : ""}<a href="#" onClick={(e) => { e.preventDefault(); jump({ field: k }); }}>{IL[k] || k}</a></span>))}. Untick "Ignore for now" on it to get its reminders back.</span></div>}
        </>}
        <div className="row">
          {!fixes.length && <span className="green">Nothing {igItems.length ? "else " : ""}to fix: req, scope-check and the pipelines read what the form shows.</span>}
          {info.length > 0 && <button className="btn sm ghost" onClick={() => setNotes(!notes)}>{notes ? "Hide" : "Show"} {info.length} note{info.length === 1 ? "" : "s"} (defaults and template text)</button>}
          {igItems.length > 0 && <button className="btn sm ghost" onClick={() => setShowIg(!showIg)}>{showIg ? "Hide" : "Show"} {igItems.length} ignored for now</button>}
        </div>
      </div>}

      <div className="scop-grid">
        <div className="col scop-left">
          <Tabs tabs={[["form", <>Program{formDirty ? " ●" : ""}</>], ["in", <>in-scope.txt{rawDirty("in") ? " ●" : ""}</>], ["out", <>out-of-scope.txt{rawDirty("out") ? " ●" : ""}</>],
                       ["program", <>program.md text{rawDirty("program") ? " ●" : ""}</>]]} on={tab} set={setTab} />
          {tab === "form" ? (
            !form ? <div className="muted">Reading program.md…</div> : <div className="pform-wrap">
              {!prog.data?.exists && <div className="note">There's no program.md yet. Saving the form writes one.</div>}
              {stale && <div className="note red">program.md changed on disk while you were editing.
                <button className="btn sm" onClick={() => { setLoaded({ values: prog.data!.values, hash: prog.data!.hash }); setForm(toForm(prog.data!.values)); }}>Load the new version</button> (drops your edits), or save to get the conflict explained.</div>}
              <p className="soft" style={{ margin: 0 }}>Everything here is optional. Tick <b>Ignore for now</b> on what you don't want to fill in yet: it stops the reminders, here and on HOME, and never loosens a guardrail.</p>
              <h3>Program{form.started && <span className="muted"> · started {form.started}</span>}</h3>
              <div className="pform">
                <F k="platform" label="Platform" hint="Empty: unknown">{inp("platform", "e.g. hackerone")}</F>
                <F k="program_url" label="Program URL" wide hint={form.program_url && !/^https?:\/\/\S+$/.test(form.program_url) ? <span className="yellow">Not a link (https://…): it's saved as you typed it</span> : undefined}>{inp("program_url", "e.g. https://hackerone.com/acme")}</F>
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
                <F k="evasion" label="WAF / anti-bot evasion" wide hint="Only if the program's rules allow it. With no, req uses one Chrome fingerprint and asks you when blocked.">
                  {box("evasion", "Allowed by the program's rules", false)}
                </F>
              </div>

              <h3>Agent autonomy</h3>
              <div className="pform">
                <F k="max_tier" label="Max autonomous tier" wide hint="T0: passive only, no packets to the target. T1: light active (DNS, probing, crawling, safe nuclei).">{sel("max_tier")}</F>
                <F k="approvals" label="Standing approvals: T2 work agents may do without asking, within the rate limit" wide>
                  <span className="col" style={{ gap: 2 }} ref={r("approvals")} tabIndex={-1}>
                    {BOXES.map(([k, l]) => box(k, l))}
                    {box("approve_accounts", "Testing with test accounts (IDOR / authz)")}
                  </span>
                </F>
                <F k="accounts_on" label="…on these features" wide hint={form.approve_accounts && !String(form.accounts_on || "").trim() ? <span className="yellow">No feature named yet: agents can't use this approval until you name some</span> : "Which features the test-account approval covers"}>{inp("accounts_on", "e.g. profile, invoices, team settings")}</F>
                <F k="accounts" label="Test accounts" wide hint={<>In <code>{prog.data?.accounts_file}</code>, readable only by you. HUNT never shows them: type to add or replace, leave a box empty to keep what's there.</>}>
                  <span className="col" style={{ gap: 4 }}>
                    {ACCS.map(([l, role], i) => {
                      const h = prog.data?.accounts?.[l];
                      return (
                        <span key={l} className="row acc">
                          <span className="amber" style={{ width: 104 }}>{l} ({role})</span>
                          <span className="muted" style={{ width: 230 }}>{accHave(h)}{accChanged.includes(l) && <span className="yellow"> ●</span>}</span>
                          <input className="in" ref={i === 0 ? r("accounts") : undefined} autoComplete="off" spellCheck={false} disabled={acc[l].remove}
                            placeholder={h?.user ? "new user" : "user"} value={acc[l].user} onChange={(e) => setA(l, "user", e.target.value)} />
                          <input className="in" type="password" autoComplete="new-password" disabled={acc[l].remove}
                            placeholder={h?.pass ? "new password" : "password"} value={acc[l].password} onChange={(e) => setA(l, "password", e.target.value)} />
                          {(h?.user || h?.pass) && <label className="chk"><input type="checkbox" checked={acc[l].remove} onChange={(e) => setA(l, "remove", e.target.checked)} />Remove</label>}
                        </span>
                      );
                    })}
                  </span>
                </F>
              </div>

              <h3>Rules of engagement</h3>
              <F k="rules" label={<span className="muted">Paste the program's rules verbatim.{form.rules_copied ? ` Copied ${form.rules_copied}.` : ""} Saving new text stamps today's date.</span>} wide>{area2("rules", 8)}</F>

              <h3>Known issues and focus</h3>
              <div className="pform">
                <F k="oos_types" label="Out-of-scope bug types / known issues" wide>{area2("oos_types", 3, "none. e.g. - clickjacking on static pages")}</F>
                <F k="focus" label="Focus areas" wide hint="New features, high-reward assets, what the program says it cares about">{area2("focus", 3)}</F>
              </div>

              <div className="savebar row">
                <button className="btn pri" disabled={!formDirty || (changed.length > 0 && rawDirty("program"))} onClick={saveForm}>Save</button>
                <button className="btn ghost" disabled={!formDirty} onClick={() => { if (loaded) setForm(toForm(loaded.values)); setAcc(NO_ACC); }}>Undo changes</button>
                {formDirty && <span className="yellow">{changed.length + accChanged.length} unsaved change{changed.length + accChanged.length === 1 ? "" : "s"}</span>}
                {changed.length > 0 && rawDirty("program") && <span className="red">The program.md text tab has unsaved edits: save or undo them first.</span>}
              </div>
            </div>
          ) : (
            <>
              <textarea ref={area} className="in" style={{ flex: 1, minHeight: 260, fontFamily: "inherit" }} value={txt[tab] ?? ""} onChange={(e) => setTxt({ ...txt, [tab]: e.target.value })} spellCheck={false} />
              <div className="row">
                <button className="btn pri" disabled={!rawDirty(tab) || (tab === "program" && changed.length > 0)} onClick={saveFile}>Save file</button>
                {rawDirty(tab) && <span className="yellow">Unsaved changes</span>}
                {tab === "program" && changed.length > 0 && <span className="red">The Program tab has unsaved changes: save or undo them first.</span>}
                {tab !== "program" && <span className="soft">One per line: <code>example.com</code> · <code>*.example.com</code> (not the apex) · <code>192.0.2.10</code> · <code>198.51.100.0/24</code>{tab === "out" ? ". Out of scope always wins." : ""}</span>}
                {(tab === "in" || tab === "out") && can(tab) && <Ig item={tab} />}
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
    </FormState.Provider>
  );
}

/** What F needs from the screen: the field being pointed at, the fields with unsaved edits, and "Ignore for now". */
const FormState = createContext<{ hl: string | null; changed: string[]; ignored: Record<string, number>; ignorable: string[];
                                  toggle: (item: string, on: boolean) => void }>({ hl: null, changed: [], ignored: {}, ignorable: [], toggle: () => {} });

/** One item of the form. `k` is the program.md field (or item), so a "Fix" button can find it and "Ignore for now" can
 *  name it. Defined out here, not inside the screen: a component made during render would be a new type each time
 *  and lose the input's focus. A div, not a label: the "Ignore for now" box is a label of its own. */
function F({ k, label, hint, wide, children }: { k: string; label: ReactNode; hint?: ReactNode; wide?: boolean; children: ReactNode }) {
  const { hl, changed, ignored, ignorable } = useContext(FormState);
  const off = !!ignored[k];
  return (
    <div className={"f" + (wide ? " wide" : "") + (hl === k ? " hl-field" : "") + (off ? " ignored" : "")}>
      <span className="fh"><span>{label}{changed.includes(k) && <span className="yellow"> ●</span>}</span>{ignorable.includes(k) && <Ig item={k} />}</span>
      {children}
      {hint && <span className="hint">{hint}</span>}
      {off && <span className="hint">Ignored for now: no reminders about it here or on HOME. The guardrails don't change.</span>}
    </div>
  );
}

function Ig({ item }: { item: string }) {
  const { ignored, toggle } = useContext(FormState);
  return (
    <label className="ig" title="Stop the reminders about this until you untick it. Nothing else changes.">
      <input type="checkbox" checked={!!ignored[item]} onChange={(e) => toggle(item, e.target.checked)} />Ignore for now
    </label>
  );
}

function Line({ x, jump, ignore }: { x: Check; jump: (f: { field?: string | null }) => void; ignore?: (item: string, on: boolean) => void }) {
  return (
    <div className={"check " + x.level + (x.ignored ? " ignored" : "")}>
      <span className="lv">{x.ignored ? "IGN" : x.level === "red" ? "FIX" : x.level === "yellow" ? "ADD" : "NOTE"}</span>
      <span className="tx">{x.text}</span>
      {x.field && <button className="btn sm" onClick={() => jump({ field: x.field })}>Fix</button>}
      {ignore && x.field && <button className="btn sm ghost" onClick={() => ignore(x.field!, !x.ignored)}>{x.ignored ? "Stop ignoring" : "Ignore for now"}</button>}
    </div>
  );
}
