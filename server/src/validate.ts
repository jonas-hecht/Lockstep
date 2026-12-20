// Content validation shared by server and clients (see docs/protocol.md, "Validation").
// Checks KeePass databases for structural completeness without the master password.
import { createHash } from 'node:crypto';

export type ValidationError =
  | 'empty_file'
  | 'not_kdbx'
  | 'unsupported_version'
  | 'truncated'
  | 'header_corrupt'
  | 'trailing_data'
  | 'invalid_block';

export type ValidationResult = { ok: true } | { ok: false; error: ValidationError; message: string };

const SIG1 = 0x9aa2d903;
const SIG2 = 0xb54bfb67;
const CIPHER_AES = '31c1f2e6bf714350be5805216afc5aff';
const CIPHER_TWOFISH = 'ad68f29f576f4bb9a36ad47af965346c';

const fail = (error: ValidationError, message: string): ValidationResult => ({ ok: false, error, message });

export function validateContent(name: string, data: Uint8Array): ValidationResult {
  if (data.length === 0) return fail('empty_file', 'File is empty');
  if (name.toLowerCase().endsWith('.kdbx')) return validateKdbx(data);
  return { ok: true };
}

export function validateKdbx(data: Uint8Array): ValidationResult {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  if (data.length < 8 || view.getUint32(0, true) !== SIG1 || view.getUint32(4, true) !== SIG2) {
    if (data.length >= 4 && data.length < 8 && view.getUint32(0, true) === SIG1) {
      return fail('truncated', 'File ends inside the KeePass signature');
    }
    return fail('not_kdbx', 'Not a KeePass 2.x database (wrong signature)');
  }
  if (data.length < 12) return fail('truncated', 'File ends before the version field');
  const major = view.getUint16(10, true);
  if (major !== 3 && major !== 4) return fail('unsupported_version', `Unsupported KDBX major version ${major}`);

  const sizeLen = major === 4 ? 4 : 2;
  let pos = 12;
  let cipher: string | null = null;
  for (;;) {
    if (pos + 1 + sizeLen > data.length) return fail('truncated', 'File ends inside the header');
    const id = data[pos]!;
    const size = sizeLen === 4 ? view.getUint32(pos + 1, true) : view.getUint16(pos + 1, true);
    const start = pos + 1 + sizeLen;
    if (start + size > data.length) return fail('truncated', 'File ends inside a header field');
    if (id === 2 && size === 16) cipher = Buffer.from(data.subarray(start, start + 16)).toString('hex');
    pos = start + size;
    if (id === 0) break;
  }
  const headerEnd = pos;

  if (major === 3) {
    const payload = data.length - headerEnd;
    if (payload <= 0) return fail('truncated', 'Database has no encrypted payload');
    if ((cipher === CIPHER_AES || cipher === CIPHER_TWOFISH) && payload % 16 !== 0) {
      return fail('truncated', 'Encrypted payload is not a whole number of cipher blocks');
    }
    return { ok: true };
  }

  // KDBX 4: SHA-256(header) + HMAC(header), then the HMAC block stream.
  if (headerEnd + 64 > data.length) return fail('truncated', 'File ends inside the header checksum');
  const expected = data.subarray(headerEnd, headerEnd + 32);
  const actual = createHash('sha256').update(data.subarray(0, headerEnd)).digest();
  if (!actual.equals(expected)) return fail('header_corrupt', 'Header checksum does not match');
  pos = headerEnd + 64;
  for (;;) {
    if (pos + 36 > data.length) return fail('truncated', 'File ends before the final block');
    const len = view.getInt32(pos + 32, true);
    if (len < 0) return fail('invalid_block', 'Negative block length');
    pos += 36;
    if (len === 0) break;
    if (pos + len > data.length) return fail('truncated', 'File ends inside a data block');
    pos += len;
  }
  if (pos !== data.length) return fail('trailing_data', 'Unexpected data after the final block');
  return { ok: true };
}
