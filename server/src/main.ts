import { existsSync } from 'node:fs';
import path from 'node:path';
import { LockstepServer } from './app.ts';

// Local runs read server/.env; in Docker the variables come from compose's env_file.
const envFile = path.resolve(process.env.ENV_FILE ?? path.join(import.meta.dirname, '..', '.env'));
if (existsSync(envFile)) process.loadEnvFile(envFile);

function env(name: string, fallback?: string): string {
  const v = process.env[name];
  if (v !== undefined && v !== '') return v;
  if (fallback !== undefined) return fallback;
  console.error(`${name} is not set. Put it into the .env file (see .env.example).`);
  process.exit(1);
}

const server = new LockstepServer({
  dataDir: env('LOCKSTEP_DATA_DIR', '/data'),
  password: env('LOCKSTEP_PASSWORD'),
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
