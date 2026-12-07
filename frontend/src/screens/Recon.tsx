import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ago, api } from "../api";
import { MdView } from "../md";
import { JobLog, NeedSession, useGlobal, useHunt, useT } from "../ui";
import { useFileViewer } from "../viewer";
import { usePipes, type Pipe } from "../pipes";

const HINT: Record<string, string> = { PROBE_PORTS: "80,443,8080,8443", KATANA_DEPTH: "2", STEP_TIMEOUT: "1800", FUZZ_WORDLIST: "SecLists common.txt", FUZZ_MAX_HOSTS: "5" };
const TIP: Record<string, string> = {
  FUZZ_WORDLIST: "content: the list ffuf tries. SecLists, /usr/share/wordlists, 20-resources/wordlists/ or this session's wordlists/. Empty = SecLists common.txt",
  FUZZ_MAX_HOSTS: "content: how many targets when recon/content/fuzz-targets.txt is empty (the most interesting live services first)",
  STEP_TIMEOUT: "Seconds one tool run may take before it's stopped (every pipeline)",
};

export default function Recon() {
  const { cur, flash, ask } = useHunt();
  const qc = useQueryClient();
  const g = useGlobal();
  const sum = useT<any>(cur, "summary", `/api/sessions/${cur}/summary`);
  const [openFile, viewer] = useFileViewer();
  const jobs = useQuery({ queryKey: ["t", cur, "jobs"], queryFn: () => api(`/api/jobs?target=${cur}`), enabled: !!cur, refetchInterval: 5000 });
  const [flags, setFlags] = useState<Record<string, boolean>>({});
  const [tun, setTun] = useState({ PROBE_PORTS: "", KATANA_DEPTH: "", STEP_TIMEOUT: "", FUZZ_WORDLIST: "", FUZZ_MAX_HOSTS: "" });
  const [view, setView] = useState<string | null>(null);
  const pq = usePipes();
  const hasContent = !!pq.data?.pipelines.some((p) => p.name === "content");
  const wl = useQuery<{ default: string; lists: { path: string; label: string; lines: number; default: boolean }[] }>({
    queryKey: ["t", cur, "wordlists"], queryFn: () => api(`/api/sessions/${cur}/wordlists`), enabled: !!cur && hasContent, staleTime: 60000 });
  const [edit, setEdit] = useState<{ text: string; base: string } | null>(null);
  if (!cur) return <NeedSession />;
  const PIPES = pq.data?.pipelines || [];
  const perr = pq.data?.errors || [];
  const saveConf = async () => {
    if (!edit) return;
    try {
      const r = await api<any>("/api/pipelines", { method: "PUT", body: { text: edit.text } });
      qc.setQueryData(["pipelines"], r); setEdit(null);
      flash(r.errors.length ? `pipelines.conf saved. ${r.errors.length} line${r.errors.length > 1 ? "s" : ""} can't be read: see below the table.` : "pipelines.conf saved. The old version is in 30-automation/pipelines/.history/.", r.errors.length > 0);
    } catch (e: any) { flash(e.message, true); }
  };
  const running = (g.data?.running || []).find((j: any) => j.target === cur);
  const shown = view || running?.id || jobs.data?.[0]?.id;
  const shownJob = (jobs.data || []).find((j: any) => j.id === shown);

  const run = async (p: Pipe) => {
    const fl = p.flags.filter((f) => flags[p.name + f]);
    if (fl.includes("--permute")) {
      const ok = await ask({ title: "Run with permutations?", body: <p>gotator can generate up to 200k names, which means much more DNS traffic (through public resolvers, not the target). Continue?</p>, ok: "Run with permutations" });
      if (!ok) return;
    }
    if (fl.includes("--ai")) {
      const ok = await ask({ title: "Ask Claude for more routes?", body: <>
        <p>For each target, Claude gets the paths HUNT already knows on it (ids shown as <code>{"{id}"}</code>, the host name as <code>{"{host}"}</code>), the paths the wordlist found with their status, and the technology names httpx saw. Never a host name, a page, a header or a cookie.</p>
        <p>It uses tokens from your Claude plan: one short call per target. If program.md limits sharing with third parties, HUNT skips this part and runs the rest. What was sent is saved in <code>recon/content/ai_*.sent.txt</code>.</p></>, ok: "Run with Claude's guesses" });
      if (!ok) return;
    }
    try {
      const j = await api(`/api/sessions/${cur}/run`, { body: { name: p.name, flags: fl, tunables: tun } });
      setView(j.id); flash(`Started ${j.label}.`);
      qc.invalidateQueries({ queryKey: ["state"] }); qc.invalidateQueries({ queryKey: ["t", cur, "jobs"] });
    } catch (e: any) { flash(e.message, true); }
  };
  // several hunters can run at once: kill the job on screen if it's running, else the first running one
  const kill = async () => { const k = shownJob?.running ? shownJob : running; if (k) { try { await api(`/api/jobs/${k.id}/kill`, { method: "POST" }); } catch (e: any) { flash(e.message, true); } } };

  return (
    <div className="col">
      {g.data?.stop && <div className="note red">STOP is on, so no pipeline can start. Release it in the status bar.</div>}
      <div className="row">
        <span className="soft clip" title="The pipelines HUNT may start. Yours to change: add, hide, reword. No rebuild.">From <code>{pq.data?.file || "30-automation/pipelines/pipelines.conf"}</code>, the list you control.</span>
        <span className="sp" />
        {!edit && <button className="btn sm" disabled={!pq.data} onClick={() => setEdit({ text: pq.data!.text, base: pq.data!.text })}>Edit pipelines</button>}
      </div>
      {edit && (
        <div className="col">
          <textarea className="in" style={{ minHeight: 240, fontSize: 12 }} value={edit.text} spellCheck={false} aria-label="pipelines.conf"
            onChange={(e) => setEdit({ ...edit, text: e.target.value })} />
          <div className="row">
            <button className="btn pri" disabled={edit.text === edit.base} onClick={saveConf}>Save pipelines.conf</button>
            <button className="btn ghost" onClick={() => setEdit(null)}>{edit.text === edit.base ? "Close" : "Discard changes"}</button>
            {pq.data && pq.data.text !== edit.base && <span className="red">Changed on disk since you opened it</span>}
            <span className="soft">One line per pipeline: <code>name | tier | label | options | what</code>. A <code>#</code> in front hides it. The script must be <code>30-automation/pipelines/&lt;name&gt;.sh</code>.</span>
          </div>
        </div>
      )}
      <table className="t">
        <thead><tr><th>pipeline</th><th>tier</th><th>does</th><th>options</th><th></th></tr></thead>
        <tbody>
          {PIPES.map((p) => (
            <tr key={p.name}>
              <td className="amber" style={{ whiteSpace: "nowrap" }} title={p.label}>{p.name}</td><td>{p.tier}</td><td className="muted">{p.what}</td>
              <td>{p.flags.map((f) => <label key={f} className="chk" style={{ display: "inline-flex", marginRight: 8 }}><input type="checkbox" checked={!!flags[p.name + f]} onChange={(e) => setFlags({ ...flags, [p.name + f]: e.target.checked })} />{f}</label>)}</td>
              <td>{p.exists ? <button className="btn go sm" disabled={!!running || g.data?.stop} onClick={() => run(p)}>Run</button>
                            : <span className="red" style={{ whiteSpace: "nowrap" }} title={`30-automation/pipelines/${p.name}.sh doesn't exist`}>no script</span>}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {pq.data && !PIPES.length && !perr.length && <div className="note">pipelines.conf lists no pipeline. Click Edit pipelines and add a line.</div>}
      {perr.map((e) => <div key={e.line} className="note red">{e.line ? `pipelines.conf line ${e.line}: ` : ""}{e.why}{e.text && <> · <code>{e.text}</code></>}. HUNT ignores this line until it's fixed.</div>)}
      <div className="row">
        <span className="muted">tunables:</span>
        {Object.keys(tun).filter((k) => hasContent || !k.startsWith("FUZZ_")).map((k) => <label key={k} className="row muted">{k}<input className="in" style={{ width: k === "FUZZ_WORDLIST" ? 300 : 120 }} value={(tun as any)[k]} placeholder={HINT[k]} title={TIP[k]} onChange={(e) => setTun({ ...tun, [k]: e.target.value })} /></label>)}
        {hasContent && (wl.data?.lists.length || 0) > 0 && (
          <select className="in" style={{ width: 200 }} aria-label="Pick a wordlist for FUZZ_WORDLIST" value="" title="Fills FUZZ_WORDLIST: SecLists, dirb, 20-resources/wordlists/ and this session's wordlists/ (where --learn and --ai save theirs)"
            onChange={(e) => setTun({ ...tun, FUZZ_WORDLIST: e.target.value === wl.data!.default ? "" : e.target.value })}>
            <option value="">Pick a wordlist…</option>
            {wl.data!.lists.map((l) => <option key={l.path} value={l.path}>{l.label} ({l.lines.toLocaleString()} lines){l.default ? " · default" : ""}</option>)}
          </select>)}
      </div>
      <h3 className="row">Job output {shownJob && <span className="muted">· {shownJob.label} · {shownJob.running ? "running" : `rc=${shownJob.rc}`} · {ago(shownJob.started)} ago</span>}
        <span className="sp" />{running && <button className="btn danger sm" onClick={kill}>Kill job</button>}</h3>
      {shown ? <JobLog key={shown} jobId={shown} height={300} onEnd={() => { qc.invalidateQueries({ queryKey: ["t", cur] }); qc.invalidateQueries({ queryKey: ["state"] }); }} />
             : <div className="muted">No job has run since the terminal started. Earlier runs are under LOGS, terminal jobs.</div>}
      {(jobs.data || []).length > 1 && <div className="row">{(jobs.data || []).slice(0, 10).map((j: any) => (
        <span key={j.id} className={"tab" + (j.id === shown ? " on" : "")} onClick={() => setView(j.id)}>{j.label} {j.running ? "▶" : j.rc === 0 ? "✓" : `✗${j.rc}`}</span>))}</div>}
      <h3>SUMMARY.md</h3>
      {sum.data?.text?.trim() ? <MdView text={sum.data.text} base={`50-targets/${cur}/SUMMARY.md`} file={openFile} />
                              : <div className="muted">No pipeline has run yet. Start with passive recon: it sends nothing to the target.</div>}
      {viewer}
    </div>
  );
}
