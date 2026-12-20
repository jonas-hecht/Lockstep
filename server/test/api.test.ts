import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { after, before, describe, test } from 'node:test';
import { LockstepServer } from '../src/app.ts';
import { hashPassword } from '../src/auth.ts';

const sha = (b: Buffer | string) => createHash('sha256').update(b).digest('hex');
const vectors = path.join(import.meta.dirname, '../../test-vectors/kdbx');
const kdbx4 = fs.readFileSync(path.join(vectors, 'valid-kdbx4.kdbx'));
const kdbx3 = fs.readFileSync(path.join(vectors, 'valid-kdbx3.kdbx'));
const truncated = fs.readFileSync(path.join(vectors, 'kdbx4-truncated-by-1.kdbx'));

describe('HTTP API', () => {
  let server: LockstepServer;
  let base: string;
  let dataDir: string;
  let token: string;
  let token2: string;

  const req = (method: string, p: string, opts: { token?: string | null; headers?: Record<string, string>; body?: BodyInit | Buffer } = {}) => {
    const t = opts.token === undefined ? token : opts.token;
    return fetch(base + p, {
      method,
      headers: { ...(t ? { Authorization: `Bearer ${t}` } : {}), ...opts.headers },
      body: Buffer.isBuffer(opts.body) ? new Uint8Array(opts.body) : opts.body,
    });
  };
  const put = (name: string, body: Buffer, pre: Record<string, string>, t?: string) =>
    req('PUT', `/api/files/${encodeURIComponent(name)}`, { token: t, body, headers: { 'X-Content-SHA256': sha(body), ...pre } });

  before(async () => {
    dataDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lockstep-test-'));
    server = new LockstepServer({ dataDir, passwordHash: await hashPassword('correct horse'), maxFileSize: 1024 * 1024, log: () => {} });
    const port = await server.start(0, '127.0.0.1');
    base = `http://127.0.0.1:${port}`;
  });
  after(async () => {
    await server.stop();
    fs.rmSync(dataDir, { recursive: true, force: true });
  });

  test('health is public, everything else needs a token', async () => {
    assert.equal((await req('GET', '/api/health', { token: null })).status, 200);
    assert.equal((await req('GET', '/api/files', { token: null })).status, 401);
    assert.equal((await req('GET', '/api/files', { token: 'bogus' })).status, 401);
  });

  test('login', async () => {
    const bad = await req('POST', '/api/login', { token: null, body: JSON.stringify({ password: 'nope', deviceName: 'x' }) });
    assert.equal(bad.status, 401);
    const ok = await req('POST', '/api/login', { token: null, body: JSON.stringify({ password: 'correct horse', deviceName: 'laptop' }) });
    assert.equal(ok.status, 201);
    token = ((await ok.json()) as { token: string }).token;
    const ok2 = await req('POST', '/api/login', { token: null, body: JSON.stringify({ password: 'correct horse', deviceName: 'phone' }) });
    token2 = ((await ok2.json()) as { token: string }).token;
    assert.equal((await req('GET', '/api/files')).status, 200);
  });

  test('create, download and list', async () => {
    assert.equal((await req('PUT', '/api/files/db.kdbx', { body: kdbx4, headers: { 'X-Content-SHA256': sha(kdbx4) } })).status, 428);
    const r = await put('db.kdbx', kdbx4, { 'If-None-Match': '*' });
    assert.equal(r.status, 201);
    const file = (await r.json()) as Record<string, unknown>;
    assert.equal(file.sha256, sha(kdbx4));
    assert.equal(file.modifiedBy, 'laptop');
    const d = await req('GET', '/api/files/db.kdbx');
    assert.equal(d.headers.get('x-content-sha256'), sha(kdbx4));
    assert.ok(Buffer.from(await d.arrayBuffer()).equals(kdbx4));
    const list = (await (await req('GET', '/api/files')).json()) as { files: Record<string, unknown>[] };
    assert.equal(list.files.length, 1);
    assert.equal(list.files[0]!.versionCount, 1);
  });

  test('second create of an existing file conflicts', async () => {
    const r = await put('db.kdbx', kdbx3, { 'If-None-Match': '*' }, token2);
    assert.equal(r.status, 409);
    const body = (await r.json()) as { current: { sha256: string } };
    assert.equal(body.current.sha256, sha(kdbx4));
  });

  test('update with stale base conflicts, with correct base succeeds', async () => {
    assert.equal((await put('db.kdbx', kdbx3, { 'If-Match': `"${sha('other')}"` })).status, 409);
    const r = await put('db.kdbx', kdbx3, { 'If-Match': `"${sha(kdbx4)}"` }, token2);
    assert.equal(r.status, 201);
    assert.equal(((await r.json()) as { modifiedBy: string }).modifiedBy, 'phone');
    // the laptop still thinks the base is kdbx4 -> conflict, nothing overwritten
    assert.equal((await put('db.kdbx', kdbx4, { 'If-Match': `"${sha(kdbx4)}"` })).status, 409);
  });

  test('re-upload of identical content is idempotent', async () => {
    const r = await put('db.kdbx', kdbx3, { 'If-Match': `"${sha(kdbx4)}"` });
    assert.equal(r.status, 200);
    const versions = (await (await req('GET', '/api/files/db.kdbx/versions')).json()) as { versions: unknown[] };
    assert.equal(versions.versions.length, 2);
  });

  test('corrupt content is rejected and nothing is stored', async () => {
    const r = await put('db.kdbx', truncated, { 'If-Match': `"${sha(kdbx3)}"` });
    assert.equal(r.status, 422);
    assert.equal(((await r.json()) as { reason: string }).reason, 'truncated');
    const empty = await put('notes.txt', Buffer.alloc(0), { 'If-None-Match': '*' });
    assert.equal(empty.status, 422);
    const head = (await (await req('GET', '/api/files')).json()) as { files: { name: string; sha256: string }[] };
    assert.equal(head.files.find((f) => f.name === 'db.kdbx')!.sha256, sha(kdbx3));
    assert.equal(head.files.find((f) => f.name === 'notes.txt'), undefined);
  });

  test('hash mismatch is rejected', async () => {
    const r = await req('PUT', '/api/files/db.kdbx', {
      body: kdbx4,
      headers: { 'X-Content-SHA256': sha('something else'), 'If-Match': `"${sha(kdbx3)}"` },
    });
    assert.equal(r.status, 422);
    assert.equal(((await r.json()) as { error: string }).error, 'hash_mismatch');
  });

  test('invalid names and oversize files', async () => {
    assert.equal((await put('.hidden', Buffer.from('x'), { 'If-None-Match': '*' })).status, 400);
    assert.equal((await req('GET', '/api/files/a%2Fb')).status, 400);
    assert.equal((await put('big.bin', Buffer.alloc(1024 * 1024 + 1, 1), { 'If-None-Match': '*' })).status, 413);
  });

  test('versions and restore', async () => {
    const { versions } = (await (await req('GET', '/api/files/db.kdbx/versions')).json()) as {
      versions: { id: number; sha256: string; deviceName: string }[];
    };
    assert.deepEqual(versions.map((v) => v.deviceName), ['phone', 'laptop']);
    const first = versions[1]!;
    const v = await req('GET', `/api/files/db.kdbx/versions/${first.id}`);
    assert.ok(Buffer.from(await v.arrayBuffer()).equals(kdbx4));
    const r = await req('POST', `/api/files/db.kdbx/versions/${first.id}/restore`);
    assert.equal(r.status, 201);
    const file = (await r.json()) as { sha256: string; versionCount: number };
    assert.equal(file.sha256, sha(kdbx4));
    assert.equal(file.versionCount, 3);
  });

  test('delete needs the right base, then file can be re-created', async () => {
    assert.equal((await req('DELETE', '/api/files/db.kdbx')).status, 428);
    assert.equal((await req('DELETE', '/api/files/db.kdbx', { headers: { 'If-Match': sha(kdbx3) } })).status, 409);
    const r = await req('DELETE', '/api/files/db.kdbx', { headers: { 'If-Match': `"${sha(kdbx4)}"` } });
    assert.equal(r.status, 200);
    assert.equal(((await r.json()) as { deleted: boolean }).deleted, true);
    assert.equal((await req('GET', '/api/files/db.kdbx')).status, 404);
    assert.equal((await put('db.kdbx', kdbx4, { 'If-Match': `"${sha(kdbx4)}"` })).status, 409);
    assert.equal((await put('db.kdbx', kdbx3, { 'If-None-Match': '*' })).status, 201);
  });

  test('events stream announces changes', async () => {
    const res = await req('GET', '/api/events', { headers: {}, token });
    assert.equal(res.headers.get('content-type'), 'text/event-stream; charset=utf-8');
    const reader = res.body!.getReader();
    let text = '';
    const read = async (until: string) => {
      while (!text.includes(until)) text += new TextDecoder().decode((await reader.read()).value);
    };
    await read('event: change');
    await put('events.txt', Buffer.from('hello'), { 'If-None-Match': '*' });
    await read('"events.txt"');
    await reader.cancel();
  });

  test('devices can be listed and revoked; logout revokes own token', async () => {
    const { devices } = (await (await req('GET', '/api/devices')).json()) as { devices: { id: number; name: string }[] };
    assert.deepEqual(devices.map((d) => d.name), ['laptop', 'phone']);
    assert.equal((await req('DELETE', `/api/devices/${devices[1]!.id}`)).status, 200);
    assert.equal((await req('GET', '/api/files', { token: token2 })).status, 401);
    assert.equal((await req('POST', '/api/logout')).status, 200);
    assert.equal((await req('GET', '/api/files')).status, 401);
  });

  test('data survives a restart', async () => {
    await server.stop();
    server = new LockstepServer({ dataDir, passwordHash: await hashPassword('correct horse'), maxFileSize: 1024 * 1024, log: () => {} });
    const port = await server.start(0, '127.0.0.1');
    base = `http://127.0.0.1:${port}`;
    const ok = await req('POST', '/api/login', { token: null, body: JSON.stringify({ password: 'correct horse', deviceName: 'laptop' }) });
    token = ((await ok.json()) as { token: string }).token;
    const d = await req('GET', '/api/files/db.kdbx');
    assert.ok(Buffer.from(await d.arrayBuffer()).equals(kdbx3));
  });
});
