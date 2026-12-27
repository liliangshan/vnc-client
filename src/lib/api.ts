import { invoke } from '@tauri-apps/api/core';

export type ViewMode = 'fit' | 'actual' | 'resize';
export type Secret = 'sshPassword' | 'passphrase' | 'vncPassword';
// Only for a single connection attempt. Never merge into a Host or its JSON.
export interface LoginInput {
  values: Partial<Record<Secret, string>>;
  remember: boolean;
}
export interface Host {
  id: string;
  name: string;
  address: string;
  port: number;
  username: string;
  auth: 'password' | 'agent' | 'key';
  keyPath: string;
  vncAddress: string;
  vncPort: number;
  uploadDir: string;
  viewMode: ViewMode;
  saved: Record<Secret, boolean>;
}
export interface Failure {
  kind: string;
  message: string;
  secret?: Secret;
  hostKey?: { algorithm: string; fingerprint: string; key: string; previous: string | null };
}
export interface WindowInfo {
  label: string;
  title: string;
}
export interface Connection {
  wsUrl: string;
  warning?: string;
}
export interface Places {
  home: string;
  uploadDir: string;
}
export interface Listing {
  path: string;
  entries: {
    name: string;
    isDir: boolean;
    isLink: boolean;
    size: number;
    modified: number | null;
  }[];
}
export type Direction = 'upload' | 'download';
export interface Progress {
  id: number;
  direction: Direction;
  name: string;
  doneBytes: number;
  totalBytes: number;
  doneFiles: number;
  totalFiles: number;
  state: 'queued' | 'running' | 'done' | 'failed' | 'canceled';
  error: string | null;
  result: string | null;
}
export const modes: Record<ViewMode, string> = {
  fit: '适应窗口',
  actual: '原始大小',
  resize: '分辨率跟随窗口',
};
export const labels: Record<Secret, string> = {
  sshPassword: 'SSH 密码',
  passphrase: '密钥口令',
  vncPassword: 'VNC 密码',
};
export const message = (e: unknown) => (e as Failure)?.message || String(e);
export const title = (host: Host) => host.name || host.address;
export const call = <T = void>(command: string, args?: Record<string, unknown>) =>
  invoke<T>(command, args);
