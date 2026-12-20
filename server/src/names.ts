// File name rules, see docs/protocol.md "File names".
const MAX_BYTES = 200;

export function isValidFileName(name: string): boolean {
  if (name.length === 0 || Buffer.byteLength(name, 'utf8') > MAX_BYTES) return false;
  if (name === '.' || name === '..' || name.startsWith('.')) return false;
  if (name.endsWith('~') || name.endsWith(' ') || name.endsWith('.')) return false;
  // eslint-disable-next-line no-control-regex
  if (/[\/\\\u0000-\u001f\u007f]/.test(name)) return false;
  return true;
}
