// Bundled from web/ with esbuild. The real shell, tree renderer, xterm and editor;
// transport ends here. A locally replayed tree is never a command connection.
import '@xterm/xterm/css/xterm.css';
import './src/theme.gen.css';
import './src/app.css';
import './src/uitree/uitree.css';
import { render } from 'preact';
import { setTermFont } from './src/app/Term.tsx';
import { Shell } from './src/app/App.tsx';
import { NO_OVERLAY } from './src/app/ctx.ts';
import { HandoffGuard } from './src/uitree/inspector.ts';
import { decodeFullText } from './src/uitree/store.ts';
import { Store } from './src/state.ts';
import { Kind } from './src/wire.ts';

const frame = () => new Promise(requestAnimationFrame);
window.capture = async ({screen, mode, theme, platform}, raw, {code, markdown, transcript}) => {
  const tree = decodeFullText(raw).value;
  const phone = platform === 'phone';
  const controlled = screen !== 'handoff' && screen !== 'gate';
  const reconnecting = screen === 'disconnected' || screen === 'ide-offline';
  if (screen === 'ide-130' || screen === 'ide-150') document.documentElement.style.fontSize = screen.slice(4) + '%';
  const active = ['inspector-shell','desk-quiet'].includes(screen) ? 6 : 3;
  Object.assign(document.documentElement.dataset, {look: theme, light: mode === 'light' ? '1' : '0', appearance: mode});
  if (screen === 'large-text') document.documentElement.style.fontSize = '115%';
  setTermFont(0);
  const store = new Store();
  store.applyFull({version: 1, state: {
    projects: {projects: [{id: 1, name: 'Harbor'}]},
    sessions: screen === 'welcome' ? {current_session: 0, open_sessions: []} : {current_session: 5, open_sessions: [{id: 5, title: 'Keep guest carts across checkout redirects', active_tab: active, project_id: 1, agent: 'pi'}]},
    'tabs:5': [
      {id: 3, kind: {pi_tab: {}}, agent: 'working', status: 'running'},
      {id: 12, title: 'Reviewer', kind: {claude_tab: {}}, status: 'running', waiting: true, prog: {title: 'Verify mobile coverage'}},
      {id: 13, title: 'Researcher', kind: {pi_tab: {}}, agent: 'working', status: 'running', prog: {title: 'Trace the redirect'}},
      {id: 6, title: 'npm test', kind: {shell_tab: {}}, status: 'running'},
    ],
    'webst:5': {from: 3, tabs: {3: ['working', 'working', -1]}},
    notifications: {notices: {items: [{session: 5, id: 1, kind: 'pi', title: 'Guest carts now survive redirects. Checking mobile coverage next.'}]}},
  }});
  const handlers = new Map();
  const channels = new Map();
  const link = {
    store, up: true, serial: 1, status: {kind: reconnecting ? 'reconnecting' : controlled ? 'up' : 'displaced', by: 'Studio'},
    onJson(type, handler) { handlers.set(type, handler); return () => handlers.delete(type); },
    sendJson(m) {
      // Like the core, acknowledge the measured grid before the transcript arrives.
      if (m.type === 'term.resize') channels.get(m.tab_id)?.({kind: Kind.Resize, payload: new TextEncoder().encode(JSON.stringify({cols: m.cols, rows: m.rows}))});
      if (m.type === 'term.attach') queueMicrotask(() => handlers.get('term.attached')?.({...m, channel: m.tab_id}));
    },
    onChannel(tab, receive) {
      if (!receive) return channels.delete(tab);
      channels.set(tab, receive);
      const text = screen === 'desk-quiet' ? 'Harbor $ ' : tab === 6 ? 'Harbor $ npm test\n2 passed · 93 ms\nHarbor $ ' : transcript;
      const payload = new TextEncoder().encode(text.replaceAll('\n', '\r\n'));
      requestAnimationFrame(() => receive({kind: Kind.Data, payload}));
    },
    sendFrame() {},
    async run(cmd) {
      // Recorded doc.syntax for fixtures.py's cart.ts from the core worker.
      if (cmd.type === 'doc_open' && cmd.tab_id === 7 && screen === 'ide-editor') {
        const runs = [98,16,66,16,29,16,72,29,16,120,16,29,16,66,16,147,29,32,849,16,98,16,130,16,167,29,144,120,29,128,72,29,16,29,48,82,112,28,128,29,73,29,48,34,16,29,28,96,44,96,29,89,29,105,16,60,16,21,29,16,29,80,98,96,29,48,29,48,98,96,29,16,29,16];
        requestAnimationFrame(() => handlers.get('doc.syntax')?.({doc_id: 8, rev: 2, runs}));
      }
      if (cmd.type === 'doc_open') return {ok: true, data: {doc_id: cmd.tab_id + 1, rev: 2, dirty: !screen.startsWith('ide-'), text: cmd.tab_id === 11 ? markdown : code}};
      return {ok: false, error: 'cart.ts changed on disk. Reopen the file to see the latest revision.'};
    },
  };
  const ui = {supported: true, tree, controlled, subscribe: () => () => {}, dispatch: () => false};
  const app = {phone, ui, store, link, overlay: {...NO_OVERLAY, inspect: screen === 'inspect-ui'}};
  const view = screen === 'pairing' ? {kind: 'pair'} : screen === 'gate' ? {
    kind: 'away', n: 1, title: 'Your Mac is showing these sessions', button: 'View here', act() {},
    text: 'Your sessions keep running. View them here to show them in this browser (the Mac window lets go).',
  } : {kind: 'main'};
  render(<Shell app={app} guard={new HandoffGuard(controlled)} screen={view} reconnecting={reconnecting} toasts={[]} />, document.querySelector('#app'));
  await document.fonts.ready;
  for (let i=0; i<6; ++i) await frame();
  if (screen === 'failed-edit') {
    const editor = document.querySelector('.uit-code');
    editor.focus();
    editor.value += '// Also handle signed-out sessions.\n';
    editor.dispatchEvent(new Event('input', {bubbles:true}));
    editor.blur();
    await frame();
    if (!document.querySelector('.uit-editor-error')) throw new Error('No failed-edit notice');
  }
  const click = async (label) => {
    const button = [...document.querySelectorAll('.uit-insp-row')].find(el => el.querySelector('strong')?.textContent === label) ??
      document.querySelector(`[aria-label="${label}"]`);
    if (!button) throw new Error(`${screen}: missing ${label}`);
    button.click();
    await frame();
  };
  if (phone) {
    const draft = document.querySelector('.composer-input');
    if (draft) {
      draft.value = 'Check the guest cart on mobile';
      draft.dispatchEvent(new Event('input', {bubbles: true}));
    }
    if (screen === 'welcome') {
      // In landscape the navigator can fill the viewport. The page below must still be reachable.
      const brand = document.querySelector('[data-uit-key="intro"] img'); // the Deckhand mark atop Welcome
      if (brand.getBoundingClientRect().bottom > innerHeight) brand.scrollIntoView({block: 'center'});
      await frame();
      const box = brand.getBoundingClientRect();
      if (box.top < 0 || box.bottom > innerHeight || !brand.closest('.uit-k-scroll').clientHeight) throw new Error('Welcome is unreachable');
    }
    if (screen === 'ide-editor' && innerWidth > innerHeight) {
      document.querySelector('.uit-code').scrollIntoView({block: 'center'});
      await frame();
    }
    if (screen === 'navigator') await click('Sessions');
    if (screen === 'session-tools') await click('Session tools');
    if (screen === 'questions') await click('1 question');
    if (['peek','expanded','crew','worker','shell-detail'].includes(screen)) {
      await click('Open inspector');
      if (screen !== 'peek') await click('Expand inspector');
      if (['crew','worker'].includes(screen)) await click('Crew');
      if (screen === 'worker') await click('Reviewer');
      if (screen === 'shell-detail') { await click('Background shells'); await click('npm test'); }
    }
    if (['worker','shell-detail'].includes(screen) && !document.querySelector('.uit-insp-worker')) throw new Error('Missing detail');
    const body = document.querySelector('.uit-insp-body')?.textContent ?? '';
    if (screen === 'expanded' && !body.includes('1 working · 1 waiting')) throw new Error('Incorrect Crew counts');
    if (screen === 'worker' && (!body.includes('Waiting for you') || !body.includes('Close tab…') || /Pause Reviewer|Stop…/.test(body))) throw new Error('Incorrect worker actions');
    if (screen === 'shell-detail' && !body.includes('Open shell')) throw new Error('Missing shell link');
    if (screen === 'keyboard') draft.focus();
  }
  await Promise.all(document.getAnimations().filter(a => a.effect.getTiming().iterations === 1).map(a => a.finished.catch(() => {})));
  await frame();
  const surface = view.kind === 'pair' ? '.pair' : view.kind === 'away' ? '.away' : '.uit-host';
  if (!document.querySelector(surface)) throw new Error(`No surface for ${screen}`);
  await Promise.all([...document.images].map(img => img.decode()));
  await frame();
  await frame();
  // Check the actual layout, not just the presence of offscreen DOM nodes.
  const node = key => document.querySelector(`[data-ui-trusted][data-uit-key="${key}"]`);
  const check = (ok, what) => { if (!ok) throw new Error(`${screen} ${innerWidth}x${innerHeight}: ${what}`); };
  if (screen === 'desk-busy' && !phone) {
    const rail = node('navigator').getBoundingClientRect();
    const list = node('session_scroll').getBoundingClientRect();
    const strip = document.querySelector('.uit-k-row[data-uit-key="deckhand.navigation"]');
    const zoom = parseFloat(getComputedStyle(document.documentElement).fontSize) / 16;
    const tight = innerWidth / zoom < 1200;
    check(list.height > rail.height / 2 && list.bottom <= rail.bottom, `session viewport ${list.height} of ${rail.height}`);
    check(!!strip === (innerHeight / zoom < 850), 'wrong link presentation');
    if (strip) {
      const buttons = [...strip.querySelectorAll('button')];
      const destinations = ['open_docks', 'open:projects', 'open:chats', 'open:folder', 'jobs', 'settings'];
      check(buttons.map(b => b.dataset.uitKey).join() === destinations.join(), 'wrong Bridge destinations');
      check(strip.querySelectorAll('.uit-k-badge').length === 4, 'missing Bridge counts');
      let end = rail.left;
      for (const button of buttons) {
        const r = button.getBoundingClientRect();
        check(r.left >= end - 0.5 && r.right <= rail.right + 0.5 && r.top >= list.bottom && r.bottom <= rail.bottom + 0.5, `overlapping link ${button.dataset.uitKey}`);
        check(button.tabIndex >= 0 && button.getAttribute('aria-label') && button.querySelectorAll('svg').length === 1, 'unnamed, unreachable or duplicate link glyph');
        end = r.right;
      }
    }
    const filters = node('filters');
    check(filters.querySelectorAll('button').length === (tight ? 1 : 4) && filters.clientHeight < 40, 'wrapped session filters');
    for (const button of node('deckhand.bridge').querySelectorAll('[data-uit-key="primary"] > button')) {
      check(!!button.querySelector('.uit-label')?.textContent !== tight && button.getAttribute('aria-label'), 'wrong primary label');
    }
  }
  if (view.kind !== 'pair') {
    const device = document.querySelector('.device-btn').getBoundingClientRect();
    check(device.top >= 0 && device.bottom <= innerHeight && device.right <= innerWidth, 'This browser outside the viewport');
    if (phone) {
      check(device.width >= 44 && device.height >= 44, 'small browser target');
      const dialog = document.querySelector('.uit-k-dialog');
      if (dialog) check(device.bottom <= dialog.getBoundingClientRect().top, 'This browser covers a dialog');
    }
  }
  if (screen === 'usage') {
    const bar = document.querySelector('[data-uit-key="track"] > [data-uit-key="fill"]');
    check(bar && Math.abs(bar.offsetWidth / bar.parentElement.clientWidth - .42) < .01, 'expected a 42% bar');
  }
  if (screen === 'settings-machines') check(node('control:remote_machines')?.getAttribute('aria-checked') === 'false', 'SSH should be off');
  if (screen === 'chats') {
    const button = node('new_chat');
    check(getComputedStyle(button.querySelector('svg')).stroke === getComputedStyle(button).color, 'primary glyph lost its ink');
  }
  if (screen === 'project-search') {
    const code = document.querySelector('[data-uit-key="match:1"] [data-uit-key="title"]');
    check(code && getComputedStyle(code).fontFamily.includes('monospace'), 'search result lost its code face');
  }
  if (screen === 'tools' && innerWidth >= 1440) {
    const count = document.querySelector('button [data-uit-key="columns"] .uit-k-text');
    check(count && getComputedStyle(count).fontVariantNumeric === 'tabular-nums', 'workspace digits not tabular');
  }
  if (screen === 'ide-editor') {
    const fn = document.querySelector('.syn-function');
    check(fn?.textContent === 'resumeCart' && getComputedStyle(fn).color !== getComputedStyle(fn.parentElement).color, 'expected syntax colours');
    const area = document.querySelector('.uit-code');
    const mirror = document.querySelector('.uit-code-mirror');
    check(mirror.scrollWidth === area.scrollWidth, 'syntax and editable scroll widths differ');
    // The host's ink must win even if this browser prefers the opposite appearance.
    mirror.style.setProperty('--ui-editor-syntax-function', '#010203');
    check(getComputedStyle(fn).color === 'rgb(1, 2, 3)', 'editor ignored host syntax override');
    mirror.style.removeProperty('--ui-editor-syntax-function');
    const box = area.getBoundingClientRect(), ink = document.querySelector('.syn-keyword').getBoundingClientRect();
    const style = getComputedStyle(area);
    check(Math.abs(ink.left - box.left - parseFloat(style.paddingLeft)) < 1 && Math.abs(ink.top - box.top - parseFloat(style.paddingTop)) < 5,
      'syntax and editable text origins differ');
  }
  if (screen === 'ide-split') {
    const code = document.querySelector('.uit-code');
    check(code.getBoundingClientRect().bottom > code.closest('.uit-pane').getBoundingClientRect().bottom - 40, 'editor stopped short');
  }
  if (screen === 'ide-150' || screen === 'ide-130') {
    const title = document.querySelector('[data-uit-key="deckhand.bridge"] [data-uit-key="title"]');
    check(title.scrollWidth <= title.clientWidth && node('session_scroll').clientHeight >= 96, 'rail collapsed');
    check(node('project_scroll').clientHeight >= 96, 'Explorer collapsed');
  }
  if (!phone && (screen === 'welcome' || screen === 'ide-150')) {
    const name = document.querySelector('[data-uit-key="label"][aria-label^="Coastal"]');
    const range = document.createRange();
    range.selectNode(name.firstChild);
    check(name.firstChild.textContent.endsWith('archive') && range.getBoundingClientRect().width <= name.getBoundingClientRect().width, 'elided name lost its suffix');
  }
  if (screen === 'large-text') check(parseFloat(getComputedStyle(document.documentElement).fontSize) > 16, 'small chrome');
  if (phone && ['dry-docks', 'jobs', 'tools'].includes(screen)) {
    // A busy Bridge fills the shell. Scrolling past it must reveal the page's list, not just its header.
    const shell = node('shell');
    check(node('navigator').clientHeight > shell.clientHeight, 'expected a busy Bridge');
    shell.scrollTop = shell.scrollHeight;
    await frame();
    const key = {'dry-docks': 'items', jobs: 'jobs', tools: 'matrix'}[screen];
    const list = shell.querySelector(`.uit-k-scroll[data-uit-key="${key}"]`);
    const box = list.getBoundingClientRect();
    check(list.closest('[data-slot]').getBoundingClientRect().top >= document.querySelector('.device-btn').getBoundingClientRect().bottom,
      'This browser covers the page header');
    check(box.height >= 44 && list.contains(document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2)),
      `${key} unreachable (${box.height}px)`);
  }
  if (phone && screen === 'navigator') {
    const row = node('session:5').getBoundingClientRect();
    check(row.bottom <= node('navigator').getBoundingClientRect().bottom && row.height >= 44, 'no visible session');
  }
  if (phone && screen === 'session-tools') {
    const filter = document.querySelector('[data-uit-key="deckhand.session_actions"] input');
    check(document.querySelector('.phone-term').clientHeight >= 80, 'tools collapsed the terminal');
    check(filter.getBoundingClientRect().left >= node('navigator').getBoundingClientRect().left + 16, 'missing tools gutter');
  }
  if (phone && screen === 'ide-changes' && innerWidth > innerHeight) {
    check(node('selected_diff').getBoundingClientRect().top < document.querySelector('.uit-insp').getBoundingClientRect().top, 'diff hidden below controls');
  }
  if (phone && screen === 'questions') {
    check(node('section:questions').clientHeight && !node('section:todos')?.clientHeight && !node('section:crew')?.clientHeight, 'unrelated Inspector sections');
  }
  if (phone && screen === 'settings-instructions') {
    // the scope: a badge at v0.26.1, the scope sentence's row since Polish v2
    const title = node('breadcrumb'), scope = node('scope-tag') ?? node('scope-line');
    check(title.offsetHeight < 40 && scope.scrollWidth <= scope.clientWidth, 'broken title or scope');
  }
  if (screen === 'settings' || screen === 'settings-agent_access') {
    const focused = document.activeElement;
    if (focused?.tagName === 'BUTTON') check(getComputedStyle(focused).outlineStyle === 'none', 'initial focus ring');
  }
  if (screen === 'gate') check(getComputedStyle(document.querySelector('.away h1')).textAlign === 'center', 'unbalanced heading');
  return [innerWidth,innerHeight,devicePixelRatio,navigator.maxTouchPoints];
};
