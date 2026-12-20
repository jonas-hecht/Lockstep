import { argon2, createHash, randomBytes, timingSafeEqual } from 'node:crypto';
import { promisify } from 'node:util';

const argon2Async = promisify(argon2);

type Phc = { algorithm: 'argon2id'; memory: number; passes: number; parallelism: number; salt: Buffer; hash: Buffer };

const b64 = (b: Buffer) => b.toString('base64').replace(/=+$/, '');

export function parsePhc(phc: string): Phc {
  // $argon2id$v=19$m=65536,t=3,p=4$<salt>$<hash>
  const m = /^\$argon2id\$v=19\$m=(\d+),t=(\d+),p=(\d+)\$([A-Za-z0-9+/]+)\$([A-Za-z0-9+/]+)$/.exec(phc.trim());
  if (!m) throw new Error('Password hash must be an Argon2id PHC string ($argon2id$v=19$m=…,t=…,p=…$salt$hash)');
  return {
    algorithm: 'argon2id',
    memory: Number(m[1]),
    passes: Number(m[2]),
    parallelism: Number(m[3]),
    salt: Buffer.from(m[4]!, 'base64'),
    hash: Buffer.from(m[5]!, 'base64'),
  };
}

export async function hashPassword(password: string): Promise<string> {
  const memory = 65536, passes = 3, parallelism = 4;
  const salt = randomBytes(16);
  const hash = await argon2Async('argon2id', { message: password, nonce: salt, memory, passes, parallelism, tagLength: 32 });
  return `$argon2id$v=19$m=${memory},t=${passes},p=${parallelism}$${b64(salt)}$${b64(hash)}`;
}

export async function verifyPassword(phc: Phc, password: string): Promise<boolean> {
  const hash = await argon2Async('argon2id', {
    message: password,
    nonce: phc.salt,
    memory: phc.memory,
    passes: phc.passes,
    parallelism: phc.parallelism,
    tagLength: phc.hash.length,
  });
  return hash.length === phc.hash.length && timingSafeEqual(hash, phc.hash);
}

export function newToken(): string {
  return randomBytes(32).toString('base64url');
}

export function tokenHash(token: string): string {
  return createHash('sha256').update(token).digest('hex');
}
