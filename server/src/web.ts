import { readFileSync } from 'node:fs';
import type { ServerResponse } from 'node:http';
import path from 'node:path';

const load = (file: string, type: string) => ({ type, body: readFileSync(path.join(import.meta.dirname, '../web', file)) });

const FILES = new Map([
  ['/', load('index.html', 'text/html; charset=utf-8')],
  ['/app.js', load('app.js', 'text/javascript; charset=utf-8')],
  ['/style.css', load('style.css', 'text/css; charset=utf-8')],
  ['/logo.svg', load('logo.svg', 'image/svg+xml')],
]);

const CSP = [
  "default-src 'none'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self'",
  "connect-src 'self'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join('; ');

export function sendWebFile(res: ServerResponse, pathname: string): boolean {
  const file = FILES.get(pathname);
  if (!file) return false;
  res.writeHead(200, {
    'Content-Type': file.type,
    'Content-Length': file.body.length,
    'Cache-Control': 'no-cache',
    'Content-Security-Policy': CSP,
    'Referrer-Policy': 'no-referrer',
    'X-Content-Type-Options': 'nosniff',
  });
  res.end(file.body);
  return true;
}
