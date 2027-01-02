type Keys = Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'isComposing'>;

export function terminalShortcut(e: Keys, windows: boolean) {
  if (e.isComposing || e.altKey) return;
  const key = e.key.toLowerCase();
  if (windows) {
    if (!e.ctrlKey || !e.shiftKey || e.metaKey) return;
    if (key === 'w') return 'close';
  } else {
    if (!e.metaKey || e.ctrlKey) return;
    if (key === '+' || key === '=') return 'larger';
    if (e.shiftKey) return;
    if (key === '-') return 'smaller';
    if (key === '0') return 'resetSize';
    // Cmd+W is delivered once by the native macOS menu.
  }
  if (key === 'f') return 'find';
  if (key === 't') return 'new';
}
