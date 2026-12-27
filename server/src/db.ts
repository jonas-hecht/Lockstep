import { DatabaseSync } from 'node:sqlite';

export type FileInfo = {
  name: string;
  sha256: string | null;
  size: number;
  deleted: boolean;
  createdAt: number;
  modifiedAt: number;
  modifiedBy: string;
  versionId: number;
  versionCount: number;
};

export type VersionInfo = {
  id: number;
  sha256: string | null;
  size: number;
  deleted: boolean;
  createdAt: number;
  deviceName: string;
};

export type Access = 'full' | 'read';
export type Device = { id: number; name: string; createdAt: number; lastSeenAt: number; access: Access };

type Row = Record<string, unknown>;

const FILE_SELECT = `
  SELECT f.name, f.created_at, v.id AS version_id, v.sha256, v.size, v.deleted, v.created_at AS modified_at,
         v.device_name, (SELECT COUNT(*) FROM versions c WHERE c.file_name = f.name) AS version_count
  FROM files f JOIN versions v ON v.id = f.head_version_id`;

function toFile(r: Row): FileInfo {
  return {
    name: r.name as string,
    sha256: (r.sha256 as string | null) ?? null,
    size: Number(r.size),
    deleted: Number(r.deleted) === 1,
    createdAt: Number(r.created_at),
    modifiedAt: Number(r.modified_at),
    modifiedBy: r.device_name as string,
    versionId: Number(r.version_id),
    versionCount: Number(r.version_count),
  };
}

function toVersion(r: Row): VersionInfo {
  return {
    id: Number(r.id),
    sha256: (r.sha256 as string | null) ?? null,
    size: Number(r.size),
    deleted: Number(r.deleted) === 1,
    createdAt: Number(r.created_at),
    deviceName: r.device_name as string,
  };
}

function toDevice(r: Row): Device {
  return {
    id: Number(r.id),
    name: r.name as string,
    createdAt: Number(r.created_at),
    lastSeenAt: Number(r.last_seen_at),
    access: r.access as Access,
  };
}

export class Db {
  readonly sql: DatabaseSync;

  constructor(path: string) {
    this.sql = new DatabaseSync(path);
    this.sql.exec(`
      PRAGMA journal_mode = WAL;
      PRAGMA synchronous = FULL;
      PRAGMA foreign_keys = ON;
      CREATE TABLE IF NOT EXISTS devices (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        created_at INTEGER NOT NULL,
        last_seen_at INTEGER NOT NULL,
        revoked_at INTEGER
      );
      CREATE TABLE IF NOT EXISTS files (
        name TEXT PRIMARY KEY,
        created_at INTEGER NOT NULL,
        head_version_id INTEGER NOT NULL
      );
      CREATE TABLE IF NOT EXISTS versions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        file_name TEXT NOT NULL REFERENCES files(name) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED,
        sha256 TEXT,
        size INTEGER NOT NULL,
        deleted INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL,
        device_id INTEGER NOT NULL,
        device_name TEXT NOT NULL
      );
      CREATE INDEX IF NOT EXISTS versions_file ON versions(file_name, id);
      CREATE INDEX IF NOT EXISTS versions_sha ON versions(sha256);
    `);
    const columns = this.sql.prepare('PRAGMA table_info(devices)').all() as Row[];
    if (!columns.some((c) => c.name === 'access')) {
      this.sql.exec("ALTER TABLE devices ADD COLUMN access TEXT NOT NULL DEFAULT 'full'");
    }
  }

  close(): void {
    this.sql.close();
  }

  transaction<T>(fn: () => T): T {
    this.sql.exec('BEGIN IMMEDIATE');
    try {
      const result = fn();
      this.sql.exec('COMMIT');
      return result;
    } catch (e) {
      this.sql.exec('ROLLBACK');
      throw e;
    }
  }

  // --- devices ---

  addDevice(name: string, tokenHash: string, access: Access, now: number): number {
    const r = this.sql
      .prepare('INSERT INTO devices (name, token_hash, access, created_at, last_seen_at) VALUES (?, ?, ?, ?, ?)')
      .run(name, tokenHash, access, now, now);
    return Number(r.lastInsertRowid);
  }

