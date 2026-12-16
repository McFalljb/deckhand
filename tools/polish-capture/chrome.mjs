// Use Chrome's local pipe; no debugging port, web server or external requests.
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import { readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { once } from 'node:events';
const { build } = createRequire(`${process.cwd()}/package.json`)('esbuild');
const dir = process.argv[2];
const read = name => readFileSync(`${dir}/${name}`, 'utf8');
const contents = readFileSync(new URL('page.tsx', import.meta.url), 'utf8');
await build({stdin: {contents, resolveDir: process.cwd(), loader: 'tsx'}, bundle: true, loader: {'.svg': 'dataurl'},
  outfile: `${dir}/page.js`, jsx: 'automatic', jsxImportSource: 'preact'});
writeFileSync(`${dir}/page.html`, `<!doctype html><meta charset=utf-8>
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content">
<meta http-equiv="Content-Security-Policy" content="default-src 'self' file: data: 'unsafe-inline';connect-src 'none'">
<link href="page.css" rel=stylesheet><div id=app></div><script src=page.js></script>`);
const chrome = spawn('/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', [
  // Keep the backing window at least as large as every desktop override.
  // A smaller headless surface can tile instead of painting the resized viewport.
  '--headless', '--window-size=1440,900', '--disable-gpu', '--disable-background-networking', '--disable-component-update',
  '--disable-sync', '--host-resolver-rules=MAP * ~NOTFOUND', '--no-first-run', '--no-default-browser-check', '--use-mock-keychain', '--password-store=basic',
  '--remote-debugging-pipe', `--user-data-dir=${dir}/profile`, 'about:blank',
], {stdio: ['ignore','ignore','ignore','pipe','pipe'], env: {HOME: dir, PATH:'/usr/bin:/bin'}});
const exit = once(chrome, 'exit');
let id = 0, buffer = '', sessionId, loaded;
const pending = new Map();
const errors = [];
chrome.stdio[4].setEncoding('utf8').on('data', chunk => {
  const messages = (buffer + chunk).split('\0');
  buffer = messages.pop();
  for (const text of messages) {
    const m = JSON.parse(text);
    if (m.method === 'Page.loadEventFired') loaded?.();
    if (m.method === 'Runtime.exceptionThrown') errors.push(m.params.exceptionDetails.exception?.description);
    pending.get(m.id)?.(m);
    pending.delete(m.id);
  }
});
function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => reject(new Error(`Timeout: ${method}`)), 15000);
    pending.set(++id, m => {
      clearTimeout(timeout);
      if (m.error) reject(new Error(`${method}: ${m.error.message}`)); else resolve(m.result);
    });
    chrome.stdio[3].write(JSON.stringify({method, params, id, sessionId})+'\0');
  });
}
try {
  const {targetId} = await send('Target.createTarget', {url: 'about:blank'});
  ({sessionId} = await send('Target.attachToTarget', {targetId, flatten: true}));
  await send('Page.enable');
  await send('Runtime.enable');
  const url = pathToFileURL(`${dir}/page.html`).href;
  const rows = JSON.parse(read('rows.json'));
  for (const row of rows) {
    const [width,height] = row.size.split('x').map(Number);
    const mobile = row.platform === 'phone', deviceScaleFactor = mobile ? 3 : 1;
    const landscape = width > height;
    const metrics = {width,height,mobile,deviceScaleFactor, screenOrientation: landscape ?
        {type: 'landscapePrimary', angle: 90} : {type: 'portraitPrimary', angle: 0}};
    await send('Emulation.setDeviceMetricsOverride', metrics);
    await send('Emulation.setTouchEmulationEnabled', {enabled: mobile});
    if (mobile) {
      const insets = landscape ? {left:47,right:47,top:0,bottom:21} : {left:0,right:0,top:47,bottom:34};
      try { await send('Emulation.setSafeAreaInsetsOverride', {insets}); row.insets = insets; }
      catch (err) { if (!err.message.includes("wasn't found")) throw err; row.insets = 'unsupported'; }
    }
    const ready = new Promise(resolve => loaded = resolve);
    await send('Page.navigate', {url: url+'?'+row.file});
    await ready;
    const wire = read(row.file.split('/')[1].replace(/\.png$/, '.json'));
    const expression = `capture(${JSON.stringify(row)},${JSON.stringify(wire)},${read('example.json')})`;
    const {result,exceptionDetails} = await send('Runtime.evaluate', {expression,awaitPromise:true,returnByValue:true});
    if (exceptionDetails || errors.length) throw new Error(`${row.file}: ${result.description} ${errors.join('; ')}`);
    const [w,h,scale,touch] = result.value;
    if (w!==width || h!==height || scale!==deviceScaleFactor || mobile&&!touch) throw new Error(`${row.file}: ${result.value}`);
    if (row.screen === 'keyboard') {
      row.viewportHeight = landscape ? 230 : 535;
      await send('Emulation.setDeviceMetricsOverride', {...metrics,height:row.viewportHeight});
    }
    const {data} = await send('Page.captureScreenshot', {format:'png',fromSurface:true});
    writeFileSync(`${dir}/${row.file}`, Buffer.from(data, 'base64'));
  }
  writeFileSync(`${dir}/rows.json`, JSON.stringify(rows));
} finally {
  chrome.kill();
  await exit;
}
