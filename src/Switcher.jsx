import React, { useEffect, useMemo, useRef, useState } from 'react';
import { Menu } from '@tauri-apps/api/menu';
import { LogicalPosition } from '@tauri-apps/api/dpi';
import { FileText, Pin, Plus, RotateCcw, Sparkles } from 'lucide-react';
import { relativeTime } from './titles.mjs';
import { recentRows } from './recents.mjs';

const KEYWORD_DELAY = 80;
// Meaning search may have to wake the model (a few seconds), so it waits for
// a pause in typing and never blocks the keyword results above it.
const SEMANTIC_DELAY = 400;

export default function Switcher({ pins = [], meaningEnabled = true, notes, closed = [], openIds, api, onPick, onCreate, onTrash, onClose }) {
  const [query, setQuery] = useState('');
  const [index, setIndex] = useState(0);
  const [keyword, setKeyword] = useState(null);
  const [semantic, setSemantic] = useState({ query: '', hits: [], pending: false });
  const [status, setStatus] = useState(null);
  const list = useRef(null);
  const menu = useRef(null);
  const [menuError, setMenuError] = useState('');
  const trashing = useRef(false);
  const enter = useRef(null);
  const q = query.trim();
  const structured = /(?:^|\s)(?:title|type|before|after):|"/i.test(q);
  const semanticEnabled = meaningEnabled && !structured;
  const waiting = Boolean(q) && keyword?.query !== q;
  const highlight = useMemo(() => {
    if (!q || q.length > 500) return text => text;
    const words = [...new Set(q.replace(/(?:^|\s)(type|after|before):\S+/gi, ' ').replace(/(?:^|\s)title:/gi, ' ').replaceAll('"', '').split(/\s+/).filter(Boolean))].sort((a, b) => b.length - a.length);
    if (!words.length) return text => text;
    const escaped = words.map(w => w.replace(/[.*+?^$()|[\]{}\\]/g, '\\$&'));
    const pattern = new RegExp('(' + escaped.join('|') + ')', 'giu');
    return text => text.split(pattern).map((part, i) => i % 2 ? <mark key={i}>{part}</mark> : part);
  }, [q]);
  const byId = useMemo(() => new Map(notes.map(n => [n.id, n])), [notes]);

  useEffect(() => { api.embedStatus().then(setStatus).catch(() => {}); }, []);
  useEffect(() => {
    setIndex(0);
    setKeyword(null);
  }, [q]);
  // Refresh revisions after a file change without restarting meaning search.
  useEffect(() => {
    if (!q) return;
    let live = true;
    const k = setTimeout(() => api.searchKeyword(q)
      .then(hits => { if (live) setKeyword({ query: q, hits }); })
      .catch(error => { if (live) setKeyword({ query: q, hits: [], error: String(error) }); }), KEYWORD_DELAY);
    return () => { live = false; clearTimeout(k); };
  }, [q, notes]);
  useEffect(() => {
    let live = true;
    setSemantic({ query: q, hits: [], pending: !!q && semanticEnabled });
    if (!q) return;
    const m = semanticEnabled && setTimeout(() => api.searchSemantic(q)
      .then(hits => { if (live) setSemantic({ query: q, hits, pending: false }); })
      .catch(() => { if (live) setSemantic({ query: q, hits: [], pending: false }); })
      .finally(() => { if (live) api.embedStatus().then(setStatus).catch(() => {}); }), SEMANTIC_DELAY);
    return () => { live = false; clearTimeout(m); };
  }, [q, semanticEnabled]);

  const rows = useMemo(() => {
    const q = query.trim();
    if (!q) {
      // Empty: notes closed lately, then the rest by last edit.
      const pinned = pins.map(id => byId.get(id)).filter(Boolean).map(note => ({ note, pinned: true }));
      const recents = recentRows(notes.filter(n => !pins.includes(n.id)), closed, openIds);
      return [...pinned, ...recents.closed.map(r => ({ note: r.note, closedAt: r.closedAt })), ...recents.recent.map(note => ({ note, recent: true }))];
    }
    if (waiting) return [];
    const found = keyword.hits.map(note => ({ note, snippet: note.snippet }));
    const seen = new Set(found.map(r => r.note.id));
    const related = (semantic.query === q ? semantic.hits : []).filter(h => !seen.has(h.id) && byId.get(h.id)).map(h => ({ note: byId.get(h.id), snippet: h.snippet, related: true }));
    // The create row sits above Related, so late-arriving related notes never move it.
    return [...found, ...(structured || keyword.error ? [] : [{ create: q }]), ...related];
  }, [query, keyword, semantic, notes, byId, closed, openIds, waiting, pins, structured]);

  useEffect(() => {
    setIndex(i => Math.min(i, Math.max(0, rows.length - 1)));
  }, [rows.length]);
  useEffect(() => { list.current?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest' }); }, [index]);
  const choose = (row, mode) => row.create ? onCreate(row.create) : onPick(row.note.id, mode);
  // Tauri delivers the action separately from popup(). Keep the menu alive
  // until the next invocation or unmount. Never target a moving row index.
  const releaseMenu = () => {
    menu.current?.then(native => native.close()).catch(() => {});
    menu.current = null;
  };
  useEffect(() => releaseMenu, []);
  const showMenu = async (event, note, i) => {
    event.preventDefault();
    if (trashing.current) return;
    enter.current = null;
    setIndex(i);
    setMenuError('');
    const at = new LogicalPosition(event.clientX, event.clientY);
    const { id, revision } = note;
    releaseMenu();
    const invoke = async mode => {
      if (menu.current !== request) return;
      releaseMenu();
      if (mode !== 'trash') return onPick(id, mode);
      trashing.current = true;
      try {
        await onTrash({ id, revision });
        setKeyword(result => result && { ...result, hits: result.hits.filter(hit => hit.id !== id) });
      } catch (error) { setMenuError(error.message || String(error)); }
      finally { trashing.current = false; }
    };
    const request = Menu.new({ items: [
      { text: 'Open in New Tab', action: () => invoke('tab') },
      { text: 'Open in New Window', action: () => invoke('window') },
      { item: 'Separator' },
      { text: 'Move to Trash', action: () => invoke('trash') },
    ] });
    menu.current = request;
    try {
      const native = await request;
      if (menu.current === request) await native.popup(at);
    } catch (error) {
      if (menu.current === request) setMenuError(String(error));
    }
  };
  // A fast Return waits for the current words, never the previous results
  // or a speculative New note row. An error must not create a note.
  useEffect(() => {
    if (waiting || !enter.current) return;
    const mode = enter.current;
    enter.current = null;
    if (rows.length && !keyword?.error) choose(rows[0], mode);
  }, [waiting, rows, keyword]);
  const onKey = e => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === 'Tab') { e.preventDefault(); return; }
    if (e.key === 'Escape') { e.preventDefault(); onClose(); }
    else if (e.key === 'Enter' && waiting) { e.preventDefault(); enter.current = e.altKey ? 'window' : e.metaKey ? 'tab' : 'here'; }
    else if (!rows.length) return;
    else if (e.key === 'ArrowDown' || (e.ctrlKey && e.key === 'n')) { e.preventDefault(); setIndex(i => Math.min(i + 1, rows.length - 1)); }
    else if (e.key === 'ArrowUp' || (e.ctrlKey && e.key === 'p')) { e.preventDefault(); setIndex(i => Math.max(i - 1, 0)); }
    else if (e.key === 'Enter' && rows[index]) { e.preventDefault(); choose(rows[index], e.altKey ? 'window' : e.metaKey ? 'tab' : 'here'); }
  };
  const firstRelated = rows.findIndex(r => r.related);
  const firstClosed = rows.findIndex(r => r.closedAt);
  const firstRecent = firstClosed < 0 && !rows[0]?.pinned ? -1 : rows.findIndex(r => r.recent);
  const meaning = !meaningEnabled ? 'Meaning search off' : structured ? 'Filtered search' : !status ? '' : status.available || !status.error
    ? `Meaning search · ${status.indexed}/${status.total} notes`
    : 'Meaning search off: no embedding model running';

  return <div className="switcher-scrim" onMouseDown={e => { if (e.target === e.currentTarget) onClose(); }}>
    <div className="switcher" role="dialog" aria-modal="true" aria-label="Open note">
      <input autoFocus className="switcher-input" placeholder="Find a note, or name a new one" value={query} aria-label="Find a note, or name a new one" role="combobox" aria-expanded="true" aria-controls="note-options"
        aria-activedescendant={rows[index] ? 'option-' + index : undefined} aria-autocomplete="list"
        onChange={e => { enter.current = null; setMenuError(''); setQuery(e.target.value); }} onKeyDown={onKey} spellCheck={false} />
      <ul id="note-options" aria-busy={waiting} ref={list} className="switcher-list" role="listbox">
        {rows.map((row, i) => <React.Fragment key={row.create ? 'create' : row.note.id}>
          {i === 0 && row.pinned && <li className="switcher-section" role="presentation">Pinned</li>}
          {i === firstRelated && <li className="switcher-section" role="presentation">Related</li>}
          {i === firstClosed && <li className="switcher-section" role="presentation">Recently closed</li>}
          {i === firstRecent && <li className="switcher-section" role="presentation">Recent</li>}
          {row.create
            ? <li id={'option-' + i} role="option" aria-selected={i === index} className="switcher-row create" onMouseMove={() => setIndex(i)} onClick={() => choose(row)}>
                <Plus size={14} /><span className="row-title">New note “{row.create}”</span>
              </li>
            : <li id={'option-' + i} role="option" aria-selected={i === index} className="switcher-row" aria-haspopup="menu" onMouseDown={e => { if (e.button === 2) e.preventDefault(); }} onContextMenu={e => showMenu(e, row.note, i)} onMouseMove={() => setIndex(i)} onClick={e => choose(row, e.altKey ? 'window' : e.metaKey ? 'tab' : 'here')}>
                {pins.includes(row.note.id) ? <Pin size={14}/> : row.related ? <Sparkles size={14} /> : row.closedAt ? <RotateCcw size={14} /> : <FileText size={14} />}
                <span className="row-text">
                  <span className="row-title">{highlight(row.note.title)}{openIds.has(row.note.id) && <em> · open</em>}</span>
                  {(row.snippet || row.note.preview) && <span className="row-preview">{highlight(row.snippet || row.note.preview)}</span>}
                </span>
                <span className="row-meta">{row.note.kind === 'txt' && <b>txt</b>}{row.closedAt ? `closed ${relativeTime(row.closedAt)}` : relativeTime(row.note.modified)}</span>
              </li>}
        </React.Fragment>)}
        {waiting && <li className="switcher-section" role="presentation">Searching notes…</li>}
        {!waiting && q && keyword?.error && <li className="switcher-empty" role="alert">{keyword.error}</li>}
        {!waiting && query.trim() && semantic.pending && <li className="switcher-section" role="presentation">Looking for related notes…</li>}
        {!waiting && q && !rows.length && !keyword?.error && <li className="switcher-empty">No matching notes.</li>}
        {!q && !rows.length && <li className="switcher-empty">No notes yet.</li>}
      </ul>
      {menuError && <div role="alert" className="switcher-empty">{menuError}</div>}
      <div className="filter-help">Try <kbd>title:"Meeting notes"</kbd> <kbd>type:md</kbd> <kbd>after:2026-01-01</kbd> <kbd>before:2027-01-01</kbd></div>
      <footer className="switcher-hints"><span><kbd>↵</kbd> open here</span><span><kbd>⌘↵</kbd> new tab</span><span><kbd>⌥↵</kbd> new window</span>{firstClosed >= 0 && <span><kbd>⌘⇧T</kbd> reopen</span>}<span className="hint-status" title={status?.error || ''}>{meaning}</span></footer>
    </div>
  </div>;
}
