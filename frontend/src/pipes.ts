/** The free pipelines HUNT may start (same list and flags as the core's whitelist, jobs.rs PIPELINES).
 *  One list for RECN's table, HOME's buttons and the command line's RUN. */
export type Pipe = { name: string; label: string; tier: "T0" | "T1" | "T2"; what: string; flags: string[] };

export const PIPES: Pipe[] = [
  { name: "recon-passive", label: "passive recon", tier: "T0", what: "subfinder + gau + github-subdomains → subdomains/all.txt", flags: [] },
  { name: "recon-active", label: "active recon", tier: "T1", what: "scope → dnsx → (permute) → CNAMEs → httpx → live.txt + what changed: 403→200, versions, titles → http-changes.md", flags: ["--permute"] },
  { name: "dns-history", label: "DNS history", tier: "T1", what: "DNS snapshot + diff: dangling CNAMEs, lame delegations, old origin IPs, vendors → dns-leads.md", flags: [] },
  { name: "map", label: "mapping", tier: "T1", what: "katana → uro → JS via req → LinkFinder/SecretFinder → params", flags: [] },
  { name: "js-diff", label: "JS diff", tier: "T1", what: "each app's JS via req, diffed since last run: new API routes, GraphQL ops, flags, hosts, source maps → js-changes.md", flags: [] },
  { name: "waf-map", label: "WAF map", tier: "T1", what: "which WAF/CDN fronts each service (headers, never payloads), BIG-IP/backend leaks, same app without the WAF → waf-map.md", flags: [] },
  { name: "origin-finder", label: "origin finder", tier: "T1", what: "the server behind the WAF: DNS history, leaks, own IPs, cert sweep → checked with req --connect-to (in-scope IPs only) → origin-leads.md", flags: [] },
  { name: "scan-safe", label: "safe scan", tier: "T1", what: "nuclei tech,exposure,misconfig,takeover (never dos/intrusive/fuzz)", flags: [] },
  { name: "bypass-403", label: "403 bypass", tier: "T2", what: "401/403 URLs: path spellings, trusted-IP/rewrite headers, HEAD; random-path controls + replay. First run only plans + asks you in HITL", flags: ["--helm", "--methods"] },
  { name: "monitor", label: "monitor", tier: "T1", what: "re-run + diff + journal entry", flags: ["--map", "--scan", "--permute", "--dns", "--js"] },
];

export const PIPE_NAMES = PIPES.map((p) => p.name);
export const PIPE_LABEL: Record<string, string> = Object.fromEntries(PIPES.map((p) => [p.name, p.label]));
