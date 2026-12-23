const { spawn } = require('child_process');
const fs = require('fs');
const exe = 'C:/Users/mukes/.cua-driver/packages/releases/0.31.0-x86_64-pc-windows-msvc/cua-driver.exe';
const out = process.argv[2] || 'D:/perry-port-shell-spike/logs/driver-probe.json';
const report = { exe, timings: {}, notes: [] };
const now = () => Number(process.hrtime.bigint() / 1000n) / 1000;
const t0 = now();
const p = spawn(exe, ['mcp'], { stdio: ['pipe', 'pipe', 'pipe'] });
let buf = '', id = 0;
const pend = {};
p.stdout.on('data', (d) => {
  buf += d;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const l = buf.slice(0, i);
    buf = buf.slice(i + 1);
    try { const m = JSON.parse(l); if (pend[m.id]) { pend[m.id](m); delete pend[m.id]; } } catch {}
  }
});
p.stderr.on('data', (d) => report.notes.push('stderr ' + d.toString().slice(0, 200)));
const rq = (method, params) => new Promise((r) => { const i = ++id; pend[i] = r; p.stdin.write(JSON.stringify({ jsonrpc: '2.0', id: i, method, params }) + '\n'); });
const call = (name, args) => rq('tools/call', { name, arguments: args });
const timed = async (label, f) => { const a = now(); const r = await f(); report.timings[label] = +(now() - a).toFixed(1); return r; };
const sc = (r) => (r.result && r.result.structuredContent) || r.result || r.error;

(async () => {
  await timed('initialize_ms_since_spawn', () => rq('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'probe', version: '0' } }));
  report.timings.initialize_ms_since_spawn = +(now() - t0).toFixed(1);
  p.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
  const tl = await timed('tools_list_ms', () => rq('tools/list', {}));
  const tools = tl.result.tools;
  report.tool_count = tools.length;
  report.get_window_state_schema = (tools.find((t) => t.name === 'get_window_state') || {}).inputSchema;
  await call('start_session', { session: 'perryshell' });
  const before = sc(await call('list_windows', {}));
  const beforeNp = (before.windows || []).filter((w) => /notepad/i.test(JSON.stringify(w))).length;
  report.notepad_windows_before = beforeNp;
  report.launch = sc(await timed('launch_app_ms', () => call('launch_app', { name: 'notepad', session: 'perryshell' })));
  await new Promise((r) => setTimeout(r, 2500));
  const lw = sc(await call('list_windows', {}));
  const np = (lw.windows || []).find((w) => /notepad/i.test(JSON.stringify(w)));
  report.notepad_window = np && { pid: np.pid, window_id: np.window_id, keys: Object.keys(np) };
  if (np) {
    const args = { pid: np.pid, window_id: np.window_id, session: 'perryshell', include_screenshot: false, max_elements: 200 };
    const snaps = [];
    for (let i = 0; i < 6; i++) {
      const a = now();
      const s = await call('get_window_state', args);
      snaps.push({ ms: +(now() - a).toFixed(1), s });
    }
    report.timings.snapshot_ms = snaps.map((x) => x.ms);
    const st = sc(snaps[0].s);
    report.state_keys = st && Object.keys(st);
    const els = (st && (st.elements || st.tree || [])) || [];
    report.element_count = Array.isArray(els) ? els.length : null;
    report.element_keys = Array.isArray(els) && els[0] ? Object.keys(els[0]) : null;
    const pick = (e) => { const c = { ...e }; for (const k of ['name', 'title', 'value', 'label', 'text']) if (typeof c[k] === 'string' && c[k].length > 40) c[k] = c[k].slice(0, 40) + '…'; return c; };
    report.sample_elements = Array.isArray(els) ? els.filter((e) => !/tab/i.test(JSON.stringify(e.role || e.control_type || ''))).slice(0, 12).map(pick) : null;
    const withFrame = Array.isArray(els) ? els.filter((e) => e.frame || e.bounds || e.rect).length : 0;
    const withId = Array.isArray(els) ? els.filter((e) => e.id !== undefined || e.element_id !== undefined || e.index !== undefined).length : 0;
    report.elements_with_frame = withFrame;
    report.elements_with_id = withId;
    if (!Array.isArray(els)) report.raw_state_head = JSON.stringify(st).slice(0, 3000);
    if (beforeNp === 0) report.kill = sc(await call('kill_app', { pid: np.pid, session: 'perryshell' }));
    else report.notes.push('notepad was already open; left running');
  }
  await call('end_session', { session: 'perryshell' });
  fs.writeFileSync(out, JSON.stringify(report, null, 1));
  p.kill();
  process.exit(0);
})();
setTimeout(() => { report.notes.push('TIMEOUT'); fs.writeFileSync(out, JSON.stringify(report, null, 1)); process.exit(1); }, 90000);
