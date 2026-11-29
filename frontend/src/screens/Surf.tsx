import { useMemo, useState } from "react";
import { api, openExternal } from "../api";
import { Err, NeedSession, Sev, Status, Tabs, VList, useHunt, useT, type Col } from "../ui";

const CHIPS = ["ALL", "NEW", "2xx", "3xx", "4xx", "5xx", "403", "BLOCKED"];

export default function Surf() {
  const { cur, go, setReqUrl, flash, intel } = useHunt();
  const [tab, setTab] = useState("hosts");
  const [q, setQ] = useState("");
  const [chip, setChip] = useState("ALL");
  const h = useT<any>(cur, "hosts", `/api/sessions/${cur}/hosts`);
  const sc = useT<any>(cur, "scans", `/api/sessions/${cur}/scans`);
  const rows = useMemo(() => {
    let r: any[] = h.data?.rows || [];
    if (chip === "NEW") r = r.filter((x) => x.new);
    else if (chip === "BLOCKED") r = r.filter((x) => x.blocked);
    else if (chip === "403") r = r.filter((x) => x.status === 403);
    else if (/^\dxx$/.test(chip)) r = r.filter((x) => String(x.status)[0] === chip[0]);
    if (q) { const ql = q.toLowerCase(); r = r.filter((x) => [x.url, x.title, x.server, x.cname, ...(x.tech || [])].join(" ").toLowerCase().includes(ql)); }
    return r;
  }, [h.data, chip, q]);
  if (!cur) return <NeedSession />;

  const addHunt = async (r: any) => {
    try {
      const cur_ = await api(`/api/sessions/${cur}/hunt`);
      if (cur_.rows.some((x: any) => x.asset === r.url)) { flash("Already on the hunt list."); return; }
      const why = [r.new && "new asset", r.status && `HTTP ${r.status}`, r.title && `"${r.title.slice(0, 40)}"`, (r.tech || []).slice(0, 3).join("/")].filter(Boolean).join(" · ");
      await api(`/api/sessions/${cur}/hunt`, { method: "PUT", body: { rows: [...cur_.rows, { asset: r.url, why, ideas: "", status: "todo" }] } });
      flash(`Added ${r.url} to the hunt list.`);
    } catch (e: any) { flash(e.message, true); }
  };
  const cols: Col<any>[] = [
    { key: "new", label: "", w: "34px", render: (r) => r.new ? <span className="green">NEW</span> : r.blocked ? <span className="red" title="anti-bot block on this host">BLK</span> : "" },
    { key: "status", label: "st", w: "38px", render: (r) => <Status s={r.status} /> },
    { key: "url", label: "url", w: "minmax(180px,2fr)", render: (r) => <span className="cyan">{r.url}</span> },
    { key: "title", label: "title", w: "minmax(120px,1.4fr)" },
    { key: "tech", label: "tech", w: "minmax(120px,1.4fr)", render: (r) => (r.tech || []).map((t: string) => <span key={t} className="tag link" title={`INTEL ${t}: what SecurityContext knows about it (sends only "${t}")`} onClick={(e) => { e.stopPropagation(); intel(t); }}>{t}</span>), sort: (r) => (r.tech || []).join() },
    { key: "server", label: "server", w: "90px" },
    { key: "cname", label: "cname", w: "minmax(80px,1fr)", render: (r) => <span className="mag">{r.cname}</span> },
    { key: "act", label: "", w: "158px", render: (r) => (
      <span className="row" style={{ gap: 3 }} onClick={(e) => e.stopPropagation()}>
        <button className="btn sm" title="Open in your browser" onClick={() => openExternal(r.url).catch((e) => flash(e.message, true))}>↗</button>
        <button className="btn sm" title="Send one request with req" onClick={() => { setReqUrl(r.url); go("REQ"); }}>REQ</button>
        <button className="btn sm" title="Add to the hunt list" onClick={() => addHunt(r)}>+ hunt</button>
      </span>) },
  ];
  const nuc: Col<any>[] = [
    { key: "severity", label: "sev", w: "70px", render: (r) => <Sev s={r.severity} /> },
    { key: "template", label: "template", w: "minmax(140px,1fr)" },
    { key: "name", label: "name", w: "minmax(140px,1.2fr)" },
    { key: "at", label: "matched at", w: "minmax(180px,2fr)", render: (r) => <span className="cyan">{r.at}</span> },
  ];
  return (
    <div className="col" style={{ height: "100%" }}>
      <div className="row">
        <Tabs tabs={[["hosts", `live hosts ${h.data?.total ?? ""}`], ["nuclei", `nuclei ${sc.data?.total ?? ""}`]]} on={tab} set={setTab} />
        <span className="sp" />
        <input className="in" placeholder="Filter by URL, title, tech or CNAME" value={q} onChange={(e) => setQ(e.target.value)} style={{ width: 220 }} />
      </div>
      <Err e={h.error} />
      {tab === "hosts" && <>
        <div className="tabs">{CHIPS.map((c) => <span key={c} className={"tab" + (chip === c ? " on" : "")} onClick={() => setChip(c)}>{c}</span>)}
          <span className="muted" style={{ marginLeft: 8 }}>{rows.length} shown</span></div>
        <div style={{ flex: 1, minHeight: 0 }}><VList rows={rows} cols={cols} empty="No live hosts yet. Run active recon on RECN (F3)." /></div>
      </>}
      {tab === "nuclei" && <>
        <div className="note">Scanner hits are leads, not findings. The scanner agent (AGNT) re-checks them and turns credible ones into candidates for the validator.</div>
        <div style={{ flex: 1, minHeight: 0 }}><VList rows={(sc.data?.rows || []).filter((r: any) => !q || JSON.stringify(r).toLowerCase().includes(q.toLowerCase()))} cols={nuc} empty="No scan yet. Run the safe scan on RECN (F3)." /></div>
      </>}
    </div>
  );
}
