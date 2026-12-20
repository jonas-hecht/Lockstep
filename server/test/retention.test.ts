import assert from 'node:assert/strict';
import { test } from 'node:test';
import { planRetention } from '../src/retention.ts';

const DAY = 86_400_000;
const now = Date.UTC(2026, 11, 20, 12);

test('keeps everything younger than 30 days and the head', () => {
  const versions = [
    { id: 1, fileName: 'a', createdAt: now - 29 * DAY, deleted: false, isHead: false },
    { id: 2, fileName: 'a', createdAt: now - 29 * DAY + 1, deleted: false, isHead: false },
    { id: 3, fileName: 'a', createdAt: now - 1000 * DAY, deleted: false, isHead: true },
  ];
  assert.deepEqual(planRetention(versions, now), { purgeFiles: [], deleteVersions: [] });
});

test('thins to daily within a year and monthly beyond', () => {
  const t = (d: number, h: number) => Date.UTC(2026, 10, d, h); // November 2026
  const old = (y: number, m: number, d: number) => Date.UTC(y, m, d);
  const versions = [
    { id: 1, fileName: 'a', createdAt: t(1, 8), deleted: false, isHead: false },
    { id: 2, fileName: 'a', createdAt: t(1, 9), deleted: false, isHead: false }, // newest of its day, 49 days old -> kept
    { id: 3, fileName: 'a', createdAt: t(2, 9), deleted: false, isHead: false },
    { id: 4, fileName: 'a', createdAt: old(2025, 0, 5), deleted: false, isHead: false },
    { id: 5, fileName: 'a', createdAt: old(2025, 0, 20), deleted: false, isHead: false }, // newest of Jan 2025
    { id: 6, fileName: 'a', createdAt: now, deleted: false, isHead: true },
  ];
  const plan = planRetention(versions, now);
  assert.deepEqual(plan.deleteVersions.sort(), [1, 4]);
});

test('purges files deleted more than 30 days ago', () => {
  const versions = [
    { id: 1, fileName: 'gone', createdAt: now - 40 * DAY, deleted: false, isHead: false },
    { id: 2, fileName: 'gone', createdAt: now - 31 * DAY, deleted: true, isHead: true },
    { id: 3, fileName: 'recent', createdAt: now - 40 * DAY, deleted: false, isHead: false },
    { id: 4, fileName: 'recent', createdAt: now - 29 * DAY, deleted: true, isHead: true },
  ];
  assert.deepEqual(planRetention(versions, now), { purgeFiles: ['gone'], deleteVersions: [] });
});
