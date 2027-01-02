// Cargo's US-delimited form preserves paths with spaces, including Windows profiles.
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

const paths = [
  [resolve(process.env.CARGO_HOME || join(homedir(), '.cargo')), '/cargo'],
  [process.cwd(), '/src'],
];
const flags = paths.map(([from, to]) => `--remap-path-prefix=${from}=${to}`).join('\x1f');
if (/[\r\n]/.test(flags)) throw Error('Invalid build directory');
if (process.argv[2] === '--value') process.stdout.write(flags);
else console.log(`CARGO_ENCODED_RUSTFLAGS=${flags}`);
