import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../api";
import { FixButton, NeedSession, useHunt } from "../ui";
import { activeApprovals, useHelm } from "./Helm";

export default function Req() {
  const { cur, reqUrl, flash } = useHunt();
  const [url, setUrl] = useState(reqUrl);
  const [method, setMethod] = useState("GET");
  const [headers, setHeaders] = useState("");
  const [body, setBody] = useState("");
  const [approval, setApproval] = useState("");
  const [saveEx, setSaveEx] = useState(false);
  const [res, setRes] = useState<any>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => { if (reqUrl) setUrl(reqUrl); }, [reqUrl]);
  const appr = useQuery({ queryKey: ["hitl", cur], queryFn: () => api(`/api/hitl?target=${cur}`), enabled: !!cur });
  const helm = useHelm(cur);
  const helmN = activeApprovals(helm.data);
  if (!cur) return <NeedSession />;
  const t2 = !["GET", "HEAD", "OPTIONS"].includes(method) || !!body;
  const approved = (appr.data?.approved || []).filter((a: any) => !a.expired);
  const send = async () => {
    setBusy(true); setRes(null);
    try { setRes(await api(`/api/sessions/${cur}/req`, { body: { url, method, headers: headers.split("\n"), data: body, approval, save: saveEx } })); }
    catch (e: any) { flash(e.message, true); }
    setBusy(false);
  };
  const rcCls = res ? (res.rc === 0 ? "green" : res.rc === 4 || res.rc === 1 ? "red" : "amber") : "";
  return (
    <div className="col">
      <p className="prose" style={{ margin: 0 }}>Sends one request the way agents do: scope-checked on every redirect, with the program's rate limit and headers, a Chrome fingerprint and block detection. It's logged as you (human:terminal).</p>
      <form className="row" onSubmit={(e) => { e.preventDefault(); send(); }}>
        <select className="in" value={method} onChange={(e) => setMethod(e.target.value)}>{["GET", "HEAD", "OPTIONS", "POST", "PUT", "PATCH", "DELETE"].map((m) => <option key={m}>{m}</option>)}</select>
        <input className="in" style={{ flex: 1 }} value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://in-scope.example.com/path" />
        <button className="btn go" disabled={busy || !url || (t2 && !approval)} type="submit">{busy ? "Sending…" : "Send"}</button>
      </form>
      <div className="grid2">
        <label className="f">Extra headers, one "Name: value" per line<textarea className="in" rows={3} value={headers} onChange={(e) => setHeaders(e.target.value)} /></label>
        <label className="f">Body (sending one needs an approval)<textarea className="in" rows={3} value={body} onChange={(e) => setBody(e.target.value)} /></label>
      </div>
      <div className="row">
        {t2 && <label className="f">Approval from HITL (unexpired) or HELM
          <select className="in" value={approval} onChange={(e) => setApproval(e.target.value)}><option value="">Pick an approval for this {method}{body ? " with a body" : ""}</option>{helmN > 0 && <option value="HELM">HELM: an approval line that names this host ({helmN} active)</option>}{approved.map((a: any) => <option key={a.name} value={a.name}>{a.slug} ({a.name.slice(0, 15)})</option>)}</select>
        </label>}
        <label className="chk"><input type="checkbox" checked={saveEx} onChange={(e) => setSaveEx(e.target.checked)} />Save the request and response to evidence/req/</label>
      </div>
      {res && <>
        <h3 className="row"><span className={rcCls}>{res.meaning[0].toUpperCase() + res.meaning.slice(1)}</span><span className="muted">exit code {res.rc}</span></h3>
        {res.rc === 1 && <div className="row"><span className="soft">req sent nothing: scope-check says this host is out of scope.</span>
          <FixButton f={{ probe: url, tab: "in" }} label="Check it in SCOP" /></div>}
        {res.rc === 4 && <div className="note red">Blocked by anti-bot. req logged it to logs/blocks.jsonl and opened a question in HITL. Stop sending to this host: solve the challenge in your browser, then <code>req cookies import {cur} &lt;file&gt; --ua "&lt;UA&gt;"</code>.</div>}
        <pre className="muted">{res.stderr}</pre>
        <pre style={{ border: "1px solid var(--rule)", padding: 6, maxHeight: 480, overflow: "auto" }}>{res.body}{res.truncated ? "\n… [truncated]" : ""}</pre>
      </>}
    </div>
  );
}
