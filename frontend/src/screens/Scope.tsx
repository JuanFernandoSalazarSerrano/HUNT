import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import { Err, NeedSession, Tabs, useHunt, useT } from "../ui";

export default function Scope() {
  const { cur, flash, ask } = useHunt();
  const qc = useQueryClient();
  const s = useT<any>(cur, "scope", `/api/sessions/${cur}/scope`);
  const v = useT<any>(cur, "verify", `/api/sessions/${cur}/verify`);
  const [tab, setTab] = useState("in");
  const [txt, setTxt] = useState<Record<string, string>>({});
  const [probe, setProbe] = useState("");
  const [res, setRes] = useState<any[]>([]);
  useEffect(() => { if (s.data) setTxt({ in: s.data.in, out: s.data.out, program: s.data.program }); }, [s.data]);
  if (!cur) return <NeedSession />;
  const dirty = s.data && txt[tab] !== s.data[tab];
  const saveIt = async () => {
    const ok = await ask({ title: `Save ${tab === "program" ? "program.md" : tab === "in" ? "in-scope.txt" : "out-of-scope.txt"}?`, body: <p>You are the human owner of this file. The previous version is kept in <code>scope/.history/</code>.</p>, ok: "Save file" });
    if (!ok) return;
    try { await api(`/api/sessions/${cur}/scope/${tab}`, { method: "PUT", body: { text: txt[tab] } }); flash("Saved. The old version is in scope/.history/."); qc.invalidateQueries({ queryKey: ["t", cur] }); }
    catch (e: any) { flash(e.message, true); }
  };
  const test = async () => {
    try { const r = await api(`/api/sessions/${cur}/scope/test`, { body: { items: probe.split(/\s+/) } }); setRes(r.rows); }
    catch (e: any) { flash(e.message, true); }
  };
  const c = v.data;
  return (
    <div className="col" style={{ height: "100%" }}>
      <Err e={s.error} />
      {c && <div className="row">
        <span className="tag">status <b className={c.status === "active" ? "green" : "red"}>{c.status}</b></span>
        <span className="tag">tier <b>{c.max_tier}</b></span>
        <span className="tag">rate <b>{c.rate}</b> req/s ({c.rate_source})</span>
        <span className="tag">headers <b>{Object.keys(c.headers).length ? Object.entries(c.headers).map(([k, x]) => `${k}: ${x}`).join(", ") : "none"}</b></span>
        <span className="tag">evasion <b className={c.evasion ? "amber" : ""}>{c.evasion ? "yes" : "no"}</b></span>
        <span className="tag">rules <b>{c.in_rules}</b> in · <b>{c.out_rules}</b> out</span>
      </div>}
      <div className="grid2" style={{ flex: 1, minHeight: 0 }}>
        <div className="col" style={{ minHeight: 0 }}>
          <Tabs tabs={[["in", "in-scope.txt"], ["out", "out-of-scope.txt"], ["program", "program.md"]]} on={tab} set={setTab} />
          <textarea className="in" style={{ flex: 1, minHeight: 260, fontFamily: "inherit" }} value={txt[tab] ?? ""} onChange={(e) => setTxt({ ...txt, [tab]: e.target.value })} spellCheck={false} />
          <div className="row"><button className="btn pri" disabled={!dirty} onClick={saveIt}>Save file</button>{dirty && <span className="yellow">Unsaved changes</span>}</div>
        </div>
        <div className="col">
          <h3>Is it in scope?</h3>
          <textarea className="in" rows={6} value={probe} onChange={(e) => setProbe(e.target.value)} placeholder={"Hosts, URLs or IPs, separated by spaces or new lines.\napi.acme.com https://x.acme.com/login 10.0.0.1"} />
          <div><button className="btn go" onClick={test}>Check hosts</button></div>
          <table className="t"><tbody>
            {res.map((r) => <tr key={r.item}><td className={r.in ? "green" : "red"}>{r.in ? "IN " : "OUT"}</td><td>{r.item}</td><td className="muted">{r.why}</td></tr>)}
          </tbody></table>
        </div>
      </div>
    </div>
  );
}
