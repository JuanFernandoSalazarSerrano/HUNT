import { useEffect, useMemo, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api, enc } from "../api";
import { MdView } from "../md";
import { fixFor, FreeroamModal, useHunt } from "../ui";

const STEPS = ["Program", "Details", "Rules", "Scope", "Testing rules", "Autonomy", "Test accounts", "Notes", "Review & create"];
const EMPTY = {
  name: "", platform: "", program_url: "", type: "public", rewards: { crit: "", high: "", med: "", low: "" }, safe_harbor: "yes",
  rules: "", in_scope: "", out_scope: "", rate_limit: "", headers: "", user_agent: "", banned: "", path_limits: "", evasion: false,
  max_tier: "T1", approve_fuzz: false, approve_parambf: false, approve_nuclei_full: false, approve_ports_full: false, approve_accounts: "",
  accA_user: "", accA_pass: "", accB_user: "", accB_pass: "", oos_types: "", focus: "",
};
const lines = (s: string) => s.split("\n").map((x) => x.trim()).filter(Boolean);
const slugify = (s: string) => s.toLowerCase().replace(/[^a-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 63);

function payload(f: typeof EMPTY) {
  return {
    name: f.name, platform: f.platform || "unknown", program_url: f.program_url, type: f.type, rewards: f.rewards, safe_harbor: f.safe_harbor,
    rules: f.rules, in_scope: lines(f.in_scope), out_scope: lines(f.out_scope), rate_limit: f.rate_limit ? Number(f.rate_limit) : null,
    headers: lines(f.headers), user_agent: f.user_agent, banned: f.banned, path_limits: f.path_limits, evasion: f.evasion,
    max_tier: f.max_tier, approve_fuzz: f.approve_fuzz, approve_parambf: f.approve_parambf, approve_nuclei_full: f.approve_nuclei_full,
    approve_ports_full: f.approve_ports_full, approve_accounts: f.approve_accounts,
    accounts: [{ label: "A", user: f.accA_user, password: f.accA_pass }, { label: "B", user: f.accB_user, password: f.accB_pass }],
    oos_types: f.oos_types, focus: f.focus,
  };
}

export default function Wizard() {
  const { setCur, go, flash, ask, fix } = useHunt();
  const qc = useQueryClient();
  const [f, setF] = useState(() => { try { const d = sessionStorage.getItem("hunt.wizard"); return d ? { ...EMPTY, ...JSON.parse(d), accA_pass: "", accB_pass: "" } : EMPTY; } catch { return EMPTY; } });
  const [step, setStep] = useState(0);
  const [q, setQ] = useState("");
  const [hits, setHits] = useState<any[]>([]);
  const [picked, setPicked] = useState<any>(null);
  const [freeOpen, setFreeOpen] = useState(false);
  const [sel, setSel] = useState<Record<string, boolean>>({});
  const [preview, setPreview] = useState<any>(null);
  const [result, setResult] = useState<any>(null);
  const [busy, setBusy] = useState(false);
  const set = (k: string, v: any) => setF((x: any) => ({ ...x, [k]: v }));

  // keep a draft (without passwords) if the tab reloads
  useEffect(() => { try { const { accA_pass, accB_pass, ...rest } = f as any; sessionStorage.setItem("hunt.wizard", JSON.stringify(rest)); } catch { /* */ } }, [f]);
  useEffect(() => {
    if (q.trim().length < 2) { setHits([]); return; }
    const t = setTimeout(() => api(`/api/programs?q=${enc(q)}`).then(setHits).catch(() => setHits([])), 200);
    return () => clearTimeout(t);
  }, [q]);
  useEffect(() => {
    if (step !== 8) return;
    api("/api/sessions/preview", { body: { ...payload(f), name: f.name || "preview" } }).then(setPreview).catch((e) => setPreview({ errors: [e.message], program: "" }));
  }, [step, f]);

  const pick = (p: any) => {
    setPicked(p); setHits([]); setQ(p.name);
    setF((x: any) => ({ ...x, name: x.name || p.slug, platform: x.platform || p.platform, program_url: x.program_url || p.url }));
  };
  const addDomains = () => {
    const ds = Object.keys(sel).filter((d) => sel[d]);
    const add = ds.flatMap((d) => [d, `*.${d}`]);
    set("in_scope", [...lines(f.in_scope), ...add.filter((a) => !lines(f.in_scope).includes(a))].join("\n"));
    setSel({});
  };
  const nameOk = /^[a-z0-9][a-z0-9._-]{0,62}$/.test(f.name);
  const scopeN = lines(f.in_scope).filter((l) => !l.startsWith("#")).length;
  const accounts = [f.accA_user, f.accB_user].filter(Boolean).length;
  const create = async () => {
    setBusy(true);
    try {
      const r = await api("/api/sessions", { body: payload(f) });
      setResult(r);
      try { sessionStorage.removeItem("hunt.wizard"); } catch { /* */ }
      qc.invalidateQueries({ queryKey: ["sessions"] });
      flash(`session ${r.name} created in ${r.path}`);
    } catch (e: any) { flash(e.message, true); setResult({ error: e.message }); }
    setBusy(false);
  };

  const domains: string[] = useMemo(() => picked?.domains || [], [picked]);

  if (result?.name) {
    const c = result.check;
    return (
      <div className="col" style={{ maxWidth: 900 }}>
        <h3>Session {result.name} created</h3>
        <div className="note green">Folder: {result.path}<br />Symlink: 50-targets/{result.name} → it. Test accounts went to <code>.secrets/targets/{result.name}.env</code> (chmod 600, never shown again; replace them in SCOP).</div>
        <h3>What the guardrails read back</h3>
        <pre>{`status ${c.status} · max tier ${c.max_tier} · rate ${c.rate} req/s (${c.rate_source}) · evasion ${c.evasion ? "yes" : "no"}
headers ${JSON.stringify(c.headers)} · UA ${c.user_agent || "-"}
scope rules: ${c.in_rules} in · ${c.out_rules} out`}</pre>
        {c.problems.length ? <div className="note red">Problems: {c.problems.join("; ")}. <button className="btn sm" onClick={() => { setCur(result.name); fix(fixFor(c.problems.join(" ")) || { tab: "form" }); }}>Fix in SCOP</button></div> : <div className="note green">Round-trip OK: req, scope-check and the pipelines read exactly what you typed.</div>}
        <h3>First moves (free, 0 tokens)</h3>
        <div className="row">
          <button className="btn go" onClick={async () => { setCur(result.name); try { await api(`/api/sessions/${result.name}/run`, { body: { name: "recon-passive", flags: [], tunables: {} } }); } catch (e: any) { flash(e.message, true); } go("RECN"); }}>Run passive recon</button>
          <button className="btn" onClick={() => { setCur(result.name); go("SCOP"); }}>Review scope first</button>
          <button className="btn" onClick={() => { setCur(result.name); go("HOME"); }}>Open HOME</button>
        </div>
      </div>
    );
  }

  const Nav = () => (
    <div className="row" style={{ marginTop: 12 }}>
      {step > 0 && <button className="btn" onClick={() => setStep(step - 1)}>Back</button>}
      {step < 8 && <button className="btn pri" onClick={() => setStep(step + 1)}>Next</button>}
      <span className="sp" />
      <button className="btn" onClick={async () => { if (await ask({ title: "Discard this wizard draft?", body: <p>Every answer on every step is cleared. Nothing has been saved to disk yet.</p>, ok: "Clear answers", danger: true })) { setF(EMPTY); setPicked(null); setStep(0); } }}>Clear answers</button>
      <button className="btn ghost" onClick={() => go("HOME")}>Close</button>
      {freeOpen && <FreeroamModal onClose={() => setFreeOpen(false)} onCreated={(name) => { setFreeOpen(false); setCur(name); flash(`Freeroam session ${name} started. Go.`); go("HOME"); }} />}
    </div>
  );

  return (
    <div className="wiz">
      <div className="steps">
        {STEPS.map((s, i) => <div key={s} className={"step" + (i === step ? " on" : i < step ? " done" : "")} onClick={() => setStep(i)}><span className="i">{i < step ? "✓" : i + 1}</span><span>{s}</span></div>)}
        <div className="muted" style={{ marginTop: 12, fontSize: 11 }}>Answers become <b>program.md</b>, <b>scope/</b> and <b>.secrets</b>, in the exact format req, scope-check and the pipelines read.</div>
      </div>
      <div className="body col">
        {step === 0 && <>
          <div className="free-box">
            <div>
              <b>No program? Freeroam.</b>
              <p className="muted" style={{ margin: "2px 0 0" }}>A lab or CTF: name it, go. Every host in scope, no approvals, no rate limit (AGENTS.md §13). Not for bug-bounty programs.</p>
            </div>
            <button type="button" className="btn pri" onClick={() => setFreeOpen(true)}>Freeroam</button>
          </div>
          <h3 className="ask">Which program?</h3>
          <label className="f">Search the Chaos program list (~/Desktop/chaos-bugbounty-list.json)
            <input className="in" autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder="e.g. shopify" />
          </label>
          {hits.length > 0 && <div className="ac">{hits.map((h) => <div key={h.name + h.url} onClick={() => pick(h)}>{h.name} <span className="muted">{h.platform || "unknown platform"}, {h.domains.length} domains {h.bounty ? ", pays bounties" : ", VDP"}</span></div>)}</div>}
          <label className="f">Session name (folder: ~/Desktop/Hunts/&lt;name&gt;)
            <input className="in" value={f.name} onChange={(e) => set("name", slugify(e.target.value))} placeholder="acme" />
          </label>
          {!nameOk && f.name && <div className="red">lowercase a-z 0-9 . _ - only</div>}
          {picked && <>
            <h3>Domains listed for {picked.name}</h3>
            <div className="note red">The Chaos list is <b>not</b> the program's scope. Tick only what the program page says is in scope.</div>
            <div className="sugg">
              {domains.map((d) => <label key={d} className="chk"><input type="checkbox" checked={!!sel[d]} onChange={(e) => setSel({ ...sel, [d]: e.target.checked })} />{d}</label>)}
              {!domains.length && <span className="muted">no domains listed</span>}
            </div>
            <div className="row"><button className="btn" disabled={!Object.values(sel).some(Boolean)} onClick={addDomains}>add ticked as domain + *.domain to in-scope</button></div>
          </>}
        </>}
        {step === 1 && <>
          <h3 className="ask">Program details</h3>
          <div className="grid2">
            <label className="f">Platform<input className="in" value={f.platform} onChange={(e) => set("platform", e.target.value.replace(/[^A-Za-z0-9._-]/g, ""))} placeholder="hackerone" /></label>
            <label className="f">Program URL<input className="in" value={f.program_url} onChange={(e) => set("program_url", e.target.value)} /></label>
            <label className="f">Type<select className="in" value={f.type} onChange={(e) => set("type", e.target.value)}><option>public</option><option>private</option><option>VDP</option></select></label>
            <label className="f">Safe harbor<select className="in" value={f.safe_harbor} onChange={(e) => set("safe_harbor", e.target.value)}><option>yes</option><option>no</option><option>unknown</option></select></label>
          </div>
          <h3>Rewards</h3>
          <div className="row">{["crit", "high", "med", "low"].map((k) => (
            <label key={k} className="f">{k}<input className="in" style={{ width: 110 }} value={(f.rewards as any)[k]} onChange={(e) => set("rewards", { ...f.rewards, [k]: e.target.value })} placeholder="$" /></label>
          ))}</div>
        </>}
        {step === 2 && <>
          <h3 className="ask">Rules of engagement</h3>
          <label className="f">Paste the program rules verbatim (dated automatically)
            <textarea className="in" rows={18} value={f.rules} onChange={(e) => set("rules", e.target.value)} />
          </label>
        </>}
        {step === 3 && <>
          <h3 className="ask">Scope</h3>
          <div className="muted">One per line: <code>example.com</code> · <code>*.example.com</code> (doesn't include the apex) · <code>192.0.2.10</code> · <code>198.51.100.0/24</code>. Out-of-scope always wins.</div>
          <div className="grid2">
            <label className="f">In scope ({scopeN})<textarea className="in" rows={14} value={f.in_scope} onChange={(e) => set("in_scope", e.target.value)} /></label>
            <label className="f">Out of scope ({lines(f.out_scope).length})<textarea className="in" rows={14} value={f.out_scope} onChange={(e) => set("out_scope", e.target.value)} placeholder={"third-party CDNs, status pages,\nexplicit exclusions…"} /></label>
          </div>
        </>}
        {step === 4 && <>
          <h3 className="ask">Testing requirements</h3>
          <div className="grid2">
            <label className="f">Rate limit (req/s, empty = 5)<input className="in" type="number" min="0.1" step="0.1" value={f.rate_limit} onChange={(e) => set("rate_limit", e.target.value)} /></label>
            <label className="f">Required User-Agent (empty = none)<input className="in" value={f.user_agent} onChange={(e) => set("user_agent", e.target.value)} /></label>
          </div>
          <label className="f">Required headers, one per line "Name: value"<textarea className="in" rows={3} value={f.headers} onChange={(e) => set("headers", e.target.value)} placeholder="X-Bug-Bounty: yourname" /></label>
          <label className="f">Banned tests / tools<input className="in" value={f.banned} onChange={(e) => set("banned", e.target.value)} placeholder="no automated scanners on checkout, no DoS…" /></label>
          <label className="f">Path-level scope limits<input className="in" value={f.path_limits} onChange={(e) => set("path_limits", e.target.value)} placeholder="only /api/v2/* on api.example.com" /></label>
          <label className="chk"><input type="checkbox" checked={f.evasion} onChange={(e) => set("evasion", e.target.checked)} />WAF / anti-bot evasion allowed by the program rules (default no)</label>
        </>}
        {step === 5 && <>
          <h3 className="ask">Agent autonomy</h3>
          <label className="f">Max autonomous tier
            <select className="in" value={f.max_tier} onChange={(e) => set("max_tier", e.target.value)} style={{ width: 380 }}>
              <option value="T0">T0: passive only (no packets to the target)</option>
              <option value="T1">T1: light active (DNS, probing, crawling, safe nuclei)</option>
            </select>
          </label>
          <h3>Standing approvals (T2 pre-approved for this program)</h3>
          {([["approve_fuzz", "content fuzzing (ffuf / feroxbuster): not needed, content discovery is T1 now"], ["approve_parambf", "parameter brute force (arjun / x8)"],
             ["approve_nuclei_full", "full nuclei run (excluding dos,intrusive,fuzz)"], ["approve_ports_full", "full port range scan"]] as const).map(([k, l]) => (
            <label key={k} className="chk"><input type="checkbox" checked={(f as any)[k]} onChange={(e) => set(k, e.target.checked)} />{l}</label>
          ))}
          <label className="f">Testing with test accounts (IDOR / authz) on these features (empty = not approved)<input className="in" value={f.approve_accounts} onChange={(e) => set("approve_accounts", e.target.value)} /></label>
        </>}
        {step === 6 && <>
          <h3 className="ask">Test accounts</h3>
          <div className="note">Written to <code>.secrets/targets/{f.name || "<name>"}.env</code> (chmod 600). The terminal never shows them again, and agents load them only into env vars. Optional: you can add or replace them later in SCOP's Program tab.</div>
          {(["A", "B"] as const).map((a) => (
            <div key={a} className="grid2">
              <label className="f">Account {a} {a === "A" ? "(attacker)" : "(victim)"} user<input className="in" autoComplete="off" value={(f as any)[`acc${a}_user`]} onChange={(e) => set(`acc${a}_user`, e.target.value)} /></label>
              <label className="f">Account {a} password<input className="in" type="password" autoComplete="new-password" value={(f as any)[`acc${a}_pass`]} onChange={(e) => set(`acc${a}_pass`, e.target.value)} /></label>
            </div>
          ))}
        </>}
        {step === 7 && <>
          <h3 className="ask">Known issues & focus</h3>
          <label className="f">Out-of-scope vulnerability types / known issues<textarea className="in" rows={6} value={f.oos_types} onChange={(e) => set("oos_types", e.target.value)} /></label>
          <label className="f">Focus areas (new features, high-reward assets)<textarea className="in" rows={5} value={f.focus} onChange={(e) => set("focus", e.target.value)} /></label>
        </>}
        {step === 8 && <>
          <h3 className="ask">Review</h3>
          <div className="row">
            <span className="tag">name <b className={nameOk ? "green" : "red"}>{f.name || "?"}</b></span>
            <span className="tag">in-scope <b className={scopeN ? "green" : "yellow"}>{scopeN}</b></span>
            <span className="tag">out <b>{lines(f.out_scope).length}</b></span>
            <span className="tag">rate <b>{f.rate_limit || "5 (default)"}</b></span>
            <span className="tag">tier <b>{f.max_tier}</b></span>
            <span className="tag">accounts <b>{accounts}</b></span>
          </div>
          {preview?.errors?.length > 0 && <div className="note red">{preview.errors.join(". ")}</div>}
          {!nameOk && <div className="note red">Set a valid session name in step 1.</div>}
          {!scopeN && <div className="note">No in-scope host yet. You can create the session now and add them later in SCOP: until then scope-check refuses every request, so no pipeline or agent runs.</div>}
          <div style={{ border: "1px solid var(--rule)", padding: 8, maxHeight: 420, overflow: "auto" }}>
            {preview?.program ? <MdView text={preview.program} /> : <span className="muted">…</span>}
          </div>
          <div className="row">
            <button className="btn go" disabled={busy || !nameOk || preview?.errors?.length > 0} onClick={create}>{busy ? "Creating…" : "Create session"}</button>
            {result?.error && <span className="red">{result.error}</span>}
          </div>
        </>}
        <Nav />
      </div>
    </div>
  );
}
