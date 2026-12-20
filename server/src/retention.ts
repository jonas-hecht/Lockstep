// Retention policy, see docs/protocol.md "Retention (server)".
import type { BlobStore } from './blobs.ts';
import type { Db } from './db.ts';

const DAY = 24 * 60 * 60 * 1000;
export const KEEP_ALL_MS = 30 * DAY;
export const KEEP_DAILY_MS = 365 * DAY;
export const TOMBSTONE_MS = 30 * DAY;
/** Unreferenced blobs younger than this are left alone (extra safety margin). */
const BLOB_GRACE_MS = 60 * 60 * 1000;

type V = { id: number; fileName: string; createdAt: number; deleted: boolean; isHead: boolean };

export type RetentionPlan = { purgeFiles: string[]; deleteVersions: number[] };

export function planRetention(versions: V[], now: number): RetentionPlan {
  const byFile = new Map<string, V[]>();
  for (const v of versions) {
    const list = byFile.get(v.fileName) ?? [];
    list.push(v);
    byFile.set(v.fileName, list);
  }
  const plan: RetentionPlan = { purgeFiles: [], deleteVersions: [] };
  for (const [name, list] of byFile) {
    const head = list.find((v) => v.isHead);
    if (head && head.deleted && now - head.createdAt > TOMBSTONE_MS) {
      plan.purgeFiles.push(name);
      continue;
    }
    const keep = new Set<number>();
    const newestOfDay = new Map<string, V>();
    const newestOfMonth = new Map<string, V>();
    for (const v of list) {
      if (v.isHead || now - v.createdAt <= KEEP_ALL_MS) keep.add(v.id);
      const iso = new Date(v.createdAt).toISOString();
      const day = iso.slice(0, 10);
      const month = iso.slice(0, 7);
      const d = newestOfDay.get(day);
      if (!d || v.createdAt > d.createdAt || (v.createdAt === d.createdAt && v.id > d.id)) newestOfDay.set(day, v);
      const m = newestOfMonth.get(month);
      if (!m || v.createdAt > m.createdAt || (v.createdAt === m.createdAt && v.id > m.id)) newestOfMonth.set(month, v);
    }
    for (const v of newestOfDay.values()) if (now - v.createdAt <= KEEP_DAILY_MS) keep.add(v.id);
    for (const v of newestOfMonth.values()) keep.add(v.id);
    for (const v of list) if (!keep.has(v.id)) plan.deleteVersions.push(v.id);
  }
  return plan;
}

export async function runRetention(db: Db, blobs: BlobStore, now: number, log: (msg: string) => void): Promise<void> {
  const plan = planRetention(db.allVersions(), now);
  if (plan.purgeFiles.length || plan.deleteVersions.length) {
    db.transaction(() => {
      for (const name of plan.purgeFiles) db.deleteFile(name);
      db.deleteVersions(plan.deleteVersions);
    });
    log(`retention: purged ${plan.purgeFiles.length} deleted file(s), ${plan.deleteVersions.length} old version(s)`);
  }
  await blobs.withLock(() => sweepBlobs(db, blobs, now, log));
}

async function sweepBlobs(db: Db, blobs: BlobStore, now: number, log: (msg: string) => void): Promise<void> {
  const referenced = db.referencedBlobs();
  let removed = 0;
  let corrupt = 0;
  for (const blob of await blobs.list()) {
    if (referenced.has(blob.sha256)) {
      if (!(await blobs.verify(blob.sha256))) {
        corrupt++;
        log(`ERROR: blob ${blob.sha256} is corrupt on disk (hash mismatch). Restore it from a backup of the data volume.`);
      }
      continue;
    }
    if (now - blob.mtimeMs < BLOB_GRACE_MS) continue;
    await blobs.remove(blob.sha256);
    removed++;
  }
  if (removed) log(`retention: removed ${removed} unreferenced blob(s)`);
  if (corrupt) log(`retention: ${corrupt} corrupt blob(s) found`);
}
