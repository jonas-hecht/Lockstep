import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { validateContent } from '../src/validate.ts';

const dir = path.join(import.meta.dirname, '../../test-vectors/kdbx');
const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'manifest.json'), 'utf8')) as {
  cases: { file: string; valid: boolean; error?: string }[];
};

for (const c of manifest.cases) {
  test(`kdbx vector ${c.file}`, () => {
    const r = validateContent(c.file, fs.readFileSync(path.join(dir, c.file)));
    if (c.valid) assert.deepEqual(r, { ok: true });
    else assert.equal(r.ok ? 'ok' : r.error, c.error);
  });
}

test('non-kdbx files only need to be non-empty', () => {
  assert.deepEqual(validateContent('notes.txt', Buffer.from('x')), { ok: true });
  assert.equal(validateContent('notes.txt', Buffer.alloc(0)).ok, false);
  assert.equal(validateContent('DB.KDBX', Buffer.from('nope')).ok, false);
});
