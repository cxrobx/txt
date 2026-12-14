import React, { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';

export default function Settings() {
  const [prefs, setPrefs] = useState(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => { invoke('preferences').then(setPrefs).catch(e => setError(String(e))); }, []);
  const close = () => getCurrentWebviewWindow().close();
  useEffect(() => {
    const key = event => { if (event.key === 'Escape' && !busy) close(); };
    window.addEventListener('keydown', key);
    return () => window.removeEventListener('keydown', key);
  }, [busy]);
  if (!prefs) return <p role="status">{error || 'Loading settings…'}</p>;
  const { editor } = prefs;
  const change = patch => setPrefs(p => ({ ...p, ...patch }));
  const adjust = patch => change({ editor: { ...editor, ...patch } });
  const submit = async event => {
    event.preventDefault();
    setBusy(true);
    try { await invoke('save_preferences', { prefs }); await close(); }
    catch (e) { setBusy(false); setError(String(e)); }
  };
  return <form className="settings" onSubmit={submit}>
    <main>
      <h2>Editor</h2>
      <fieldset disabled={busy}>
        <label>Body font<select value={editor.font} onChange={e => adjust({ font: e.target.value })}>
          <option value="system">System</option><option value="serif">Georgia</option><option value="mono">Monospace</option>
        </select></label>
        {[['size', 'Text size', 12, 26, 1, 'px'], ['width', 'Maximum width', 480, 1200, 20, 'px'],
          ['delay', 'Autosave delay', 150, 5000, 50, 'ms']].map(([key, title, min, max, step, unit]) =>
          <label key={key}>{title}<input aria-label={title} type="range" min={min} max={max} step={step} value={editor[key]}
            onChange={e => adjust({ [key]: Number(e.target.value) })}/><output>{editor[key]} {unit}</output></label>)}
        <label>Reopen tabs after quitting<input type="checkbox" checked={!!editor.reopen}
          onChange={e => adjust({ reopen: e.target.checked })}/></label>
        <label>Quick Capture<select value={editor.shortcut} onChange={e => { setError(''); change({ editor: { ...editor, shortcut: e.target.value }, shortcut_error: null }); }}>
          {['N','J','Space'].map(k => <option value={k} key={k}>⌃⌥⌘{k}</option>)}<option value="off">Off</option>
        </select></label>
      </fieldset>
      {prefs.shortcut_error && <p role="alert">{prefs.shortcut_error}</p>}
      <h2>Models</h2>
      <fieldset disabled={busy}>
        {[['titles','Automatic titles','title_model'],['meaning','Meaning search','model']].map(([key,label,model]) =>
          <React.Fragment key={key}>
            <label>{label}<input type="checkbox" checked={prefs[key]} onChange={e => change({ [key]: e.target.checked })}/></label>
            {prefs[key] && <label>Model<input aria-label={label + ' model'} required value={prefs[model]} maxLength={200}
              onChange={e => change({ [model]: e.target.value })}/></label>}
          </React.Fragment>)}
      </fieldset>
      <p>Uses your configured Ollama servers. Keyword search works with both models off.</p>
    </main>
    {error && <p role="alert">{error}</p>}
    <footer><button type="button" disabled={busy} onClick={close}>Cancel</button><button type="submit" className="primary" disabled={busy}>Save settings</button></footer>
  </form>;
}
