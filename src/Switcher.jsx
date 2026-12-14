import React, { useEffect, useMemo, useRef, useState } from 'react';
import { noteItems, useMenu } from './NoteActions.jsx';
import { collections, collectionFilter, selectRows } from './collections.mjs';
import { FileText, Pin, Plus, RotateCcw, Sparkles } from 'lucide-react';
import { relativeTime } from './titles.mjs';
import { recentRows } from './recents.mjs';

const KEYWORD_DELAY = 80;
// Meaning search may have to wake the model (a few seconds), so it waits for
// a pause in typing and never blocks the keyword results above it.
const SEMANTIC_DELAY = 400;

export default function Switcher({ pins = [], meaningEnabled = true, notes, closed = [], openIds, api, onPick, onCreate, onAction, commands, onClose }) {
  const [query, setQuery] = useState('');
  const [index, setIndex] = useState(0);
  const [keyword, setKeyword] = useState(null);
  const [semantic, setSemantic] = useState({ query: '', hits: [], pending: false });
  const [status, setStatus] = useState(null);
  const list = useRef(null);
  const [collection, setCollection] = useState('All');
  const [menuError, setMenuError] = useState('');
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
  const match = useMemo(() => collectionFilter(collection, pins), [collection, pins, notes]);
  const allowed = useMemo(() => collection === 'All' ? null : notes.filter(match).map(n => n.id), [notes, match, collection]);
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
    const k = setTimeout(() => api.searchKeyword(q, allowed)
      .then(hits => { if (live) setKeyword({ query: q, hits }); })
      .catch(error => { if (live) setKeyword({ query: q, hits: [], error: String(error) }); }), KEYWORD_DELAY);
    return () => { live = false; clearTimeout(k); };
  }, [q, notes, allowed]);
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
    if (!q && collection !== 'All') return notes.filter(match).map(note => ({ note }));
    if (!q) {
      // Empty: notes closed lately, then the rest by last edit.
      const pinned = pins.map(id => byId.get(id)).filter(Boolean).map(note => ({ note, pinned: true }));
      const recents = recentRows(notes.filter(n => !pins.includes(n.id)), closed, openIds);
      return [...pinned, ...recents.closed.map(r => ({ note: r.note, closedAt: r.closedAt })), ...recents.recent.map(note => ({ note, recent: true }))];
    }
    if (waiting) return [];
    const found = keyword.hits.filter(match).map(note => ({ note, snippet: note.snippet }));
    const seen = new Set(found.map(r => r.note.id));
    const related = (semantic.query === q ? semantic.hits : []).filter(h => !seen.has(h.id) && byId.has(h.id) && match(byId.get(h.id))).map(h => ({ note: byId.get(h.id), snippet: h.snippet, related: true }));
    // The create row sits above Related, so late-arriving related notes never move it.
    return [...found, ...(structured || keyword.error || collection !== 'All' ? [] : [{ create: q }]), ...related];
  }, [query, keyword, semantic, notes, byId, closed, openIds, waiting, pins, structured, collection, match]);

  useEffect(() => {
    setIndex(i => Math.min(i, Math.max(0, rows.length - 1)));
  }, [rows.length]);
  useEffect(() => { list.current?.querySelector('[data-focus=true]')?.scrollIntoView({ block: 'nearest' }); }, [index]);
  const choose = (row, mode) => row.create ? onCreate(row.create) : onPick(row.note.id, mode);
  const popup = useMenu(setMenuError);
  const [selected, setSelected] = useState([]);
  const [preview, setPreview] = useState(false);
  const [confirm, setConfirm] = useState(null);
  const [busy, setBusy] = useState(false);
  const anchor = useRef(null), input = useRef(null), navigating = useRef(false);
  const reset = () => {
    setSelected([]); setPreview(false); setConfirm(null);
    setIndex(0); setMenuError('');
    anchor.current = null;
    navigating.current = false;
    enter.current = null;
  };
  const selectedIds = new Set(selected);
  const chosen = rows.filter(r => r.note && selectedIds.has(r.note.id)).map(r => r.note);
  const focused = rows[index]?.note;
  const targets = chosen.length ? chosen : focused ? [focused] : [];
  const perform = async (mode, notes, confirmed = false) => {
    if (busy || !notes.length) return;
    enter.current = null;
    setMenuError('');
    if (mode === 'window' || mode === 'tab') return onPick(notes[0].id, mode);
    if (mode === 'preview') {
      setIndex(rows.findIndex(r => r.note?.id === notes[0].id));
      setPreview(true);
      return;
    }
    if (mode === 'trash' && notes.length > 1 && !confirmed) { setConfirm(notes); return; }
    setConfirm(null);
    setBusy(true);
    try {
      const removed = await onAction(mode, notes);
      if (mode === 'trash' && removed?.length) {
        // Skip the create row when the last matching result is deleted.
        const remaining = rows.filter(r => !removed.includes(r.note?.id));
        const next = remaining.findIndex((row, i) => i >= index && row.note);
        const last = remaining.findLastIndex(row => row.note);
        setIndex(next >= 0 ? next : Math.max(last, 0));
        setKeyword(result => result && { ...result, hits: result.hits.filter(hit => !removed.includes(hit.id)) });
        setSelected([]); setPreview(false);
        anchor.current = null;
      }
    } catch (error) { setMenuError(error.message || String(error)); }
    finally { setBusy(false); }
  };
  const showMenu = (event, note, i) => {
    event.preventDefault();
    if (busy || confirm) return;
    enter.current = null;
    setIndex(i);
    const group = selected.includes(note.id) ? chosen : [note];
    if (!selected.includes(note.id)) setSelected([]);
    popup(event, [
      ...(group.length === 1 ? [['Open in New Tab', 'tab'], ['Open in New Window', 'window'], ['Preview', 'preview'], null] : []),
      ...noteItems(group, pins),
    ], mode => perform(mode, group));
  };
  const click = (event, row, i) => {
    if (busy || confirm) return;
    if (!event.metaKey && !event.shiftKey) return choose(row, event.altKey ? 'window' : 'here');
    if (!event.shiftKey) anchor.current = row.note.id;
    else if (!anchor.current) anchor.current = rows.find(r => r.note)?.note.id;
    setSelected(selectRows(rows, selected, anchor.current, i, event.shiftKey));
    setIndex(i); input.current?.focus();
  };
  useEffect(() => {
    commands.current = name => {
      if (busy || confirm || !targets.length || document.querySelector('dialog[open]')) return;
      if (name === 'pin') return perform(targets.every(t => pins.includes(t.id)) ? 'unpin' : 'pin', targets);
      if (name === 'trash' || (targets.length === 1 && ['rename','duplicate','copy-link','reveal'].includes(name))) {
        return perform(name, targets);
      }
    };
    return () => { commands.current = null; };
  });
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
    if (confirm) {
      if (e.key !== 'Tab') e.preventDefault();
      if (e.key === 'Escape') setConfirm(null);
      return;
    }
    if (e.key === 'Escape' && (preview || chosen.length)) {
      e.preventDefault();
      if (preview) setPreview(false); else { setSelected([]); anchor.current = null; }
      return;
    }
    if (e.key === ' ' && focused && (!query || navigating.current || preview || e.altKey)) {
      e.preventDefault(); setPreview(!preview); return;
    }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      navigating.current = true;
      if (e.shiftKey) {
        e.preventDefault();
        const i = index + (e.key === 'ArrowDown' ? 1 : -1);
        if (rows[i]?.note) {
          anchor.current ??= focused?.id;
          setSelected(selectRows(rows, selected, anchor.current, i, true));
          setIndex(i);
        }
        return;
      }
      anchor.current = null;
      setSelected([]);
    }
    if (e.key === 'Tab') return;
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
    <div className="switcher" onKeyDown={e => {
      if (e.key === 'Escape' && e.target !== input.current) {
        e.preventDefault(); setConfirm(null); setPreview(false); input.current.focus();
      }
      if (e.key === 'Tab') {
        const items = Array.from(e.currentTarget.querySelectorAll('input,select:not(:disabled),button:not(:disabled),[tabindex="0"]'));
        e.preventDefault();
        items[(items.indexOf(e.target) + (e.shiftKey ? -1 : 1) + items.length) % items.length]?.focus();
      }
    }} role="dialog" aria-modal="true" aria-label="Open note">
      <div className="switcher-search">
      <input ref={input} autoFocus className="switcher-input" placeholder="Find a note, or name a new one" value={query} aria-label="Find a note, or name a new one" role="combobox" aria-expanded="true" aria-controls="note-options"
        aria-activedescendant={rows[index] ? 'option-' + index : undefined} aria-autocomplete="list"
        onChange={e => { reset(); setQuery(e.target.value); }} onKeyDown={onKey} spellCheck={false} />
      <select aria-label="Collection" value={collection} disabled={busy || !!confirm} onChange={e => {
        reset(); setCollection(e.target.value); input.current?.focus();
      }}>{collections.map(c => <option key={c}>{c}</option>)}</select>
      </div>
      {confirm ? <div className="bulk" role="alert">
        Move {confirm.length} notes to Trash?
        <button onClick={() => { setConfirm(null); input.current?.focus(); }}>Cancel</button>
        <button className="danger" onClick={() => { perform('trash', confirm, true); input.current?.focus(); }}>Move to Trash</button>
      </div> : chosen.length > 0 && <div className="bulk">
        <span>{chosen.length} selected</span>
        {noteItems(chosen, pins).filter(item => item && ['pin','unpin','export','trash'].includes(item[1])).map(([text,mode]) =>
          <button key={mode} disabled={busy} onMouseDown={e => e.preventDefault()} onClick={() => perform(mode, chosen)}>{({pin:'Pin',unpin:'Unpin',export:'Export',trash:'Trash'})[mode]}</button>)}
        <button aria-label="Clear selection" onClick={() => { setSelected([]); anchor.current = null; input.current?.focus(); }}>×</button>
      </div>}
      <ul id="note-options" aria-busy={waiting} ref={list} aria-multiselectable="true" className="switcher-list" role="listbox">
        {rows.map((row, i) => <React.Fragment key={row.create ? 'create' : row.note.id}>
          {i === 0 && row.pinned && <li className="switcher-section" role="presentation">Pinned</li>}
          {i === firstRelated && <li className="switcher-section" role="presentation">Related</li>}
          {i === firstClosed && <li className="switcher-section" role="presentation">Recently closed</li>}
          {i === firstRecent && <li className="switcher-section" role="presentation">Recent</li>}
          {row.create
            ? <li id={'option-' + i} role="option" data-focus={i === index} aria-selected={i === index && !chosen.length} className="switcher-row create" onMouseMove={() => { if (!preview && !confirm) setIndex(i); }} onClick={() => { if (!confirm && !busy) choose(row); }}>
                <Plus size={14} /><span className="row-title">New note “{row.create}”</span>
              </li>
            : <li id={'option-' + i} role="option" data-focus={i === index} aria-selected={chosen.length ? selectedIds.has(row.note.id) : i === index} className="switcher-row" aria-haspopup="menu" onMouseDown={e => e.preventDefault()} onContextMenu={e => showMenu(e, row.note, i)} onMouseMove={() => { if (!preview && !confirm) setIndex(i); }} onClick={e => click(e, row, i)}>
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
        {!q && !rows.length && <li className="switcher-empty">{collection === 'All' ? 'No notes yet.' : 'No notes in this collection.'}</li>}
      </ul>
      {preview && focused && <Preview key={focused.id + focused.revision} id={focused.id} api={api} close={() => { setPreview(false); input.current?.focus(); }}/>}
      {menuError && <div role="alert" className="switcher-empty">{menuError}</div>}
      <div className="filter-help">Try <kbd>title:"Meeting notes"</kbd> <kbd>type:md</kbd> <kbd>after:2026-01-01</kbd> <kbd>before:2027-01-01</kbd></div>
      <footer className="switcher-hints"><span><kbd>↵</kbd> open</span><span><kbd>Space</kbd> preview</span><span><kbd>⌘click</kbd> select</span><span><kbd>⌘↵</kbd> new tab</span><span><kbd>⌥↵</kbd> new window</span>{firstClosed >= 0 && <span><kbd>⌘⇧T</kbd> reopen</span>}<span className="hint-status" title={status?.error || ''}>{meaning}</span></footer>
    </div>
  </div>;
}

function Preview({ id, api, close }) {
  const [doc, setDoc] = useState(null);
  useEffect(() => {
    let live = true;
    api.read(id).then(note => { if (live) setDoc(note); })
      .catch(error => { if (live) setDoc({ error: String(error) }); });
    return () => { live = false; };
  }, [id]);
  return <section className="peek" aria-label="Preview">
    <header><strong>{doc?.title || 'Preview'}</strong><button onClick={close} aria-label="Close preview">×</button></header>
    <div tabIndex={0}>{doc ? doc.error || doc.body || 'Empty note' : 'Loading…'}</div>
  </section>;
}
