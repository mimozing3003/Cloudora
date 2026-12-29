import { spawn, spawnSync } from 'node:child_process';
import { mkdtemp, mkdir, writeFile, readFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { join, resolve } from 'node:path';
import { tmpdir, availableParallelism } from 'node:os';
import { performance } from 'node:perf_hooks';

const temp = await mkdtemp(join(tmpdir(), 'cloudora-v02-smoke-'));
const input = join(temp, 'inputs');
await mkdir(input);
for (let i = 0; i < 10000; i += 100) {
  await Promise.all(Array.from({ length: 100 }, (_, offset) => {
    const n = i + offset;
    return writeFile(join(input, `fixture-${n}.txt`), `pair=${Math.floor(n / 2)}\n`);
  }));
}
const executable = resolve('src-tauri/target/release/cloudora.exe');
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const quote = (value) => JSON.stringify(value);

async function poll(call, label, timeout = 20000) {
  const start = performance.now();
  while (performance.now() - start < timeout) {
    try {
      const value = await call();
      if (value) return value;
    } catch {}
    await sleep(45);
  }
  throw new Error(`Timed out waiting for ${label}`);
}

function powershell(script) {
  return spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], { encoding: 'utf8' }).stdout.trim();
}

function sample(appPid) {
  const result = powershell(`
    $processes = Get-CimInstance Win32_Process
    $ids = [System.Collections.Generic.HashSet[int]]::new()
    [void]$ids.Add(${appPid})
    do {
      $before = $ids.Count
      foreach ($p in $processes) {
        if ($ids.Contains([int]$p.ParentProcessId)) { [void]$ids.Add([int]$p.ProcessId) }
      }
    } while ($before -ne $ids.Count)
    $items = @(Get-Process -ErrorAction SilentlyContinue -Id @($ids))
    [pscustomobject]@{
      count = $items.Count
      workingMiB = [math]::Round((($items | Measure-Object WorkingSet64 -Sum).Sum / 1MB), 2)
      cpuSeconds = ($items | Measure-Object CPU -Sum).Sum
      appMiB = [math]::Round(((Get-Process -Id ${appPid}).WorkingSet64 / 1MB), 2)
    } | ConvertTo-Json -Compress
  `);
  return JSON.parse(result);
}

