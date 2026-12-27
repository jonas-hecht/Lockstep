/** @import { FileInfo, VersionInfo } from '../src/db.ts' */

class ApiError extends Error {
  /** @param {number} status @param {string} message */
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

/** @param {string} id */
const $ = (id) => /** @type {HTMLElement} */ (document.getElementById(id));
const password = /** @type {HTMLInputElement} */ ($('password'));
const loginButton = /** @type {HTMLButtonElement} */ ($('login').querySelector('button'));

/** @type {FileInfo[]} */
let files = [];
/** @type {string | null} */
let openName = null;
/** @type {VersionInfo[] | null} */
let versions = null;
/** @type {EventSource | null} */
let events = null;
/** @type {ReturnType<typeof setTimeout> | undefined} */
let reconnect;
/** @type {Set<string>} */
const downloading = new Set();
let signedIn = false;
let refreshId = 0;

/** @param {number} n */
function size(n) {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

/** @param {number} n */
const two = (n) => String(n).padStart(2, '0');
/** @param {Date} d */
const day = (d) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
/** @param {Date} d */
const time = (d) => `${two(d.getHours())}:${two(d.getMinutes())}`;

/** @param {number} ms */
function ago(ms) {
  const d = new Date(ms);
  const minutes = Math.floor((Date.now() - ms) / 60_000);
  if (minutes < 1) return 'just now';
  if (minutes < 60) return `${minutes} min ago`;
  return day(d) === day(new Date()) ? `today ${time(d)}` : `${day(d)} ${time(d)}`;
}

/** @param {string} name @param {number} ms */
function versionFileName(name, ms) {
  const d = new Date(ms);
  const dot = name.lastIndexOf('.');
  const stem = dot > 0 ? name.slice(0, dot) : name;
  return `${stem} (${day(d)} ${two(d.getHours())}${two(d.getMinutes())}${two(d.getSeconds())})${name.slice(stem.length)}`;
}

/** @param {string} path @param {RequestInit} [init] */
async function api(path, init) {
  const res = await fetch(path, init).catch(() => {
    throw new ApiError(0, 'Server not reachable');
  });
  if (res.ok) return res;
  const body = await res.json().catch(() => ({}));
  throw new ApiError(res.status, body.message ?? `Server error (${res.status})`);
}

/** @param {string} name */
const filePath = (name) => `/api/files/${encodeURIComponent(name)}`;

async function refresh() {
  const id = ++refreshId;
  try {
    /** @type {{ files: FileInfo[] }} */
    const list = await (await api('/api/files')).json();
    const name = list.files.some((f) => f.name === openName) ? openName : null;
    /** @type {{ versions: VersionInfo[] } | null} */
    const history = name === null ? null : await (await api(`${filePath(name)}/versions`)).json();
    if (id !== refreshId) return;
    files = list.files;
    openName = name;
    versions = history?.versions ?? null;
    if (!signedIn) showFiles();
    setStatus('live', `Live · updated ${time(new Date())}`);
    render();
  } catch (e) {
    if (id === refreshId) handleError(e);
  }
}

/** @param {unknown} e */
function handleError(e) {
  if (e instanceof ApiError && e.status === 401) showLogin(signedIn ? 'Your session has ended. Please log in again.' : '');
  else setStatus('offline', e instanceof ApiError ? e.message : 'Unexpected response from the server');
}

function connect() {
  clearTimeout(reconnect);
  events?.close();
  const source = new EventSource('/api/events');
  events = source;
  source.addEventListener('change', refresh);
  source.addEventListener('error', () => {
    if (source !== events) return;
    setStatus('offline', 'Server not reachable');
    // EventSource gives up for good on an HTTP error and hides its status, so ask the API for the reason.
    if (source.readyState === EventSource.CLOSED) {
      reconnect = setTimeout(connect, 5000);
      void refresh();
    }
  });
}

/** @param {string} key @param {string} path @param {string} saveAs */
async function download(key, path, saveAs) {
  downloading.add(key);
  setMessage('');
  render();
  try {
    const res = await api(path);
    const data = await res.arrayBuffer().catch(() => {
      throw new Error('the download was interrupted. Please try again.');
    });
    if (isSecureContext) {
      const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', data));
      const actual = Array.from(digest, (b) => b.toString(16).padStart(2, '0')).join('');
      if (actual !== res.headers.get('X-Content-SHA256')) throw new Error('the download arrived damaged and was not saved. Please try again.');
    }
    const url = URL.createObjectURL(new Blob([data], { type: 'application/octet-stream' }));
    h('a', { href: url, download: saveAs }).click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) handleError(e);
    else setMessage(`${saveAs}: ${e instanceof Error ? e.message : String(e)}`);
  } finally {
    downloading.delete(key);
    render();
  }
}

/**
 * @template {keyof HTMLElementTagNameMap} T
 * @param {T} tag
 * @param {Partial<HTMLElementTagNameMap[T]>} props
 * @param {(Node | string)[]} children
 */
function h(tag, props, ...children) {
  const el = Object.assign(document.createElement(tag), props);
  el.append(...children);
  return el;
}

/** @param {string} kind @param {string} text */
function setStatus(kind, text) {
  $('status').dataset.kind = kind;
  $('status').textContent = text;
}

/** @param {string} text */
function setMessage(text) {
  $('message').textContent = text;
  $('message').hidden = !text;
}

function showFiles() {
  signedIn = true;
  setMessage('');
  $('login').hidden = true;
  $('files').hidden = false;
  $('logout').hidden = false;
  connect();
}

/** @param {string} message */
function showLogin(message) {
  signedIn = false;
  refreshId++;
  clearTimeout(reconnect);
  events?.close();
  events = null;
  files = [];
  openName = null;
  versions = null;
  render();
  setStatus('', '');
  setMessage(message);
  $('files').hidden = true;
  $('logout').hidden = true;
  $('login').hidden = false;
  password.focus();
}

/** @param {string} name @param {string} detail */
const text = (name, detail) =>
  h('span', { className: 'text' }, h('span', { className: 'name' }, name), h('span', { className: 'detail' }, detail));

/** @param {string} key @param {string} path @param {string} saveAs @param {string} label */
function downloadButton(key, path, saveAs, label) {
  const busy = downloading.has(key);
  return h(
    'button',
    { id: `download-${key}`, type: 'button', disabled: busy, ariaLabel: `Download ${label}`, onclick: () => download(key, path, saveAs) },
    busy ? 'Loading…' : 'Download',
  );
}

/** @param {FileInfo} file @param {VersionInfo} v */
function versionRow(file, v) {
  const d = new Date(v.createdAt);
  const stamp = `${day(d)} ${time(d)}:${two(d.getSeconds())}`;
  const current = v.id === file.versionId;
  const row = h('li', { className: 'row' });
  if (v.deleted) {
    row.append(text(stamp, `Deleted by ${v.deviceName}`));
  } else {
    const saveAs = current ? file.name : versionFileName(file.name, v.createdAt);
    row.append(
      text(stamp, `${size(v.size)} · ${v.deviceName}${current ? ' · current' : ''}`),
      downloadButton(`version-${v.id}`, `${filePath(file.name)}/versions/${v.id}`, saveAs, `${file.name} from ${stamp}`),
    );
  }
  return row;
}

/** @param {FileInfo} file */
function fileRow(file) {
  const open = file.name === openName;
  const detail = file.deleted
    ? `Deleted ${ago(file.modifiedAt)} by ${file.modifiedBy}`
    : `${size(file.size)} · changed ${ago(file.modifiedAt)} by ${file.modifiedBy}`;
  const toggle = h(
    'button',
    {
      id: `toggle-${file.name}`,
      type: 'button',
      className: 'toggle',
      ariaExpanded: String(open),
      onclick: () => {
        openName = open ? null : file.name;
        versions = null;
        render();
        void refresh();
      },
    },
    text(file.name, detail),
  );
  const row = h('div', { className: 'row' }, toggle);
  if (!file.deleted) row.append(downloadButton(`file-${file.name}`, filePath(file.name), file.name, file.name));
  const item = h('li', { className: 'file' }, row);
  if (open) {
    const rows = versions?.map((v) => versionRow(file, v)) ?? [h('li', { className: 'row detail' }, 'Loading versions…')];
    item.append(h('ul', { className: 'versions', ariaLabel: `Versions of ${file.name}` }, ...rows));
  }
  return item;
}

function render() {
  const focused = document.activeElement?.id;
  const deleted = files.filter((f) => f.deleted);
  const current = files.filter((f) => !f.deleted);
  $('current').replaceChildren(...current.map(fileRow));
  $('deleted').replaceChildren(...deleted.map(fileRow));
  $('deleted-section').hidden = deleted.length === 0;
  $('empty').hidden = current.length > 0;
  if (focused) document.getElementById(focused)?.focus();
}

function browserName() {
  const ua = navigator.userAgent;
  const names = { 'Edg/': 'Edge', 'Firefox/': 'Firefox', 'Chrome/': 'Chrome', 'Safari/': 'Safari' };
  return Object.entries(names).find(([key]) => ua.includes(key))?.[1] ?? 'Browser';
}

$('login').addEventListener('submit', async (e) => {
  e.preventDefault();
  loginButton.disabled = true;
  setMessage('');
  try {
    await api('/api/web-login', { method: 'POST', body: JSON.stringify({ password: password.value, deviceName: `Web (${browserName()})` }) });
    password.value = '';
    await refresh();
  } catch (err) {
    setMessage(err instanceof ApiError ? err.message : String(err));
    password.select();
  } finally {
    loginButton.disabled = false;
  }
});

$('logout').addEventListener('click', async () => {
  try {
    await api('/api/logout', { method: 'POST' });
    showLogin('');
  } catch (e) {
    if (e instanceof ApiError && e.status === 401) showLogin('');
    else setMessage('Could not log out: the server is not reachable. Please try again.');
  }
});

$('insecure').hidden = isSecureContext;
setStatus('', 'Connecting…');
setInterval(() => signedIn && render(), 60_000);
void refresh();
