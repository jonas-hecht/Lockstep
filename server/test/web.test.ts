import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { after, before, describe, test } from 'node:test';
import { LockstepServer } from '../src/app.ts';
import { Db } from '../src/db.ts';

const HOUR = 60 * 60 * 1000;
const sha = (s: string) => createHash('sha256').update(s).digest('hex');

describe('web client', () => {
  let server: LockstepServer;
  let base: string;
  let dataDir: string;
  let native: string;
  let cookie: string;
  let now = Date.now();

  const post = (p: string, body: unknown, headers: Record<string, string> = {}) =>
    fetch(base + p, { method: 'POST', headers, body: JSON.stringify(body) });
  const webLogin = async (headers: Record<string, string> = {}) => {
    const r = await post('/api/web-login', { password: 'correct horse', deviceName: 'Web (Test)' }, headers);
    assert.equal(r.status, 201);
    return { body: (await r.json()) as Record<string, unknown>, setCookie: r.headers.get('set-cookie')! };
  };
  const web = (method: string, p: string, headers: Record<string, string> = {}, body?: string) =>
    fetch(base + p, { method, headers: { Cookie: cookie, ...headers }, body });

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lockstep-web-'));
    server = new LockstepServer({ dataDir, password: 'correct horse', maxFileSize: 1024, log: () => {}, now: () => now });
    base = `http://127.0.0.1:${await server.start(0, '127.0.0.1')}`;
    const login = await post('/api/login', { password: 'correct horse', deviceName: 'laptop' });
    native = ((await login.json()) as { token: string }).token;
    for (const [content, pre] of [['one', { 'If-None-Match': '*' }], ['two', { 'If-Match': sha('one') }]] as const) {
      const r = await fetch(`${base}/api/files/a.txt`, {
        method: 'PUT',
        headers: { Authorization: `Bearer ${native}`, 'X-Content-SHA256': sha(content), ...pre },
        body: content,
      });
      assert.equal(r.status, 201);
    }
  });
  after(async () => {
    await server.stop();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  test('static files are public, locked down and limited to the known list', async () => {
    for (const [p, type] of [['/', 'text/html'], ['/app.js', 'text/javascript'], ['/style.css', 'text/css'], ['/logo.svg', 'image/svg+xml']] as const) {
      const r = await fetch(base + p);
      assert.equal(r.status, 200, p);
      assert.ok(r.headers.get('content-type')!.startsWith(type), p);
      assert.match(r.headers.get('content-security-policy')!, /default-src 'none'/);
      await r.arrayBuffer();
    }
    for (const p of ['/tsconfig.json', '/index.html', '/..%2fsrc%2fmain.ts', '/src/main.ts']) assert.equal((await fetch(base + p)).status, 404, p);
  });

  test('login sets a protected cookie and never exposes the token', async () => {
    assert.equal((await post('/api/web-login', { password: 'nope', deviceName: 'x' })).status, 401);
    const { body, setCookie } = await webLogin();
    assert.deepEqual(Object.keys(body), ['deviceId']);
    assert.match(setCookie, /; HttpOnly; SameSite=Strict$/);
    assert.match((await webLogin({ 'X-Forwarded-Proto': 'https' })).setCookie, /; Secure$/);
    cookie = setCookie.split(';')[0]!;
  });

  test('can list, download and follow events', async () => {
    assert.equal((await web('GET', '/api/files')).status, 200);
    assert.equal(await (await web('GET', '/api/files/a.txt')).text(), 'two');
    const { versions } = (await (await web('GET', '/api/files/a.txt/versions')).json()) as { versions: { id: number }[] };
    assert.equal(await (await web('GET', `/api/files/a.txt/versions/${versions[1]!.id}`)).text(), 'one');
    const events = await web('GET', '/api/events');
    assert.equal(events.status, 200);
    await events.body!.cancel();
  });

  test('cannot change anything, with the cookie or with its token as bearer', async () => {
    const token = cookie.split('=')[1]!;
    const auths: Record<string, string>[] = [{ Cookie: cookie }, { Cookie: '', Authorization: `Bearer ${token}` }];
    for (const auth of auths) {
      const attempts = [
        web('PUT', '/api/files/b.txt', { ...auth, 'X-Content-SHA256': sha('x'), 'If-None-Match': '*' }, 'x'),
        web('DELETE', '/api/files/a.txt', { ...auth, 'If-Match': sha('two') }),
        web('POST', '/api/files/a.txt/versions/1/restore', auth),
        web('GET', '/api/devices', auth),
        web('DELETE', '/api/devices/1', auth),
      ];
      for (const r of await Promise.all(attempts)) {
        assert.equal(r.status, 403);
        assert.equal(((await r.json()) as { error: string }).error, 'read_only');
      }
    }
    const { files } = (await (await web('GET', '/api/files')).json()) as { files: { name: string; versionCount: number }[] };
    assert.deepEqual(files.map((f) => [f.name, f.versionCount]), [['a.txt', 2]]);
  });

  test('a full-access token is not accepted as a cookie', async () => {
    assert.equal((await web('GET', '/api/files', { Cookie: `lockstep_session=${native}` })).status, 401);
  });

  test('logout ends the session and clears the cookie', async () => {
    const r = await web('POST', '/api/logout');
    assert.equal(r.status, 200);
    assert.match(r.headers.get('set-cookie')!, /^lockstep_session=;.*Max-Age=0/);
    assert.equal((await web('GET', '/api/files')).status, 401);
  });

  test('sessions end after 24 h of inactivity, native devices do not', async () => {
    cookie = (await webLogin()).setCookie.split(';')[0]!;
    now += 23 * HOUR;
    assert.equal((await web('GET', '/api/files')).status, 200);
    now += 23 * HOUR;
    assert.equal((await web('GET', '/api/files')).status, 200);
    now += 25 * HOUR;
    assert.equal((await web('GET', '/api/files')).status, 401);
    await server.retention();
    assert.deepEqual(server.db.listDevices().map((d) => d.name), ['laptop']);
    assert.equal((await fetch(`${base}/api/files`, { headers: { Authorization: `Bearer ${native}` } })).status, 200);
  });
});

test('devices from before the web client keep full access', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'lockstep-migrate-'));
  const file = path.join(dir, 'lockstep.db');
  const old = new DatabaseSync(file);
  old.exec(`
    CREATE TABLE devices (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, token_hash TEXT NOT NULL UNIQUE,
      created_at INTEGER NOT NULL, last_seen_at INTEGER NOT NULL, revoked_at INTEGER);
    INSERT INTO devices (name, token_hash, created_at, last_seen_at) VALUES ('laptop', 'h', 1, 1);
  `);
  old.close();
  for (let i = 0; i < 2; i++) {
    const db = new Db(file);
    assert.equal(db.deviceByTokenHash('h')!.access, 'full');
    db.close();
  }
  fs.rmSync(dir, { recursive: true, force: true });
});