  deviceByTokenHash(tokenHash: string): Device | null {
    const r = this.sql
      .prepare('SELECT id, name, created_at, last_seen_at, access FROM devices WHERE token_hash = ? AND revoked_at IS NULL')
      .get(tokenHash) as Row | undefined;
    return r ? toDevice(r) : null;
  }

  touchDevice(id: number, now: number): void {
    this.sql.prepare('UPDATE devices SET last_seen_at = ? WHERE id = ?').run(now, id);
  }

  listDevices(): Device[] {
    return (
      this.sql.prepare('SELECT id, name, created_at, last_seen_at, access FROM devices WHERE revoked_at IS NULL ORDER BY id').all() as Row[]
    ).map(toDevice);
  }

  revokeDevice(id: number, now: number): boolean {
    return Number(this.sql.prepare('UPDATE devices SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL').run(now, id).changes) > 0;
  }

  revokeIdleReadDevices(lastSeenBefore: number, now: number): void {
    this.sql
      .prepare("UPDATE devices SET revoked_at = ? WHERE access = 'read' AND last_seen_at < ? AND revoked_at IS NULL")
      .run(now, lastSeenBefore);
  }

  // --- files ---

  listFiles(): FileInfo[] {
    return (this.sql.prepare(`${FILE_SELECT} ORDER BY f.name`).all() as Row[]).map(toFile);
  }

  getFile(name: string): FileInfo | null {
    const r = this.sql.prepare(`${FILE_SELECT} WHERE f.name = ?`).get(name) as Row | undefined;
    return r ? toFile(r) : null;
  }

  listVersions(name: string): VersionInfo[] {
    return (
      this.sql
        .prepare('SELECT id, sha256, size, deleted, created_at, device_name FROM versions WHERE file_name = ? ORDER BY id DESC')
        .all(name) as Row[]
    ).map(toVersion);
  }

  getVersion(name: string, id: number): VersionInfo | null {
    const r = this.sql
      .prepare('SELECT id, sha256, size, deleted, created_at, device_name FROM versions WHERE file_name = ? AND id = ?')
      .get(name, id) as Row | undefined;
    return r ? toVersion(r) : null;
  }

  /** Inserts a new head version. Must be called inside a transaction after checking preconditions. */
  addVersion(
    name: string,
    v: { sha256: string | null; size: number; deleted: boolean; device: Device },
    now: number,
  ): void {
    const r = this.sql
      .prepare('INSERT INTO versions (file_name, sha256, size, deleted, created_at, device_id, device_name) VALUES (?, ?, ?, ?, ?, ?, ?)')
      .run(name, v.sha256, v.size, v.deleted ? 1 : 0, now, v.device.id, v.device.name);
    const id = Number(r.lastInsertRowid);
    const existing = this.sql.prepare('SELECT 1 FROM files WHERE name = ?').get(name);
    if (existing) this.sql.prepare('UPDATE files SET head_version_id = ? WHERE name = ?').run(id, name);
    else this.sql.prepare('INSERT INTO files (name, created_at, head_version_id) VALUES (?, ?, ?)').run(name, now, id);
  }

  // --- retention ---

  allVersions(): { id: number; fileName: string; createdAt: number; deleted: boolean; isHead: boolean }[] {
    return (
      this.sql
        .prepare(
          `SELECT v.id, v.file_name, v.created_at, v.deleted, (f.head_version_id = v.id) AS is_head
           FROM versions v JOIN files f ON f.name = v.file_name ORDER BY v.file_name, v.id`,
        )
        .all() as Row[]
    ).map((r) => ({
      id: Number(r.id),
      fileName: r.file_name as string,
      createdAt: Number(r.created_at),
      deleted: Number(r.deleted) === 1,
      isHead: Number(r.is_head) === 1,
    }));
  }

  deleteVersions(ids: number[]): void {
    const stmt = this.sql.prepare('DELETE FROM versions WHERE id = ?');
    for (const id of ids) stmt.run(id);
  }

  deleteFile(name: string): void {
    this.sql.prepare('DELETE FROM versions WHERE file_name = ?').run(name);
    this.sql.prepare('DELETE FROM files WHERE name = ?').run(name);
  }

  referencedBlobs(): Set<string> {
    const rows = this.sql.prepare('SELECT DISTINCT sha256 FROM versions WHERE sha256 IS NOT NULL').all() as Row[];
    return new Set(rows.map((r) => r.sha256 as string));
  }
}
