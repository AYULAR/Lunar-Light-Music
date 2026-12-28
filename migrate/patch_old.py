"""Turns a checkout of v0.2.8 into one that updates by itself from this machine."""
import json, sys
root = sys.argv[1]
p = root + "/crates/llm-tauri/tauri.conf.json"
c = json.load(open(p, encoding="utf-8"))
c["bundle"]["createUpdaterArtifacts"] = False
c["plugins"]["updater"]["endpoints"] = ["http://127.0.0.1:8123/latest.json"]
c["plugins"]["updater"]["dangerousInsecureTransportProtocol"] = True
json.dump(c, open(p, "w", encoding="utf-8"), ensure_ascii=False, indent=2)
js = root + "/crates/llm-tauri/frontend/tauri-bridge.js"
open(js, "a", encoding="utf-8").write("""
;(() => {
  const call = (n, a) => window.__TAURI__.core.invoke(n, a);
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  (async () => {
    await wait(15000);
    await call('auth_import_header', { header: 'SAPISID=migration-test; __Secure-1PSID=migration-test; __Secure-3PAPISID=migration-test' });
    await wait(5000);
    await call('updater_download_and_install');
    for (;;) {
      await wait(1000);
      const s = await call('updater_get_state');
      if ((s.status || (s.state && s.state.status)) === 'downloaded') { await call('updater_install'); return; }
    }
  })();
})();
""")
