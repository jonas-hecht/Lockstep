import fs from 'node:fs';
import { LockstepServer } from './app.ts';

function env(name: string, fallback?: string): string {
  const v = process.env[name];
  if (v !== undefined && v !== '') return v;
  if (fallback !== undefined) return fallback;
  throw new Error(`Environment variable ${name} is required`);
}

function passwordHash(): string {
  const file = process.env.LOCKSTEP_PASSWORD_HASH_FILE;
  if (file) return fs.readFileSync(file, 'utf8').trim();
  return env('LOCKSTEP_PASSWORD_HASH');
}

const server = new LockstepServer({
  dataDir: env('LOCKSTEP_DATA_DIR', '/data'),
  passwordHash: passwordHash(),
  maxFileSize: Number(env('LOCKSTEP_MAX_FILE_SIZE', String(100 * 1024 * 1024))),
});

const port = await server.start(Number(env('PORT', '8080')), env('HOST', '0.0.0.0'));
console.log(`Lockstep server listening on port ${port}`);

for (const sig of ['SIGINT', 'SIGTERM'] as const) {
  process.once(sig, () => {
    console.log(`${sig} received, shutting down`);
    server.stop().then(() => process.exit(0), () => process.exit(1));
  });
}
