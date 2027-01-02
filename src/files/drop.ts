import { useEffect, useLayoutEffect, useRef, type RefObject } from 'react';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { isWindows } from '../lib/platform';

export interface DropTarget {
  highlight: (zone: string) => void;
  upload: (paths: string[], zone: string) => void;
}

/** One native subscription per window. Resolve the visible panel at drop, never
 * after a picker, conflict prompt, or asynchronous SFTP lookup. */
export function useFileDrops(owner?: RefObject<DropTarget | null>) {
  const current = useRef(owner);
  useLayoutEffect(() => {
    current.current = owner;
    return () => { owner?.current?.highlight(''); };
  }, [owner]);
  useEffect(() => {
    let disposed = false;
    const listener = getCurrentWebview().onDragDropEvent(({ payload }) => {
      const panel = current.current?.current;
      if (disposed || !panel) return;
      if (payload.type === 'leave' || document.querySelector('dialog[open]')) {
        panel.highlight('');
        return;
      }
      // WebView2 reports physical pixels; WKWebView reports logical coordinates.
      const { x, y } = payload.position;
      const scale = isWindows ? window.devicePixelRatio : 1;
      const zone = document.elementFromPoint(x / scale, y / scale)
        ?.closest<HTMLElement>('[data-drop]')?.dataset.drop ?? '';
      if (payload.type !== 'drop') return panel.highlight(zone);
      panel.highlight('');
      if (zone && payload.paths.length) panel.upload(payload.paths, zone);
    });
    return () => {
      disposed = true;
      void listener.then((off) => off());
    };
  }, []);
}
