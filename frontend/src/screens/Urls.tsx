import { useEffect, useState } from "react";
import { enc } from "../api";
import { Err, NeedSession, Tabs, VList, useHunt, useT } from "../ui";

const KINDS: [string, string][] = [["endpoints", "JS endpoints"], ["params", "params"], ["urls", "urls"], ["unique-urls", "unique patterns"],
  ["subdomains", "subdomains"], ["resolved", "resolved"], ["cnames", "CNAMEs"], ["secret-leads", "secret leads"]];

export default function Urls() {
  const { cur, go, setReqUrl } = useHunt();
  const [kind, setKind] = useState("endpoints");
  const [q, setQ] = useState("");
  const [dq, setDq] = useState("");
  useEffect(() => { const t = setTimeout(() => setDq(q), 250); return () => clearTimeout(t); }, [q]);
  const d = useT<any>(cur, "list", `/api/sessions/${cur}/list/${kind}?q=${enc(dq)}&limit=20000`, [kind, dq]);
  if (!cur) return <NeedSession />;
  const rows = d.data?.rows || [];
  return (
    <div className="col" style={{ height: "100%" }}>
      <div className="row">
        <Tabs tabs={KINDS} on={kind} set={setKind} />
        <span className="sp" />
        <input className="in" placeholder="Filter" value={q} onChange={(e) => setQ(e.target.value)} style={{ width: 220 }} />
      </div>
      {kind === "secret-leads" && <div className="note red">These are unverified matches from SecretFinder. Never use them. If one looks real, write it up as a candidate (class: secret) for the validator.</div>}
      <div className="muted">{d.data ? `${d.data.matched} of ${d.data.total} shown from ${d.data.file || "(no file yet)"}` : "…"}{rows.length < (d.data?.matched || 0) ? `, first ${rows.length} listed` : ""}</div>
      <Err e={d.error} />
      <div style={{ flex: 1, minHeight: 0 }}>
        <VList rows={rows} cols={[
          { key: "new", label: "", w: "36px", render: (r: any) => r.new ? <span className="green">NEW</span> : "" },
          { key: "v", label: kind, w: "1fr", render: (r: any) => <span className={/^https?:/.test(r.v) ? "cyan" : ""}>{r.v}</span> },
        ]} onRow={(r: any) => { if (/^https?:\/\//.test(r.v)) { setReqUrl(r.v); go("REQ"); } }}
          empty={kind === "endpoints" || kind === "params" ? "Nothing yet. Run mapping on RECN (F3)." : "Nothing yet."} />
      </div>
    </div>
  );
}