function traceSamples(appPid) {
  const samples = [];
  const run = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', `
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $ids = [System.Collections.Generic.HashSet[int]]::new()
    [void]$ids.Add(${appPid})
    foreach ($p in (Get-CimInstance Win32_Process)) {
      if ($ids.Contains([int]$p.ParentProcessId)) { [void]$ids.Add([int]$p.ProcessId) }
    }
    while ($watch.Elapsed.TotalSeconds -lt 30) {
      $items = @(Get-Process -ErrorAction SilentlyContinue -Id @($ids))
      [pscustomobject]@{
        ms = $watch.ElapsedMilliseconds
        workingMiB = [math]::Round((($items | Measure-Object WorkingSet64 -Sum).Sum / 1MB), 2)
        seconds = ($items | Measure-Object CPU -Sum).Sum
        appMiB = [math]::Round(((Get-Process -Id ${appPid}).WorkingSet64 / 1MB), 2)
      } | ConvertTo-Json -Compress
      Start-Sleep -Milliseconds 100
    }
  `], { windowsHide: true });
  let buffer = '';
  run.stdout.on('data', (chunk) => {
    buffer += chunk;
    const lines = buffer.split(/\r?\n/);
    buffer = lines.pop();
    for (const line of lines) {
      try { samples.push(JSON.parse(line)); } catch {}
    }
  });
  return { samples, run };
}

async function launch() {
  const server = createServer();
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  const { port } = server.address();
  await new Promise((done) => server.close(done));
  const launchStart = performance.now();
  const child = spawn(executable, [], {
    env: {
      ...process.env,
      CLOUDORA_DATA_DIR: join(temp, 'profile-data'),
      CLOUDORA_GOOGLE_CLIENT_ID: '',
      CLOUDORA_GOOGLE_CLIENT_SECRET: '',
      WEBVIEW2_USER_DATA_FOLDER: join(temp, 'webview'),
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
    }, stdio: 'ignore', windowsHide: false,
  });
  try {
    const target = await poll(async () => {
      const items = await fetch(`http://127.0.0.1:${port}/json/list`).then((response) => response.json());
      return items.find((item) => item.type === 'page' && item.webSocketDebuggerUrl);
    }, 'WebView debugging endpoint');
    const ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((done, fail) => {
      ws.addEventListener('open', done, { once: true });
      ws.addEventListener('error', fail, { once: true });
    });
    let next = 0;
    const pending = new Map();
    ws.addEventListener('message', ({ data }) => {
      const message = JSON.parse(data);
      pending.get(message.id)?.(message);
      pending.delete(message.id);
    });
    function command(method, params) {
      const id = ++next;
      return new Promise((done, fail) => {
        pending.set(id, (response) => response.error ? fail(response.error) : done(response.result));
        ws.send(JSON.stringify({ id, method, params }));
      });
    }
    async function evaluate(expression) {
      const result = await command('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (result.exceptionDetails) throw new Error(result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
      return result.result.value;
    }
    async function text(value) {
      return poll(() => evaluate(`document.body.innerText.includes(${quote(value)})`), value);
    }
    async function click(value) {
      const ok = await evaluate(`(() => {
        const node = Array.from(document.querySelectorAll('button')).find(el => el.innerText.trim() === ${quote(value)});
        if (!node || node.disabled) return false;
        node.click();
        return true;
      })()`);
      if (!ok) throw new Error(`Could not click ${value}`);
    }
    async function ipc(name, args) {
      return evaluate(`window.__TAURI_INTERNALS__.invoke(${quote(name)}, ${quote(args ?? {})})`);
    }
    const getMs = () => Math.round(performance.now() - launchStart);
    await text('Storage Overview');
    const visibleAt = getMs();
    await poll(async () => {
      const overview = await ipc('get_storage_overview');
      return overview.total_bytes > 0;
    }, 'real storage overview through IPC');
    const ipcReadyAt = getMs();
    return { child, ws, command, evaluate, text, click, ipc, visibleAt, ipcReadyAt };
  } catch (error) {
    child.kill();
    throw error;
  }
}

async function close(app) {
  const exit = new Promise((done) => app.child.once('exit', done));
  const posted = powershell(`(Get-Process -Id ${app.child.pid}).CloseMainWindow()`);
  if (posted !== 'True') throw new Error('Unable to close Cloudora window');
  app.ws.close();
  await Promise.race([exit, sleep(8000).then(() => {
    if (app.child.exitCode === null) throw new Error('Cloudora did not exit after closing its window');
  })]);
}

