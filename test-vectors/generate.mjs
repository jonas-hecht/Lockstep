// Regenerates the derived KDBX test vectors and manifest.json from the two
// real databases valid-kdbx3.kdbx (KeePassXC) and valid-kdbx4.kdbx (kdbxweb).
// Usage: node test-vectors/generate.mjs
import fs from 'node:fs';
import path from 'node:path';

const dir = path.join(import.meta.dirname, 'kdbx');
const v4 = fs.readFileSync(path.join(dir, 'valid-kdbx4.kdbx'));
const v3 = fs.readFileSync(path.join(dir, 'valid-kdbx3.kdbx'));

const cases = [
  { file: 'valid-kdbx4.kdbx', valid: true },
  { file: 'valid-kdbx3.kdbx', valid: true },
];
function add(file, data, error) {
  fs.writeFileSync(path.join(dir, file), data);
  cases.push({ file, valid: error === null, ...(error ? { error } : {}) });
}

// KDBX4 header end: walk fields with u32 sizes.
let p = 12;
for (;;) {
  const id = v4[p];
  const size = v4.readUInt32LE(p + 1);
  p += 5 + size;
  if (id === 0) break;
}
const v4HeaderEnd = p;

add('empty.kdbx', Buffer.alloc(0), 'empty_file');
add('zeros.kdbx', Buffer.alloc(4096), 'not_kdbx');
add('text.kdbx', Buffer.from('this is not a keepass database\n'), 'not_kdbx');
add('kdb1.kdbx', Buffer.concat([Buffer.from([0x03, 0xd9, 0xa2, 0x9a, 0x65, 0xfb, 0x4b, 0xb5]), Buffer.alloc(120)]), 'not_kdbx');
add('kdbx4-only-signature.kdbx', v4.subarray(0, 8), 'truncated');
add('kdbx4-truncated-in-header.kdbx', v4.subarray(0, 60), 'truncated');
add('kdbx4-truncated-after-header.kdbx', v4.subarray(0, v4HeaderEnd + 40), 'truncated');
add('kdbx4-truncated-half.kdbx', v4.subarray(0, Math.floor(v4.length / 2)), 'truncated');
add('kdbx4-missing-final-block.kdbx', v4.subarray(0, v4.length - 36), 'truncated');
add('kdbx4-truncated-by-1.kdbx', v4.subarray(0, v4.length - 1), 'truncated');
add('kdbx4-trailing-data.kdbx', Buffer.concat([v4, Buffer.from('garbage')]), 'trailing_data');
const flipped = Buffer.from(v4); flipped[20] ^= 0xff;
add('kdbx4-header-corrupt.kdbx', flipped, 'header_corrupt');
const badVersion = Buffer.from(v4); badVersion.writeUInt16LE(5, 10);
add('kdbx-version5.kdbx', badVersion, 'unsupported_version');
add('kdbx3-truncated-by-1.kdbx', v3.subarray(0, v3.length - 1), 'truncated');
add('kdbx3-truncated-in-header.kdbx', v3.subarray(0, 100), 'truncated');
let q = 12;
for (;;) { const id = v3[q]; const size = v3.readUInt16LE(q + 1); q += 3 + size; if (id === 0) break; }
add('kdbx3-header-only.kdbx', v3.subarray(0, q), 'truncated');

fs.writeFileSync(path.join(dir, 'manifest.json'), JSON.stringify({ cases }, null, 2) + '\n');
console.log(`wrote ${cases.length} kdbx cases`);
