import React, { useEffect, useRef, useState } from 'react';
import { ArrowUpRight, ChevronLeft, X } from 'lucide-react';
import { invoke } from '@tauri-apps/api/core';

const date = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'medium' });

export default function LibraryDialog({ tab, mode, onClose, onOpen, onRestore }) {
  const ref = useRef(null);
  const [rows, setRows] = useState(null);
  const [version, setVersion] = useState(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const history = mode === 'history';
  const id = tab.id;
  useEffect(() => {
    ref.current.showModal();
    invoke(history ? 'versions' : 'backlinks', { id })
      .then(list => setRows(history && list[0]?.revision === tab.revision ? list.slice(1) : list))
      .catch(e => setError(String(e)));
  }, []);
  const run = async fn => {
    setError(''); setBusy(true);
    try { await fn(); } catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  };
  const preview = row => run(async () => {
    const snapshot = await invoke('snapshot', { id, number: row.number });
    setVersion({ ...row, ...snapshot });
  });
  const restore = () => run(async () => {
    const doc = await invoke('restore_version', { id, number: version.number, expectedRevision: tab.revision });
    onRestore(doc);
  });
  const copy = () => run(async () => {
    const doc = await invoke('create_note', { name: version.title + ' copy', body: version.body, kind: tab.kind });
    onOpen(doc.id);
  });
  return <dialog ref={ref} className="library library-dialog" aria-busy={busy} aria-labelledby="library-title"
    onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}
    onClick={e => { if (e.target === ref.current && !busy) onClose(); }}>
    <section>
      <header>
        {version && <button aria-label="Back to versions" onClick={() => { setError(''); setVersion(null); }} disabled={busy}><ChevronLeft size={15}/></button>}
        <h2 id="library-title">{history ? 'Version history' : 'Backlinks'}</h2>
        <button aria-label="Close" disabled={busy} onClick={onClose}><X size={15}/></button>
      </header>
      {error && <p role="alert">{error}</p>}
      {!rows && !error && <p>Loading…</p>}
      {version ? <>
        <div className="version-text"><small>{date.format(version.saved)}</small><h3>{version.title}</h3><pre>{version.body}</pre></div>
        <footer>
          <button onClick={copy} disabled={busy}>Open as copy</button>
          <button className="primary" onClick={restore} disabled={busy}>Restore this version</button>
        </footer>
      </> : <div className="library-list">
        {rows?.length === 0 && <p>{history ? 'No older versions yet. Each save keeps the previous version here.' :
          'No other note links here yet. Copy this note’s link with ⇧⌘C and paste it into another note.'}</p>}
        {rows?.map(row => <button key={history ? row.number : row.id} disabled={busy}
          onClick={() => history ? preview(row) : onOpen(row.id)}>
          {history && <small>{date.format(row.saved)}</small>}
          <strong>{row.title}</strong>
          <span>{row.snippet || row.preview || 'Empty note'}</span>
          {!history && <ArrowUpRight size={14}/>}
        </button>)}
      </div>}
    </section>
  </dialog>;
}
