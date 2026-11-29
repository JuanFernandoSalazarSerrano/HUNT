import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import { Err, NeedSession, useHunt, useT } from "../ui";

const STATUSES = ["todo", "next", "doing", "done", "dropped"];

export default function Hunt() {
  const { cur, flash, go, setAgentPreset } = useHunt();
  const qc = useQueryClient();
  const d = useT<any>(cur, "hunt", `/api/sessions/${cur}/hunt`);
  const [rows, setRows] = useState<any[]>([]);
  const [dirty, setDirty] = useState(false);
  useEffect(() => { if (d.data && !dirty) setRows(d.data.rows); }, [d.data, dirty]);
  if (!cur) return <NeedSession />;
  const upd = (i: number, k: string, v: string) => { const r = [...rows]; r[i] = { ...r[i], [k]: v }; setRows(r); setDirty(true); };
  const mv = (i: number, dlt: number) => { const j = i + dlt; if (j < 0 || j >= rows.length) return; const r = [...rows]; [r[i], r[j]] = [r[j], r[i]]; setRows(r); setDirty(true); };
  const saveIt = async () => {
    try { await api(`/api/sessions/${cur}/hunt`, { method: "PUT", body: { rows } }); setDirty(false); flash("Hunt list saved to notes/attack-surface.md."); qc.invalidateQueries({ queryKey: ["t", cur, "hunt"] }); }
    catch (e: any) { flash(e.message, true); }
  };
  return (
    <div className="col">
      <div className="row">
        <span className="prose">Where to spend time, best first. The mapper proposes the order and you have the final say: hunters only run after you review it.</span>
        <span className="sp" />
        <button className="btn" onClick={() => { setRows([...rows, { asset: "", why: "", ideas: "", status: "todo" }]); setDirty(true); }}>Add row</button>
        <button className="btn pri" disabled={!dirty} onClick={saveIt}>{dirty ? "Save changes" : "Saved"}</button>
        {dirty && <button className="btn" onClick={() => { setDirty(false); setRows(d.data?.rows || []); }}>Discard changes</button>}
      </div>
      <Err e={d.error} />
      <table className="t">
        <thead><tr><th className="n">Rank</th><th>Asset or feature</th><th>Why it's interesting</th><th>Ideas to test</th><th>Status</th><th></th></tr></thead>
        <tbody>
          {rows.map((r, i) => (
            <tr key={i}>
              <td className="n amber">{i + 1}</td>
              <td><input className="in" style={{ width: "100%" }} value={r.asset} onChange={(e) => upd(i, "asset", e.target.value)} /></td>
              <td><input className="in" style={{ width: "100%" }} value={r.why} onChange={(e) => upd(i, "why", e.target.value)} /></td>
              <td><input className="in" style={{ width: "100%" }} value={r.ideas} onChange={(e) => upd(i, "ideas", e.target.value)} /></td>
              <td><select className="in" value={STATUSES.includes(r.status) ? r.status : "todo"} onChange={(e) => upd(i, "status", e.target.value)}>{STATUSES.map((s) => <option key={s}>{s}</option>)}</select></td>
              <td style={{ whiteSpace: "nowrap" }}>
                <button className="btn sm" aria-label="Move up" onClick={() => mv(i, -1)}>▲</button>
                <button className="btn sm" aria-label="Move down" onClick={() => mv(i, 1)}>▼</button>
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
