import { useEffect, useRef, type ReactNode } from 'react';

const paths = {
  terminal: 'M3 4h18v16H3zM7 9l3 3-3 3m6 0h4',
  monitor: 'M4 4h16q2 0 2 2v10q0 2-2 2H4q-2 0-2-2V6q0-2 2-2ZM12 18v3m-5 0h10',
  upload: 'M12 16V3M7 8l5-5 5 5M4 15v4a2 2 0 002 2h12a2 2 0 002-2v-4',
  download: 'M12 3v12m-5-5 5 5 5-5M4 15v4a2 2 0 002 2h12a2 2 0 002-2v-4',
  close: 'M6 6l12 12M6 18 18 6',
  add: 'M12 4v16M4 12h16',
  lock: 'M6 10h12a1 1 0 011 1v9a1 1 0 01-1 1H6a1 1 0 01-1-1v-9a1 1 0 011-1Zm2 0V7a4 4 0 018 0v3m-4 4v3',
  folder: 'M2 7V5a1 1 0 011-1h6l3 3h9a1 1 0 011 1v10a2 2 0 01-2 2H4a2 2 0 01-2-2V7Zm0 3h20',
  file: 'M5 3h9l5 5v13H5zM14 3v6h5M8 13h8m-8 4h6',
  arrow: 'M4 12h16m-7-7 7 7-7 7',
  external: 'M14 4h6v6M20 4 10 14M10 5H5a1 1 0 0 0-1 1v13a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1v-5',
  left: 'M15 5l-7 7 7 7',
  up: 'M5 15l7-7 7 7',
  refresh: 'M20 10a8 8 0 10-1 7m1-13v6h-6',
  home: 'M2 11 12 3l10 8m-18-1v11h6v-7h4v7h6V10',
  full: 'M4 9V4h5m6 0h5v5M4 15v5h5m6 0h5v-5',
  copy: 'M8 8h12v13H8zM4 16V3h11',
  search: 'M17 10a7 7 0 11-14 0 7 7 0 1114 0Zm-2 5 6 6',
  trash: 'M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15m-8 4v7m4-7v7',
  keyboard: 'M2 5h20v14H2zM6 9h.1m4 0h.1m4 0h.1m4 0h.1M6 12h.1m4 0h.1m4 0h.1m4 0h.1M8 15h8',
  newFolder: 'M21 11V7H12L9 4H3v16h9m6-7v9m-4-4h8',
  check: 'M4 12l5 5L20 6',
  warn: 'M12 8v5m0 3v.2M12 2l10 18H2z',
  shield: 'M12 2l8 3v6q0 7-8 11-8-4-8-11V5zM8 11l3 3 5-5',
};
export function Icon({ name, size = 17 }: { name: keyof typeof paths; size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      stroke="currentColor"
      fill="none"
      strokeWidth="1.75"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={paths[name]} />
    </svg>
  );
}
export function Modal({
  title,
  children,
  cancel,
}: {
  title: string;
  children: ReactNode;
  cancel: () => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    dialog.querySelector<HTMLInputElement>('input')?.focus();
    return () => dialog.close();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-label={title}
      onCancel={(e) => {
        e.preventDefault();
        cancel();
      }}
    >
      <h2>{title}</h2>
      {children}
    </dialog>
  );
}
