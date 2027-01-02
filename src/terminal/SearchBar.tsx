import { useLayoutEffect, useRef, useState } from 'react';
import { SearchAddon, type ISearchResultChangeEvent } from '@xterm/addon-search';
import type { Terminal } from '@xterm/xterm';
import { Icon } from '../lib/ui';

const limit = 500;
const decorations = {
  matchBorder: '#d49a2b', activeMatchBorder: '#fc7e16',
  matchOverviewRuler: '#d49a2b', activeMatchColorOverviewRuler: '#fc7e16',
};

// Mounted only for the visible pane. No search history, IPC or Shell input.
export function SearchBar({ term, close }: { term: Terminal; close: () => void }) {
  const addon = useRef<SearchAddon | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState('');
  const [results, setResults] = useState<ISearchResultChangeEvent>();
  useLayoutEffect(() => {
    const search = new SearchAddon({ highlightLimit: limit });
    term.loadAddon(search);
    addon.current = search;
    const changed = search.onDidChangeResults(setResults);
    field.current?.focus();
    return () => {
      changed.dispose();
      search.dispose();
      addon.current = null;
      term.clearSelection();
    };
  }, [term]);
  const find = (value: string, previous = false, incremental = false) => {
    if (!value) {
      addon.current?.clearDecorations();
      term.clearSelection();
      setResults(undefined);
    } else if (previous) addon.current?.findPrevious(value, { decorations });
    else addon.current?.findNext(value, { incremental, decorations });
  };
  const count = results?.resultCount ?? 0;
  return <div className="buffer-search" role="search" aria-label="当前标签查找"
    onKeyDown={(e) => {
      if (e.nativeEvent.isComposing) return;
      if (e.key === 'Escape') { e.preventDefault(); close(); }
      if (e.key === 'Enter' && e.target === field.current) {
        e.preventDefault(); find(query, e.shiftKey);
      }
    }}>
    <Icon name="search" size={15} />
    <input ref={field} type="search" autoComplete="off" spellCheck={false} maxLength={512}
      aria-label="查找当前标签" placeholder="查找当前标签" value={query}
      onChange={(e) => { setQuery(e.target.value); find(e.target.value, false, true); }} />
    <small aria-live="polite">{query && (count ? `${(results?.resultIndex ?? -1) < 0 ? '–' : results!.resultIndex + 1}/${count}${count === limit ? '+' : ''}` : '无匹配')}</small>
    <button className="plain" title="上一个 (Shift+Enter)" aria-label="上一个匹配" disabled={!query}
      onClick={() => find(query, true)}><Icon name="up" /></button>
    <button className="plain next" title="下一个 (Enter)" aria-label="下一个匹配" disabled={!query}
      onClick={() => find(query)}><Icon name="up" /></button>
    <button className="plain" aria-label="关闭查找" onClick={close}><Icon name="close" /></button>
  </div>;
}
