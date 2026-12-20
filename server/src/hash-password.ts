// Prints an Argon2id hash for LOCKSTEP_PASSWORD_HASH(_FILE).
// Usage: node src/hash-password.ts            (prompts, input hidden)
//        echo -n 'secret' | node src/hash-password.ts
import { hashPassword } from './auth.ts';

async function readPassword(): Promise<string> {
  if (!process.stdin.isTTY) {
    const chunks: Buffer[] = [];
    for await (const c of process.stdin) chunks.push(c as Buffer);
    return Buffer.concat(chunks).toString('utf8').replace(/\r?\n$/, '');
  }
  process.stderr.write('Password: ');
  process.stdin.setRawMode(true);
  let pw = '';
  for await (const chunk of process.stdin) {
    for (const ch of (chunk as Buffer).toString('utf8')) {
      if (ch === '\r' || ch === '\n') {
        process.stdin.setRawMode(false);
        process.stderr.write('\n');
        return pw;
      }
      if (ch === '\u0003') process.exit(130);
      if (ch === '\u007f') pw = pw.slice(0, -1);
      else pw += ch;
    }
  }
  return pw;
}

const pw = await readPassword();
if (pw.length < 8) {
  console.error('Password must have at least 8 characters');
  process.exit(1);
}
const hash = await hashPassword(pw);
console.log(hash);
process.stderr.write('\nIn docker-compose.yml "environment:" escape each $ as $$:\n');
process.stderr.write(hash.replaceAll('$', '$$$$') + '\n');
process.exit(0);
