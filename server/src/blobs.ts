// Content-addressed, write-once blob store: <dataDir>/blobs/ab/abcdef…
import { createHash, randomBytes } from 'node:crypto';
import { createReadStream, createWriteStream, type ReadStream } from 'node:fs';
import fs from 'node:fs/promises';
import path from 'node:path';
import type { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';
import { Transform } from 'node:stream';

export class TooLargeError extends Error {}

export type StagedBlob = { tmpPath: string; sha256: string; size: number };

export class BlobStore {
  readonly blobDir: string;
  readonly tmpDir: string;
  private lockChain: Promise<unknown> = Promise.resolve();

  constructor(dataDir: string) {
    this.blobDir = path.join(dataDir, 'blobs');
    this.tmpDir = path.join(dataDir, 'tmp');
  }

  async init(): Promise<void> {
    await fs.mkdir(this.blobDir, { recursive: true });
    await fs.rm(this.tmpDir, { recursive: true, force: true });
    await fs.mkdir(this.tmpDir, { recursive: true });
  }

  /** Serializes blob commits (incl. the DB insert that references them) with garbage collection. */
  withLock<T>(fn: () => Promise<T>): Promise<T> {
    const run = this.lockChain.then(fn, fn);
    this.lockChain = run.catch(() => undefined);
    return run;
  }

  pathOf(sha256: string): string {
    return path.join(this.blobDir, sha256.slice(0, 2), sha256);
  }

  /** Streams `body` into a temp file, hashing it; the file is fsynced before returning. */
  async stage(body: Readable, maxSize: number): Promise<StagedBlob> {
    const tmpPath = path.join(this.tmpDir, randomBytes(12).toString('hex'));
    const hash = createHash('sha256');
    let size = 0;
    const counter = new Transform({
      transform(chunk: Buffer, _enc, cb) {
        size += chunk.length;
        if (size > maxSize) return cb(new TooLargeError(`File exceeds ${maxSize} bytes`));
        hash.update(chunk);
        cb(null, chunk);
      },
    });
    try {
      await pipeline(body, counter, createWriteStream(tmpPath, { flags: 'wx', mode: 0o600 }));
      const fh = await fs.open(tmpPath, 'r');
      try {
        await fh.sync();
      } finally {
        await fh.close();
      }
    } catch (e) {
      await fs.rm(tmpPath, { force: true });
      throw e;
    }
    return { tmpPath, sha256: hash.digest('hex'), size };
  }

  /** Moves a staged blob into the store (idempotent for identical content). */
  async commit(staged: StagedBlob): Promise<void> {
    const target = this.pathOf(staged.sha256);
    const dir = path.dirname(target);
    await fs.mkdir(dir, { recursive: true });
    if (await this.exists(staged.sha256)) {
      await fs.rm(staged.tmpPath, { force: true });
      return;
    }
    await fs.rename(staged.tmpPath, target);
    await fs.chmod(target, 0o400);
    const dh = await fs.open(dir, 'r');
    try {
      await dh.sync();
    } finally {
      await dh.close();
    }
  }

  async discard(staged: StagedBlob): Promise<void> {
    await fs.rm(staged.tmpPath, { force: true });
  }

  async exists(sha256: string): Promise<boolean> {
    try {
      await fs.access(this.pathOf(sha256));
      return true;
    } catch {
      return false;
    }
  }

  open(sha256: string): ReadStream {
    return createReadStream(this.pathOf(sha256));
  }

  async readAll(sha256: string): Promise<Buffer> {
    return fs.readFile(this.pathOf(sha256));
  }

  async list(): Promise<{ sha256: string; mtimeMs: number }[]> {
    const out: { sha256: string; mtimeMs: number }[] = [];
    for (const sub of await fs.readdir(this.blobDir)) {
      const subDir = path.join(this.blobDir, sub);
      for (const name of await fs.readdir(subDir)) {
        const st = await fs.stat(path.join(subDir, name));
        out.push({ sha256: name, mtimeMs: st.mtimeMs });
      }
    }
    return out;
  }

  async remove(sha256: string): Promise<void> {
    await fs.rm(this.pathOf(sha256), { force: true });
  }

  /** Re-hashes a stored blob; returns false on bit rot. */
  async verify(sha256: string): Promise<boolean> {
    const hash = createHash('sha256');
    await pipeline(this.open(sha256), hash);
    return hash.digest('hex') === sha256;
  }
}
