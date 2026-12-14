import React, { useEffect, useRef, useState } from 'react';
import { Menu } from '@tauri-apps/api/menu';
import { LogicalPosition } from '@tauri-apps/api/dpi';

// Menu actions arrive after popup() resolves. Retain the request until an
// action, a new popup or unmount, and ignore callbacks from older menus.
export function useMenu(error) {
  const pending = useRef(null);
  const release = () => {
    pending.current?.then(menu => menu.close()).catch(() => {});
    pending.current = null;
  };
  useEffect(() => release, []);
  return async (event, entries, perform) => {
    event.preventDefault();
    const at = new LogicalPosition(event.clientX, event.clientY);
    release();
    const items = entries.map(entry => {
      if (!entry) return { item: 'Separator' };
      const [text, mode, enabled = true] = entry;
      return { text, enabled, action: async () => {
        if (pending.current !== request || !enabled) return;
        release();
        try { await perform(mode); } catch (e) { error(e.message || String(e)); }
      } };
    });
    const request = Menu.new({ items });
    pending.current = request;
    try {
      const menu = await request;
      if (pending.current === request) await menu.popup(at);
    } catch (e) {
      if (pending.current === request) error(String(e));
    }
  };
}

export function noteItems(notes, pins) {
  const single = notes.length === 1;
  const pinned = notes.every(note => pins.includes(note.id));
  const count = single ? 'Note' : notes.length + ' Notes';
  return [
    ...(single ? [['Rename…', 'rename'], ['Duplicate', 'duplicate']] : []),
    [(pinned ? 'Unpin ' : 'Pin ') + count, pinned ? 'unpin' : 'pin'],
    ...(single ? [['Copy Link to Note', 'copy-link'], ['Show in Finder', 'reveal']] : []),
    ['Export ' + count + '…', 'export'],
    null, [single ? 'Move to Trash' : 'Move ' + count + ' to Trash', 'trash'],
  ];
}

export function Rename({ note, onClose, onSave }) {
  const dialog = useRef(null);
  const [value, setValue] = useState(note.title);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    dialog.current.showModal();
    dialog.current.querySelector('input').select();
  }, []);
  return <dialog ref={dialog} className="library rename" aria-busy={busy} aria-label="Rename note"
    onCancel={e => { e.preventDefault(); if (!busy) onClose(); }}>
    <form onSubmit={async e => {
      e.preventDefault();
      if (!value.trim() || busy) return;
      setBusy(true);
      try { await onSave(value.trim()); onClose(); }
      catch (err) { setError(err.message || String(err)); setBusy(false); }
    }}>
      <header><h2>Rename note</h2></header>
      <input aria-label="New title" value={value} disabled={busy} onChange={e => setValue(e.target.value)} />
      {error && <p role="alert">{error}</p>}
      <footer><button type="button" disabled={busy} onClick={onClose}>Cancel</button>
        <button className="primary" disabled={busy || !value.trim()}>Rename</button></footer>
    </form>
  </dialog>;
}

const words = new Intl.Segmenter(undefined, { granularity: 'word' });
const characters = new Intl.Segmenter();
function countParts(segmenter, text, wordsOnly) {
  let n = 0;
  for (const part of segmenter.segment(text)) if (!wordsOnly || part.isWordLike) n++;
  return n;
}

export function Stats({ tab, editor }) {
  const [stats, setStats] = useState(null);
  const [open, setOpen] = useState(false);
  const ref = useRef(null);
  useEffect(() => {
    const timer = setTimeout(() => {
      const text = editor()?.text?.() ?? tab.body;
      setStats({ count: countParts(words, text, true), characters: open ? countParts(characters, text) : null });
    }, open ? 0 : 250);
    return () => clearTimeout(timer);
  }, [tab.body, open]);
  useEffect(() => {
    if (!open) return;
    const outside = e => { if (!ref.current.contains(e.target)) setOpen(false); };
    const key = e => { if (e.key === 'Escape') setOpen(false); };
    document.addEventListener('mousedown', outside);
    document.addEventListener('keydown', key);
    return () => { document.removeEventListener('mousedown', outside); document.removeEventListener('keydown', key); };
  }, [open]);
  if (!stats) return null;
  const date = time => time ? new Date(time).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }) : 'Unsaved';
  const { count } = stats;
  return <div ref={ref} className="stats">
    <button title="Note statistics" aria-label="Note statistics" aria-expanded={open} onClick={() => setOpen(!open)}>
      {count.toLocaleString()} {count === 1 ? 'word' : 'words'}
    </button>
    {open && <dl>{[['Characters', stats.characters?.toLocaleString() ?? '…'], ['Reading time', Math.ceil(count / 200) + ' min'],
      ['Created', date(tab.created)], ['Last saved', date(tab.modified)]].map(([key,value]) =>
      <React.Fragment key={key}><dt>{key}</dt><dd>{value}</dd></React.Fragment>)}</dl>}
  </div>;
}
