import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ago, api } from "../api";
import { JobLog, NeedSession, useGlobal, useHunt, useT } from "../ui";
import { PIPES } from "../pipes";

export default function Recon() {
  const { cur, flash, ask } = useHunt();
  const qc = useQueryClient();
  const g = useGlobal();
  const sum = useT<any>(cur, "summary", `/api/sessions/${cur}/summary`);
  const jobs = useQuery({ queryKey: ["t", cur, "jobs"], queryFn: () => api(`/api/jobs?target=${cur}`), enabled: !!cur, refetchInterval: 5000 });
  const [flags, setFlags] = useState<Record<string, boolean>>({});
  const [tun, setTun] = useState({ PROBE_PORTS: "", KATANA_DEPTH: "", STEP_TIMEOUT: "" });
  const [view, setView] = useState<string | null>(null);
  if (!cur) return <NeedSession />;
  const running = (g.data?.running || []).find((j: any) => j.target === cur);
  const shown = view || running?.id || jobs.data?.[0]?.id;
  const shownJob = (jobs.data || []).find((j: any) => j.id === shown);

  const run = async (p: (typeof PIPES)[number]) => {
    const fl = p.flags.filter((f) => flags[p.name + f]);
    if (fl.includes("--permute")) {
      const ok = await ask({ title: "Run with permutations?", body: <p>gotator can generate up to 200k names, which means much more DNS traffic (through public resolvers, not the target). Continue?</p>, ok: "Run with permutations" });
      if (!ok) return;
    }
    try {
      const j = await api(`/api/sessions/${cur}/run`, { body: { name: p.name, flags: fl, tunables: tun } });
      setView(j.id); flash(`Started ${j.label}.`);
      qc.invalidateQueries({ queryKey: ["state"] }); qc.invalidateQueries({ queryKey: ["t", cur, "jobs"] });
    } catch (e: any) { flash(e.message, true); }
  };
  const kill = async () => { if (running) { try { await api(`/api/jobs/${running.id}/kill`, { method: "POST" }); } catch (e: any) { flash(e.message, true); } } };

  return (
    <div className="col">
      {g.data?.stop && <div className="note red">STOP is on, so no pipeline can start. Release it in the status bar.</div>}
      <table className="t">
        <thead><tr><th>pipeline</th><th>tier</th><th>does</th><th>options</th><th></th></tr></thead>
        <tbody>
          {PIPES.map((p) => (
            <tr key={p.name}>
              <td className="amber">{p.name}</td><td>{p.tier}</td><td className="muted">{p.what}</td>
              <td>{p.flags.map((f) => <label key={f} className="chk" style={{ display: "inline-flex", marginRight: 8 }}><input type="checkbox" checked={!!flags[p.name + f]} onChange={(e) => setFlags({ ...flags, [p.name + f]: e.target.checked })} />{f}</label>)}</td>
              <td><button className="btn go sm" disabled={!!running || g.data?.stop} onClick={() => run(p)}>Run</button></td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="row">
        <span className="muted">tunables:</span>
        {Object.keys(tun).map((k) => <label key={k} className="row muted">{k}<input className="in" style={{ width: 120 }} value={(tun as any)[k]} placeholder={k === "PROBE_PORTS" ? "80,443,8080,8443" : k === "KATANA_DEPTH" ? "2" : "1800"} onChange={(e) => setTun({ ...tun, [k]: e.target.value })} /></label>)}
      </div>
      <h3 className="row">Job output {shownJob && <span className="muted">· {shownJob.label} · {shownJob.running ? "running" : `rc=${shownJob.rc}`} · {ago(shownJob.started)} ago</span>}
        <span className="sp" />{running && <button className="btn danger sm" onClick={kill}>Kill job</button>}</h3>
      {shown ? <JobLog key={shown} jobId={shown} height={300} onEnd={() => { qc.invalidateQueries({ queryKey: ["t", cur] }); qc.invalidateQueries({ queryKey: ["state"] }); }} />
             : <div className="muted">No job has run since the terminal started. Earlier runs are under LOGS, terminal jobs.</div>}
      {(jobs.data || []).length > 1 && <div className="row">{(jobs.data || []).slice(0, 10).map((j: any) => (
        <span key={j.id} className={"tab" + (j.id === shown ? " on" : "")} onClick={() => setView(j.id)}>{j.label} {j.running ? "▶" : j.rc === 0 ? "✓" : `✗${j.rc}`}</span>))}</div>}
      <h3>SUMMARY.md</h3>
      <pre className="muted" style={{ fontSize: 12 }}>{sum.data?.text || "No pipeline has run yet. Start with passive recon: it sends nothing to the target."}</pre>
    </div>
  );
}
