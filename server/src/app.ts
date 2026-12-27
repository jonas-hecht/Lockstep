import { mkdirSync } from 'node:fs';
import fs from 'node:fs/promises';
import http, { type IncomingMessage, type ServerResponse } from 'node:http';
import path from 'node:path';
import { bearerToken, cookieToken, newToken, passwordMatches, sessionCookie, tokenHash } from './auth.ts';
import { BlobStore, TooLargeError, type StagedBlob } from './blobs.ts';
import { Db, type Access, type Device, type FileInfo } from './db.ts';
import { isValidFileName } from './names.ts';
import { runRetention } from './retention.ts';
import { validateContent } from './validate.ts';
import { sendWebFile } from './web.ts';

export type Config = {
  dataDir: string;
  password: string;
  maxFileSize: number;
  /** Clock override for tests. */
  now?: () => number;
  log?: (msg: string) => void;
};

class HttpError extends Error {
  readonly status: number;
  readonly code: string;
  readonly extra: Record<string, unknown>;
  constructor(status: number, code: string, message: string, extra: Record<string, unknown> = {}) {
    super(message);
    this.status = status;
    this.code = code;
    this.extra = extra;
  }
}

const SHA_RE = /^[0-9a-f]{64}$/;
const RETENTION_INTERVAL_MS = 6 * 60 * 60 * 1000;
const PING_INTERVAL_MS = 25_000;
const WEB_SESSION_IDLE_MS = 24 * 60 * 60 * 1000;

function sendJson(res: ServerResponse, status: number, body: unknown): void {
  const data = Buffer.from(JSON.stringify(body));
  res.writeHead(status, { 'Content-Type': 'application/json; charset=utf-8', 'Content-Length': data.length, 'Cache-Control': 'no-store' });
  res.end(data);
}

async function readJson(req: IncomingMessage, limit = 64 * 1024): Promise<Record<string, unknown>> {
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const chunk of req as AsyncIterable<Buffer>) {
    size += chunk.length;
    if (size > limit) throw new HttpError(413, 'too_large', 'Request body too large');
    chunks.push(chunk);
  }
  try {
    const value: unknown = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    if (typeof value !== 'object' || value === null || Array.isArray(value)) throw new Error();
    return value as Record<string, unknown>;
  } catch {
    throw new HttpError(400, 'bad_request', 'Body must be a JSON object');
  }
}