const app = await launch();
console.log('First launch', app.visibleAt, 'ms dashboard,', app.ipcReadyAt, 'ms IPC');
try {
  await sleep(2000);
  const idleStart = performance.now();
  const firstIdle = sample(app.child.pid);
  await sleep(1800);
  const lastIdle = sample(app.child.pid);
  const idleSeconds = (performance.now() - idleStart) / 1000;
  console.log('Idle', lastIdle, 'whole-machine CPU pct', ((lastIdle.cpuSeconds - firstIdle.cpuSeconds) / idleSeconds / availableParallelism() * 100).toFixed(2));

  for (const [action, heading] of [
    ['My Storage', 'My Storage Explorer'],
    ['AI Assistant', 'AI Assistant'],
    ['Smart Suggestions', 'Smart Suggestions'],
    ['Cloud Archive', 'Cloud Archive Vault'],
    ['Restore Center', 'On-Demand Restore Center'],
    ['Activity History', 'Background Job Queue'],
    ['Security Center', 'Security & Recovery Center'],
    ['Settings', 'Cloudora Cloud Connection'],
    ['Dashboard', 'Storage Overview'],
  ]) {
    await app.click(action);
    await app.text(heading);
  }
  console.log('Nine navigation sections passed');

  await app.click('Settings');
  const setup = await app.ipc('get_google_drive_setup');
  if (!setup.configured) {
    await app.text('The app owner needs to enable Google sign-in for this installation.');
    const signInDisabled = await app.evaluate(`[...document.querySelectorAll("button")].some(
      (button) => button.innerText.trim() === "Sign in with Google" && button.disabled
    )`);
    if (!signInDisabled) throw new Error('A build without Google configuration must not launch sign-in');
    console.log('Unprovisioned build identified the missing app-owner setup');
  } else {
    await poll(() => app.evaluate(`[...document.querySelectorAll("button")].some(
      (button) => button.innerText.trim() === "Sign in with Google" && !button.disabled
    )`), 'provisioned Google sign-in action');
    console.log('Provisioned build enabled the Google sign-in action');
  }

  const settings = await app.ipc('get_settings');
  settings.watched_folders = [input];
  await app.ipc('save_settings', { settings });
  const monitor = traceSamples(app.child.pid);
  await poll(async () => monitor.samples.length > 0, 'process samples');
  const started = performance.now();
  const scanning = app.ipc('start_scan', { folders: [input] });
  await app.click('My Storage');
  await app.text('My Storage Explorer');
  console.log('Navigation during scan', Math.round(performance.now() - started), 'ms');
  const scan = await scanning;
  const duration = performance.now() - started;
  const traced = [...monitor.samples];
  monitor.run.kill();
  if (scan.files_scanned !== 10000) throw new Error(JSON.stringify(scan));
  const cpu = traced.slice(1).map((current, index) => (current.seconds - traced[index].seconds) * 100000 / (current.ms - traced[index].ms) / availableParallelism());
  console.log('Desktop scan', Math.round(duration), 'ms; peak sampled workset MiB', Math.max(...traced.map((item) => item.workingMiB)),
    '; peak app MiB', Math.max(...traced.map((item) => item.appMiB)), '; sampled peak whole-machine CPU pct', Math.max(0, ...cpu).toFixed(2));
  const startQuery = performance.now();
  const first = await app.ipc('list_files', { limit: 101, offset: 0, search: 'fixture-888' });
  console.log('Debounce-free search IPC', Math.round(performance.now() - startQuery), 'ms;', first.length, 'matches');
  if (first.length !== 11) throw new Error('Unexpected search count');

  const overviewStart = performance.now();
  const stats = await app.ipc('get_storage_overview');
  console.log('Indexed dashboard overview IPC', Math.round(performance.now() - overviewStart), 'ms');

  if (stats.duplicate_count !== 5000 || stats.scanned_files_count !== 10000) throw new Error(JSON.stringify(stats));
  const suggestions = await app.ipc('get_recommendations');
  if (!suggestions.length) throw new Error('No duplicate recommendations');
  const dryRun = await app.ipc('archive_files', { fileIds: [suggestions[0].file_id] });
  if (dryRun.length !== 1 || !dryRun[0].dry_run) throw new Error('Dry-run expected');
  await readFile(dryRun[0].original_path);
  const verifiedOverview = await app.ipc('get_storage_overview');
  if (verifiedOverview.archived_files_count !== 0) throw new Error('Dry-run counted as a cloud archive');

  console.log('Real SQLite scan, classification, duplicate recommendations and dry-run passed');
  await app.click('My Storage');
  await app.evaluate(`(() => {
    const search = document.querySelector('input[aria-label="Search indexed files"]');
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(search, 'fixture-888');
    search.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await poll(() => app.evaluate(`document.querySelectorAll('tbody tr').length === 11`), 'debounced file search rows');
  console.log('Desktop debounced search displayed eleven rows');
  await app.click('Security Center');
  await app.click('Integrity Check');
  await app.text('Integrity: OK (Passed)');
  await app.click('Backup DB');
  await app.text('Database backed up to');
  console.log('SQLite integrity and backup UI passed');
} finally {
  await close(app);
}
const second = await launch();
try {
  console.log('Warm launch', second.visibleAt, 'ms dashboard,', second.ipcReadyAt, 'ms IPC');
  const actual = await second.ipc('get_storage_overview');
  if (actual.scanned_files_count !== 10000) throw new Error('Indexed data did not persist');
} finally {
  await close(second);
}
console.log('Graceful close and persisted SQLite state passed');
console.log('Disposable fixture directory:', temp);
