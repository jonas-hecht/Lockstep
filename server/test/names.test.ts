import assert from 'node:assert/strict';
import { test } from 'node:test';
import { isValidFileName } from '../src/names.ts';

test('file names', () => {
  for (const ok of ['Passwords.kdbx', 'a', 'Über Datei (1).txt', 'x'.repeat(200)]) assert.ok(isValidFileName(ok), ok);
  for (const bad of ['', '.', '..', '.hidden', 'a/b', 'a\\b', 'tab\there', 'end~', 'end.', 'end ', 'x'.repeat(201), 'ü'.repeat(101)])
    assert.ok(!isValidFileName(bad), bad);
});