/** Parses `"abc…"` / `W/"abc…"` / `abc…` into a lowercase hash. */
function parseEtag(value: string): string {
  const v = value.trim().replace(/^W\//, '').replace(/^"(.*)"$/, '$1').toLowerCase();
  if (!SHA_RE.test(v)) throw new HttpError(400, 'bad_request', 'If-Match must contain a SHA-256 hash');
  return v;
}

export class LockstepServer {
  readonly db: Db;
  readonly blobs: BlobStore;
  readonly http: http.Server;
  private readonly cfg: Required<Config>;
  private readonly subscribers = new Set<ServerResponse>();
  private timers: NodeJS.Timeout[] = [];

  constructor(config: Config) {
    this.cfg = { now: Date.now, log: (m) => console.log(`${new Date().toISOString()} ${m}`), ...config };
    mkdirSync(config.dataDir, { recursive: true });
    this.db = new Db(path.join(config.dataDir, 'lockstep.db'));
    this.blobs = new BlobStore(config.dataDir);
    this.http = http.createServer((req, res) => {
      this.handle(req, res).catch((e: unknown) => this.handleError(res, e));
    });
  }

  async start(port: number, host = '0.0.0.0'): Promise<number> {
    await fs.mkdir(this.cfg.dataDir, { recursive: true });
    await this.blobs.init();
    await this.retention();
    this.timers.push(setInterval(() => void this.retention(), RETENTION_INTERVAL_MS));
    this.timers.push(
      setInterval(() => {
        for (const res of this.subscribers) res.write(': ping\n\n');
      }, PING_INTERVAL_MS),
    );
    await new Promise<void>((resolve) => this.http.listen(port, host, resolve));
    const addr = this.http.address();
    return typeof addr === 'object' && addr ? addr.port : port;
  }

  async stop(): Promise<void> {
    for (const t of this.timers) clearInterval(t);
    for (const res of this.subscribers) res.end();
    this.subscribers.clear();
    this.http.closeAllConnections();
    await new Promise<void>((resolve) => this.http.close(() => resolve()));
    this.db.close();
  }

  async retention(): Promise<void> {
    try {
      const now = this.cfg.now();
      this.db.revokeIdleReadDevices(now - WEB_SESSION_IDLE_MS, now);
      await runRetention(this.db, this.blobs, now, this.cfg.log);
    } catch (e) {
      this.cfg.log(`retention failed: ${String(e)}`);
    }
  }

  private handleError(res: ServerResponse, e: unknown): void {
    if (res.headersSent) {
      res.destroy();
      return;
    }
    if (e instanceof HttpError) {
      sendJson(res, e.status, { error: e.code, message: e.message, ...e.extra });
    } else {
      this.cfg.log(`internal error: ${e instanceof Error ? e.stack : String(e)}`);
      sendJson(res, 500, { error: 'internal', message: 'Internal server error' });
    }
  }

  private authenticate(req: IncomingMessage): Device {
    const bearer = bearerToken(req);
    const token = bearer ?? cookieToken(req);
    const device = token ? this.db.deviceByTokenHash(tokenHash(token)) : null;
    const now = this.cfg.now();
    const expired = device?.access === 'read' && now - device.lastSeenAt > WEB_SESSION_IDLE_MS;
    // Browsers attach cookies on their own, so a cookie must never carry write access (CSRF).
    const writableCookie = !bearer && device?.access === 'full';
    if (!device || expired || writableCookie) throw new HttpError(401, 'unauthorized', 'Missing or invalid token');
    if (now - device.lastSeenAt > 60_000) this.db.touchDevice(device.id, now);
    return device;
  }

  private async handle(req: IncomingMessage, res: ServerResponse): Promise<void> {
    const url = new URL(req.url ?? '/', 'http://localhost');
    let segments: string[];
    try {
      segments = url.pathname.split('/').filter(Boolean).map(decodeURIComponent);
    } catch {
      throw new HttpError(400, 'bad_request', 'Malformed URL');
    }
    const method = req.method ?? 'GET';
    if (segments[0] !== 'api') {
      if (method === 'GET' && sendWebFile(res, url.pathname)) return;
      throw new HttpError(404, 'not_found', 'Not found');
    }
    const [, resource, name, sub, idStr, action] = segments;

    if (resource === 'health' && segments.length === 2 && method === 'GET') return sendJson(res, 200, { ok: true });
    if (resource === 'login' && segments.length === 2 && method === 'POST') return this.login(req, res, 'full');
    if (resource === 'web-login' && segments.length === 2 && method === 'POST') return this.login(req, res, 'read');

    const device = this.authenticate(req);
    if (device.access === 'read') {
      const reading = method === 'GET' && (resource === 'files' || resource === 'events');
      const leaving = method === 'POST' && resource === 'logout';
      if (!reading && !leaving) throw new HttpError(403, 'read_only', 'This session can only read and download');
    }

    if (resource === 'logout' && segments.length === 2 && method === 'POST') {
      this.db.revokeDevice(device.id, this.cfg.now());
      if (device.access === 'read') res.setHeader('Set-Cookie', sessionCookie(req, null));
      return sendJson(res, 200, { ok: true });
    }
    if (resource === 'devices') {
      if (segments.length === 2 && method === 'GET') return sendJson(res, 200, { devices: this.db.listDevices(), currentDeviceId: device.id });
      if (segments.length === 3 && method === 'DELETE') {
        if (!this.db.revokeDevice(Number(name), this.cfg.now())) throw new HttpError(404, 'not_found', 'Unknown device');
        return sendJson(res, 200, { ok: true });
      }
    }
    if (resource === 'events' && segments.length === 2 && method === 'GET') return this.events(req, res);
    if (resource === 'files') {
      if (segments.length === 2 && method === 'GET') {
        return sendJson(res, 200, { files: this.db.listFiles(), serverTime: this.cfg.now() });
      }
      if (name === undefined || !isValidFileName(name)) throw new HttpError(400, 'invalid_name', 'Invalid file name');
      if (segments.length === 3) {
        if (method === 'GET') return this.download(res, name);
        if (method === 'PUT') return this.upload(req, res, name, device);
        if (method === 'DELETE') return this.remove(req, res, name, device);
      }
      if (sub === 'versions') {
        if (segments.length === 4 && method === 'GET') {
          if (!this.db.getFile(name)) throw new HttpError(404, 'not_found', 'Unknown file');
          return sendJson(res, 200, { versions: this.db.listVersions(name) });
        }
        const id = Number(idStr);
        if (!Number.isSafeInteger(id)) throw new HttpError(400, 'bad_request', 'Invalid version id');
        if (segments.length === 5 && method === 'GET') return this.downloadVersion(res, name, id);
        if (segments.length === 6 && action === 'restore' && method === 'POST') return this.restore(res, name, id, device);
      }
    }
    throw new HttpError(404, 'not_found', 'Not found');
  }

  private async login(req: IncomingMessage, res: ServerResponse, access: Access): Promise<void> {
    const body = await readJson(req);
    const password = body.password;
    const deviceName = typeof body.deviceName === 'string' ? body.deviceName.trim().slice(0, 64) : '';
    if (typeof password !== 'string' || !deviceName) {
      throw new HttpError(400, 'bad_request', 'password and deviceName are required');
    }
    if (!passwordMatches(this.cfg.password, password)) throw new HttpError(401, 'wrong_password', 'Wrong password');
    const token = newToken();
    const deviceId = this.db.addDevice(deviceName, tokenHash(token), access, this.cfg.now());
    this.cfg.log(`login: new ${access === 'read' ? 'web session' : 'device'} "${deviceName}" (#${deviceId})`);
    if (access === 'read') {
      res.setHeader('Set-Cookie', sessionCookie(req, token));
      return sendJson(res, 201, { deviceId });
    }
    sendJson(res, 201, { token, deviceId });
  }

  private events(req: IncomingMessage, res: ServerResponse): void {
    res.writeHead(200, {
      'Content-Type': 'text/event-stream; charset=utf-8',
      'Cache-Control': 'no-store',
      Connection: 'keep-alive',
      'X-Accel-Buffering': 'no',
    });
    res.write('retry: 5000\n\n');
    res.write(`event: change\ndata: ${JSON.stringify({ name: null, versionId: null })}\n\n`);
    this.subscribers.add(res);
    req.on('close', () => this.subscribers.delete(res));
  }

  private broadcast(file: FileInfo): void {
    const msg = `event: change\ndata: ${JSON.stringify({ name: file.name, versionId: file.versionId })}\n\n`;
    for (const res of this.subscribers) res.write(msg);
  }

  private async sendBlob(res: ServerResponse, sha256: string, size: number): Promise<void> {
    const stream = this.blobs.open(sha256);
    await new Promise<void>((resolve, reject) => {
      stream.once('open', () => resolve());
      stream.once('error', reject);
    }).catch((e: unknown) => {
      throw new HttpError(500, 'blob_missing', `Stored content is unavailable: ${String(e)}`);
    });
    res.writeHead(200, {
      'Content-Type': 'application/octet-stream',
      'Content-Length': size,
      ETag: `"${sha256}"`,
      'X-Content-SHA256': sha256,
      'X-Content-Type-Options': 'nosniff',
      'Cache-Control': 'no-store',
    });
    stream.pipe(res);
    await new Promise<void>((resolve) => res.on('close', () => resolve()));
  }

  private async download(res: ServerResponse, name: string): Promise<void> {
    const file = this.db.getFile(name);
    if (!file || file.deleted || !file.sha256) throw new HttpError(404, 'not_found', 'Unknown or deleted file');
    await this.sendBlob(res, file.sha256, file.size);
  }

  private async downloadVersion(res: ServerResponse, name: string, id: number): Promise<void> {
    const v = this.db.getVersion(name, id);
    if (!v || v.deleted || !v.sha256) throw new HttpError(404, 'not_found', 'Unknown version');
    await this.sendBlob(res, v.sha256, v.size);
  }

  /** Throws 409 unless the precondition matches the current head. */
  private checkPrecondition(name: string, ifMatch: string | null, ifNoneMatch: boolean): FileInfo | null {
    const current = this.db.getFile(name);
    const ok = ifNoneMatch ? !current || current.deleted : !!current && !current.deleted && current.sha256 === ifMatch;
    if (!ok) throw new HttpError(409, 'conflict', 'The file was changed by another device', { current });
    return current;
  }

  private parsePreconditions(req: IncomingMessage): { ifMatch: string | null; ifNoneMatch: boolean } {
    const im = req.headers['if-match'];
    const inm = req.headers['if-none-match'];
    if (im && inm) throw new HttpError(400, 'bad_request', 'Send either If-Match or If-None-Match, not both');
    if (inm !== undefined) {
      if (inm.trim() !== '*') throw new HttpError(400, 'bad_request', 'If-None-Match must be *');
      return { ifMatch: null, ifNoneMatch: true };
    }
    if (im !== undefined) return { ifMatch: parseEtag(im), ifNoneMatch: false };
    throw new HttpError(428, 'precondition_required', 'If-Match or If-None-Match: * is required');
  }

  private async upload(req: IncomingMessage, res: ServerResponse, name: string, device: Device): Promise<void> {
    const pre = this.parsePreconditions(req);
    const claimed = String(req.headers['x-content-sha256'] ?? '').toLowerCase();
    if (!SHA_RE.test(claimed)) throw new HttpError(400, 'bad_request', 'X-Content-SHA256 header is required');
    const declared = Number(req.headers['content-length'] ?? NaN);
    if (declared > this.cfg.maxFileSize) throw new HttpError(413, 'too_large', `File exceeds ${this.cfg.maxFileSize} bytes`);

    // Fail fast before receiving the body; re-checked atomically below.
    const early = this.db.getFile(name);
    if (early && !early.deleted && early.sha256 === claimed) {
      // Identical content is already head (e.g. retry after a lost response): nothing to do.
      req.resume();
      return sendJson(res, 200, early);
    }
    this.checkPrecondition(name, pre.ifMatch, pre.ifNoneMatch);

    let staged: StagedBlob;
    try {
      staged = await this.blobs.stage(req, this.cfg.maxFileSize);
    } catch (e) {
      if (e instanceof TooLargeError) throw new HttpError(413, 'too_large', e.message);
      throw new HttpError(400, 'upload_aborted', `Upload incomplete: ${String(e)}`);
    }
    try {
      if (staged.sha256 !== claimed) {
        throw new HttpError(422, 'hash_mismatch', 'Received content does not match X-Content-SHA256; nothing was stored');
      }
      const content = await fs.readFile(staged.tmpPath);
      const v = validateContent(name, content);
      if (!v.ok) {
        this.cfg.log(`rejected upload of "${name}" from ${device.name}: ${v.error}`);
        throw new HttpError(422, 'validation_failed', v.message, { reason: v.error });
      }
      const result = await this.blobs.withLock(async () => {
        await this.blobs.commit(staged);
        return this.db.transaction(() => {
          const current = this.db.getFile(name);
          if (current && !current.deleted && current.sha256 === staged.sha256) return { status: 200, file: current };
          this.checkPrecondition(name, pre.ifMatch, pre.ifNoneMatch);
          this.db.addVersion(name, { sha256: staged.sha256, size: staged.size, deleted: false, device }, this.cfg.now());
          return { status: 201, file: this.db.getFile(name)! };
        });
      });
      if (result.status === 201) {
        this.cfg.log(`stored "${name}" (${staged.size} bytes, ${staged.sha256.slice(0, 12)}) from ${device.name}`);
        this.broadcast(result.file);
      }
      sendJson(res, result.status, result.file);
    } finally {
      await this.blobs.discard(staged);
    }
  }

  private async remove(req: IncomingMessage, res: ServerResponse, name: string, device: Device): Promise<void> {
    const im = req.headers['if-match'];
    if (!im) throw new HttpError(428, 'precondition_required', 'If-Match is required');
    const base = parseEtag(im);
    const current = this.db.getFile(name);
    if (!current || current.deleted) throw new HttpError(404, 'not_found', 'Unknown or deleted file');
    const file = this.db.transaction(() => {
      this.checkPrecondition(name, base, false);
      this.db.addVersion(name, { sha256: null, size: 0, deleted: true, device }, this.cfg.now());
      return this.db.getFile(name)!;
    });
    this.cfg.log(`deleted "${name}" by ${device.name}`);
    this.broadcast(file);
    sendJson(res, 200, file);
  }

  private async restore(res: ServerResponse, name: string, id: number, device: Device): Promise<void> {
    const file = await this.blobs.withLock(async () => {
      const v = this.db.getVersion(name, id);
      if (!v) throw new HttpError(404, 'not_found', 'Unknown version');
      if (v.deleted || !v.sha256) throw new HttpError(400, 'bad_request', 'Cannot restore a deletion');
      const sha256 = v.sha256;
      if (!(await this.blobs.verify(sha256))) throw new HttpError(500, 'blob_corrupt', 'Stored content of this version is corrupt');
      return this.db.transaction(() => {
        this.db.addVersion(name, { sha256, size: v.size, deleted: false, device }, this.cfg.now());
        return this.db.getFile(name)!;
      });
    });
    this.cfg.log(`restored "${name}" to version #${id} by ${device.name}`);
    this.broadcast(file);
    sendJson(res, 201, file);
  }
}
