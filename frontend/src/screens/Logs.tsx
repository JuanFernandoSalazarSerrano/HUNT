import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { ago, api, enc, hhmm } from "../api";
import { NeedSession, Tabs, useHunt, useT } from "../ui";

export default function Logs() {
  const { cur } = useHunt();
  const [tab, setTab] = useState("actions");
  const [file, setFile] = useState<string | null>(null);
  const d = useT<any>(cur, "logs", `/api/sessions/${cur}/logs/${tab}?n=800`, [tab]);
  const f = useQuery({ queryKey: ["t", cur, "file", file], queryFn: () => api(`/api/sessions/${cur}/file?path=${enc(file!)}`), enabled: !!file });
  if (!cur) return <NeedSession />;
  const rows: any[] = d.data?.rows || [];
  return (
    <div className="col" style={{ height: "100%" }}>
      <Tabs tabs={[["actions", "agent-actions.log"], ["blocks", "blocks"], ["pipelines", "pipeline logs"], ["jobs", "terminal jobs"]]} on={tab} set={(t) => { setTab(t); setFile(null); }} />
      <div style={{ flex: 1, overflow: "auto", minHeight: 0 }}>
        {tab === "actions" && <div className="log">{rows.map((l, i) => {
          const p = String(l).split(" | ");
          return <div key={i} className="l"><span className="muted">{p[0]?.slice(5, 19)}</span> <span className="amber">{p[1]?.replace("agent=", "")}</span> <span className={p[2]?.includes("T2") ? "red" : "muted"}>{p[2]?.replace("tier=", "")}</span> {p.slice(4).join(" | ")}</div>;
        })}{!rows.length && <span className="muted">no commands sent to this target yet</span>}</div>}
        {tab === "blocks" && <table className="t"><thead><tr><th>when</th><th>vendor</th><th>kind</th><th>url</th><th>agent</th></tr></thead><tbody>
          {rows.map((b, i) => <tr key={i}><td className="muted">{String(b.ts || b.time || "").slice(5, 19)}</td><td className="red">{b.vendor}</td><td>{b.kind}</td><td className="cyan">{b.url}</td><td className="muted">{b.agent}</td></tr>)}
          {!rows.length && <tr><td colSpan={5} className="muted">no anti-bot blocks recorded</td></tr>}</tbody></table>}
        {tab === "pipelines" && (file
          ? <><button className="btn sm" onClick={() => setFile(null)}>◀ back</button> <span className="muted">{file}</span><pre style={{ fontSize: 12, marginTop: 6 }}>{f.data?.text || "…"}</pre></>
          : <table className="t"><tbody>{rows.map((r) => <tr key={r.file} style={{ cursor: "pointer" }} onClick={() => setFile(`logs/${r.file}`)}><td className="cyan">{r.file}</td><td className="muted">{ago(r.mtime)} ago</td><td className="muted">{Math.round(r.size / 1024)} KB</td></tr>)}</tbody></table>)}
        {tab === "jobs" && <table className="t"><thead><tr><th>started</th><th>kind</th><th>job</th><th>rc</th><th>duration</th><th>cost</th></tr></thead><tbody>
          {rows.map((j, i) => <tr key={i}><td className="muted">{hhmm(j.started)}</td><td>{j.kind}</td><td className="amber">{j.label}</td><td className={j.rc === 0 ? "green" : "red"}>{j.rc}</td>
            <td>{j.ended ? Math.round(j.ended - j.started) + "s" : ""}</td><td>{j.meta?.cost_usd ? "$" + Number(j.meta.cost_usd).toFixed(3) : ""}</td></tr>)}
          {!rows.length && <tr><td colSpan={6} className="muted">no jobs run from the terminal yet</td></tr>}</tbody></table>}
      </div>
    </div>
  );
}
