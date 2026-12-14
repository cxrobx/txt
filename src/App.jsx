import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { Ellipsis, History, Link2, Moon, Pin, Search, Settings2, SquarePen, Sun } from 'lucide-react';
import { checkpointer, restoreWindow, snapshotWindow } from './recovery.mjs';
import { matches, replaceRanges } from './find.mjs';
import FindBar from './FindBar.jsx';
import LibraryDialog from './LibraryDialog.jsx';
import RichText from './editor/RichText.jsx';
import { parseAppLink } from './editor/app-links.mjs';
import Switcher from './Switcher.jsx';
import { noteItems, useMenu, Rename, Stats } from './NoteActions.jsx';
import TabBar from './TabBar.jsx';
import { createSaver } from './saving.mjs';
import { derivedTitle } from './titles.mjs';

const quick = new URLSearchParams(location.search).has('capture');
const appWindow = getCurrentWebviewWindow();
const api = {
  list: () => invoke('list_notes'),
  read: id => invoke('read_note', { id }),
  create: (name, body, kind) => invoke('create_note', { name, body, kind }),
  save: (id, body, title, expectedRevision) => invoke('save_note', { id, body, title, expectedRevision }),
  trash: (id, expectedRevision) => invoke('trash_note', { id, expectedRevision }),
  openWindow: note => invoke('open_window', { note }),
  openExternal: target => invoke('open_external', { target }),
  copy: text => invoke('copy_text', { text }),
  reveal: id => invoke('reveal', { id }),
  searchKeyword: (query, allowed) => invoke('search_keyword', { query, allowed }),
  searchSemantic: query => invoke('search_semantic', { query }),
  embedStatus: () => invoke('embed_status'),
  flushEmbeddings: () => invoke('flush_embeddings'),
  closed: () => invoke('closed_notes'),
  recordClosed: ids => invoke('record_closed', { ids }),
  forgetClosed: id => invoke('forget_closed', { id }),
  setAppearance: choice => invoke('set_appearance', { choice }),
};

let nextKey = 1;

function tabFromDoc(doc) {
  return { key: nextKey++, id: doc.id, kind: doc.kind, title: doc.title, titleSource: doc.title_source, body: doc.body, savedBody: doc.body, savedTitle: doc.title, savedTitleSource: doc.title_source, revision: doc.revision, created: doc.created, modified: doc.modified, loadKey: 0, status: 'saved' };
}
function draftTab(name) {
  return { key: nextKey++, id: null, name: name || null, kind: 'md', title: name || '', titleSource: name ? 'manual' : 'derived', body: '', savedBody: '', modified: null, loadKey: 0, status: 'saved' };
}
const isBlankDraft = tab => tab && !tab.id && !tab.body.trim() && !tab.name && !tab.title && tab.status === 'saved';
export const tabLabel = tab => tab.titleSource === 'derived' ? derivedTitle(tab.body) : (tab.title || 'Untitled');

// Shows where a click takes you: the moon in light mode, the sun in dark.
// The window's theme drives `prefers-color-scheme`, so this just follows it.
function ThemeButton() {
  const media = useMemo(() => matchMedia('(prefers-color-scheme: dark)'), []);
  const [dark, setDark] = useState(media.matches);
  useEffect(() => {
    const onChange = () => setDark(media.matches);
    media.addEventListener('change', onChange);
    return () => media.removeEventListener('change', onChange);
  }, [media]);
  const label = dark ? 'Light mode' : 'Dark mode';
  return <button className="bar-button" aria-label={label} title={label} onClick={() => api.setAppearance(dark ? 'light' : 'dark')}>
    {dark ? <Sun size={14} /> : <Moon size={14} />}
  </button>;
}

export default function App() {
  const [tabs, setTabsState] = useState([]);
  const tabsRef = useRef([]);
  const [activeKey, setActiveKey] = useState(null);
  const activeRef = useRef(null); activeRef.current = activeKey;
  const [notes, setNotes] = useState([]);
  const [closed, setClosed] = useState([]);
  const [switcher, setSwitcher] = useState(false);
  const switcherOpen = useRef(false); switcherOpen.current = switcher;
  const [tools, setTools] = useState(false);
  const [find, setFind] = useState(null);
  const [dialog, setDialog] = useState(null);
  const [pins, setPins] = useState([]);
  const [historyUnavailable, setHistoryUnavailable] = useState(false);
  const [prefs, setPrefs] = useState(null);
  const delay = useRef(600);
  const ready = useRef(false);
  const preserve = useRef(null);
  const [toast, setToast] = useState(null);
  const closing = useRef(false);
  const refreshId = useRef(0);
  const editors = useRef({});
  const scroller = useRef(null);
  const positions = useRef({});
  const reopen = useRef(false);
  const remember = key => {
    const cursor = editors.current[key]?.cursor?.();
    if (cursor != null) positions.current[key] = { cursor, scroll: scroller.current?.scrollTop ?? 0 };
  };
  const titleInputs = useRef({});
  const deferredTitles = useRef({}); // auto titles that arrived while you were in the title field

  const setTabs = next => { tabsRef.current = typeof next === 'function' ? next(tabsRef.current) : next; setTabsState(tabsRef.current); };
  const update = (key, patch) => setTabs(all => all.map(t => t.key === key ? { ...t, ...patch } : t));
  const tabByKey = key => tabsRef.current.find(t => t.key === key);
  const say = useCallback(message => { setToast(message); clearTimeout(say.timer); say.timer = setTimeout(() => setToast(null), 2600); }, []);
  const refreshNotes = useCallback(() => {
    const request = ++refreshId.current;
    return api.list().then(list => { if (request === refreshId.current) setNotes(list); }).catch(error => say(String(error)));
  }, [say]);
  const refreshClosed = useCallback(() => api.closed().then(setClosed).catch(() => {}), []);
  // Closed notes are one list for the whole app (closed.rs); every window hears `closed-changed`.
  const recordClosed = tabs => { const ids = tabs.map(t => t?.id).filter(Boolean); if (ids.length) return api.recordClosed(ids).catch(() => {}); };

  // ── Saving ────────────────────────────────────────────────────────────────
  const saver = useMemo(() => createSaver({ api, get: tabByKey, update, delay: () => delay.current }), []);
  const checkpoint = useMemo(() => checkpointer(async value => {
    const resume = value?.resume ?? null;
    await invoke('checkpoint', { payload: resume ? null : value, resume, preserve: preserve.current });
    preserve.current = null;
  }, error => say('Recovery unavailable. ' + error)), [say]);
  const { queue, flush } = saver;
  const flushAll = useCallback(() => Promise.all(tabsRef.current.map(t => flush(t.key))), [flush]);

  const onBody = useCallback((key, body) => { update(key, { body }); queue(key, { body }); }, [queue]);
  const onTitle = (key, title) => {
    const tab = tabByKey(key);
    delete deferredTitles.current[key];
    update(key, { title, titleSource: title.trim() ? 'manual' : 'derived' });
    queue(key, { body: tab.body, title });
  };

  const onTitleBlur = key => {
    const title = deferredTitles.current[key];
    delete deferredTitles.current[key];
    if (title) update(key, title);
  };

  // ── Tabs ──────────────────────────────────────────────────────────────────
  const activate = (key, where = null) => {
    remember(activeRef.current);
    activeRef.current = key;
    setActiveKey(key);
    requestAnimationFrame(() => {
      if (activeRef.current !== key) return;
      const editor = editors.current[key], position = positions.current[key];
      if (position && where == null && editor?.cursor?.() !== position.cursor) editor?.restoreCursor?.(position.cursor);
      if (!document.querySelector('.find-bar input:focus, .note:not([hidden]) :focus, .switcher, dialog[open]')) {
        editor?.focus?.(where);
      }
      if (position && where == null && scroller.current) {
        scroller.current.scrollTop = position.scroll;
        // WebKit can scroll the caret into view after focus and textarea layout.
        // Restore the viewport after that pass unless the user already moved on.
        requestAnimationFrame(() => {
          if (activeRef.current === key && positions.current[key] === position &&
              editor?.cursor?.() === position.cursor && scroller.current) scroller.current.scrollTop = position.scroll;
        });
      }
    });
  };
  const canLeave = keys => {
    const failed = keys.find(key => tabByKey(key) && saver.hasEdits(key));
    if (failed == null) return true;
    activate(failed);
    setSwitcher(false);
    say('Note still open. Resolve the save issue first.');
    return false;
  };
  const newTab = useCallback((name = null) => {
    const tab = draftTab(name);
    setTabs(all => [...all, tab]);
    activate(tab.key, 'end');
  }, []);
  // `mode`: 'here' swaps the note shown in this tab, 'tab' opens a new tab,
  // 'window' a new window. A note already open in this window is just focused.
  const openNote = useCallback(async (id, mode = 'here') => {
    if (mode === 'window') return api.openWindow(id).catch(error => say(String(error)));
    const open = tabsRef.current.find(t => t.id === id);
    if (open) return activate(open.key);
    const origin = activeRef.current;
    let doc;
    try { doc = await api.read(id); } catch (error) { return say(String(error)); }
    if (mode === 'here' && tabByKey(origin)) {
      await flush(origin);
      if (!canLeave([origin])) return;
    }
    const existing = tabsRef.current.find(t => t.id === id);
    if (existing) return activate(existing.key);
    const tab = tabFromDoc(doc);
    const current = tabByKey(origin);
    api.forgetClosed(id).catch(() => {});
    if (current && activeRef.current === origin && (mode === 'here' || (isBlankDraft(current) && saver.clean(origin)))) {
      recordClosed([current]);
      setTabs(all => all.map(t => t.key === origin ? tab : t));
    } else {
      setTabs(all => [...all, tab]);
    }
    activate(tab.key, 'end');
  }, [flush, say]);
  const closeTab = useCallback(async (key, { record = true } = {}) => {
    await flush(key);
    if (!tabByKey(key) || !canLeave([key])) return;
    const all = tabsRef.current;
    const index = all.findIndex(t => t.key === key);
    const rest = all.filter(t => t.key !== key);
    if (record && !rest.length) return appWindow.close();
    if (record) recordClosed([tabByKey(key)]);
    if (!rest.length) { setTabs([]); return appWindow.close(); }
    setTabs(rest);
    if (activeRef.current === key) activate(rest[Math.min(index, rest.length - 1)].key);
  }, [flush]);
  // A trashed note can be open in this window or another one. Only drop
  // the saved revision that was actually moved. Keep newer edits recoverable.
  const removeTrashed = useCallback((id, revision) => {
    setNotes(all => all.filter(note => note.id !== id));
    const tab = tabsRef.current.find(t => t.id === id);
    if (!tab || tab.revision !== revision || !saver.clean(tab.key)) return;
    const all = tabsRef.current, rest = all.filter(t => t.key !== tab.key);
    setTabs(rest);
    if (!rest.length) newTab();
    else if (activeRef.current === tab.key) activate(rest[Math.min(all.indexOf(tab), rest.length - 1)].key);
  }, [saver, newTab]);

  const [rename, setRename] = useState(null);
  const [undo, setUndo] = useState([]);
  const [restoring, setRestoring] = useState(false);
  const acting = useRef(false);
  const tabMenu = useMenu(say);
  const switchCommands = useRef(null);

  useEffect(() => {
    if (!undo.length || restoring) return;
    const timer = setTimeout(() => setUndo([]), 12000);
    return () => clearTimeout(timer);
  }, [undo, restoring]);
  const restoreTrash = async () => {
    if (restoring) return;
    setRestoring(true);
    const remaining = [];
    let error;
    for (const token of undo) {
      try {
        if (!await invoke('undo_trash', { token })) error = 'Note restored, but its pin could not be restored.';
      } catch (e) { remaining.push(token); error = String(e); }
    }
    setRestoring(false);
    setUndo(remaining);
    refreshNotes();
    document.querySelector('.switcher-input')?.focus();
    say(error || (undo.length === 1 ? 'Note restored' : 'Notes restored'));
  };

  const checkSaved = note => {
    const tab = tabsRef.current.find(t => t.id === note.id);
    if (tab && !saver.clean(tab.key)) throw new Error('Save or resolve this note’s edits first.');
    if (tab && tab.revision !== note.revision) throw new Error('This note changed. Review it first.');
  };

  const manage = async (mode, selected) => {
    if (!selected.length || acting.current || restoring) return;
    const [note] = selected;
    const ids = selected.map(n => n.id);
    const receipts = [], removed = [];
    acting.current = true;
    try {
      if (mode === 'copy-link') { await api.copy('txt://note/' + note.id); say('Link copied'); return; }
      if (mode === 'reveal') return await api.reveal(note.id);
      if (mode === 'pin' || mode === 'unpin') {
        for (const id of ids) await invoke('set_pin', { id, pinned: mode === 'pin' });
        return;
      }
      selected.forEach(checkSaved);
      if (mode === 'rename') { setRename(note); return; }
      if (mode === 'duplicate') {
        const id = await invoke('duplicate_note', { id: note.id, expectedRevision: note.revision });
        setSwitcher(false);
        return await openNote(id, 'tab');
      }
      if (mode === 'export') {
        const count = await invoke('export_notes', { ids });
        if (count) say('Exported ' + count + (count === 1 ? ' note' : ' notes'));
        return;
      }
      if (mode !== 'trash') return;
      for (const target of selected) {
        checkSaved(target);
        const token = await api.trash(target.id, target.revision);
        if (token) receipts.push(token);
        removed.push(target.id);
        removeTrashed(target.id, target.revision);
      }
      return removed;
    } catch (error) {
      refreshNotes();
      const message = String(error).startsWith('conflict') ? 'This note changed. Review it before continuing.' : error.message || String(error);
      throw new Error((removed.length ? 'Moved ' + removed.length + ' of ' + ids.length + ' to Trash. ' : '') + message);
    } finally {
      acting.current = false;
      if (receipts.length) setUndo(prev => [...prev, ...receipts]);
      else if (removed.length) say('Moved to Trash');
    }
  };

  const renameNote = async title => {
    checkSaved(rename);
    const meta = await invoke('rename_note', { id: rename.id, title, expectedRevision: rename.revision });
    const tab = tabsRef.current.find(t => t.id === rename.id);
    if (tab && tab.revision === rename.revision && saver.clean(tab.key)) {
      update(tab.key, { title: meta.title, savedTitle: meta.title, titleSource: meta.title_source,
        savedTitleSource: meta.title_source, revision: meta.revision, modified: meta.modified });
    }
    refreshNotes();
  };

  const tabAction = async (mode, key) => {
    if (mode === 'close') return closeTab(key);
    if (mode === 'others' || mode === 'right') return closeOthers(key, mode === 'right');
    const tab = await ensureSaved(key);
    if (!tab) return;
    if (mode === 'move') {
      await api.openWindow(tab.id);
      if (tabByKey(key)?.id === tab.id && saver.clean(key)) await closeTab(key, { record: false });
      return;
    }
    return manage(mode, [tab]);
  };
  const showTabMenu = (event, tab) => {
    const all = tabsRef.current;
    tabMenu(event, [
      ['Close Tab', 'close'], ['Close Other Tabs', 'others', all.length > 1],
      ['Close Tabs to the Right', 'right', all.at(-1)?.key !== tab.key],
      ...(tab.id ? [['Move to New Window', 'move'], null, ...noteItems([tab], pins)] : []),
    ], mode => {
      const current = tabByKey(tab.key);
      if (mode === 'trash' && (!current || current.id !== tab.id || current.revision !== tab.revision ||
        current.body !== tab.body || current.title !== tab.title)) {
        return say('This note changed. Review it before moving it to Trash.');
      }
      return tabAction(mode, tab.key);
    });
  };

  const closeOthers = async (keep = activeRef.current, right = false) => {
    const all = tabsRef.current;
    const others = right ? all.slice(all.findIndex(t => t.key === keep) + 1) : all.filter(t => t.key !== keep);
    await Promise.all(others.map(t => flush(t.key)));
    const keys = others.map(t => t.key);
    if (!tabByKey(keep) || !canLeave(keys)) return;
    recordClosed(keys.map(tabByKey));
    setTabs(all => all.filter(t => !keys.includes(t.key)));
    if (keys.includes(activeRef.current)) activate(keep);
  };
  // Drag in the tab bar: `key` lands before or after the tab `by`.
  const moveTab = (key, by, after) => setTabs(all => {
    const moving = all.find(t => t.key === key), rest = all.filter(t => t.key !== key);
    const at = rest.findIndex(t => t.key === by);
    if (!moving || at < 0) return all;
    rest.splice(at + (after ? 1 : 0), 0, moving);
    return rest;
  });
  const reopenClosed = async () => {
    const [list, all] = await Promise.all([api.closed(), api.list()]);
    const exists = new Set(all.map(n => n.id)), here = new Set(tabsRef.current.map(t => t.id));
    const next = list.find(c => exists.has(c.id) && !here.has(c.id));
    if (next) openNote(next.id, 'tab'); else say('No closed notes to reopen');
  };
  const cycle = step => {
    const all = tabsRef.current;
    const index = all.findIndex(t => t.key === activeRef.current);
    if (all.length > 1) activate(all[(index + step + all.length) % all.length].key);
  };

  const ensureSaved = async key => {
    await flush(key);
    const tab = tabByKey(key);
    if (!canLeave([key]) || tab?.status === 'error') return null;
    if (!tab?.id) say('Type something first — an empty note isn’t saved.');
    return tab?.id ? tab : null;
  };
  const recover = async (key, action) => {
    try {
      if (action === 'reload') await saver.reload(key);
      else await flush(key, action);
      if (action === 'copy' && saver.clean(key)) say('Saved as a separate note');
    } catch (error) { say(String(error)); }
  };

  const openLink = useCallback(href => {
    let link;
    try { link = parseAppLink(href); } catch (error) { return say(error.message); }
    if (link.kind === 'txt') return openNote(link.id, 'tab');
    api.openExternal(link.path || link.href).catch(error => say(String(error)));
  }, [openNote, say]);

  // ── Window wiring ─────────────────────────────────────────────────────────
  useEffect(() => {
    const params = new URLSearchParams(location.search);
    const refreshPins = () => invoke('pins').then(ids => setPins(ids || [])).catch(e => say(String(e)));
    const apply = value => { setPrefs(value); reopen.current = !!value?.editor?.reopen; delay.current = value?.editor?.delay ?? 600; };
    const offHistory = listen('history-unavailable', event => setHistoryUnavailable(event.payload));
    invoke('history_unavailable').then(setHistoryUnavailable).catch(() => {});
    const offPins = listen('pins-changed', refreshPins);
    const offPrefs = listen('preferences-changed', event => apply(event.payload));
    invoke('preferences').then(apply).catch(e => say(String(e)));
    refreshPins();
    async function start() {
      let payload;
      try {
        payload = await invoke('recovery');
        const restored = payload != null && await restoreWindow(payload, api.read, tabFromDoc, draftTab);
        if (restored && restored.tabs.length) {
          ready.current = true;
          setTabs(restored.tabs.map(({ work, position, ...tab }) => {
            if (position) positions.current[tab.key] = position;
            return tab;
          }));
          for (const tab of restored.tabs) if (tab.work) queue(tab.key, tab.work);
          activate(restored.active);
          if (!restored.resume) say('Restored tabs after an unexpected exit');
          return;
        }
      } catch (error) {
        // Never overwrite an unread session with the new window's first
        // checkpoint. The backend moves the old row in the same transaction.
        preserve.current = payload == null ? 'retry' : 'damaged';
        say('Could not restore this window. ' + error);
      }
      ready.current = true;
      if (params.get('note')) openNote(params.get('note'), 'tab').then(() => { if (!tabsRef.current.length) newTab(); });
      else newTab(params.get('name'));
    }
    start();
    refreshClosed();
    return () => { offHistory.then(fn => fn()); offPins.then(fn => fn()); offPrefs.then(fn => fn()); };
  }, []);

  useEffect(() => {
    const keys = new Set(tabs.map(t => String(t.key)));
    for (const key of Object.keys(positions.current)) if (!keys.has(key)) delete positions.current[key];
    if (ready.current && !closing.current && tabs.length) checkpoint(snapshotWindow(tabs, activeKey));
  }, [tabs, activeKey, checkpoint]);

  useEffect(() => {
    if (!tools) return;
    const hide = e => { if (!e.target.closest('.note-tools')) setTools(false); };
    document.addEventListener('mousedown', hide);
    return () => document.removeEventListener('mousedown', hide);
  }, [tools]);

  useEffect(() => {
    const active = tabs.find(t => t.key === activeKey);
    appWindow.setTitle(active ? tabLabel(active) : 'txt').catch(() => {});
  }, [tabs, activeKey]);

  const showLibrary = async mode => {
    const tab = await ensureSaved(activeRef.current);
    if (tab && tab.key === activeRef.current) setDialog({ mode, tab });
  };
  const togglePin = async () => {
    const tab = await ensureSaved(activeRef.current);
    if (tab) await invoke('set_pin', { id: tab.id, pinned: !pins.includes(tab.id) });
  };
  const closeFind = () => { setFind(null); editors.current[activeRef.current]?.focus(null); };
  const handlers = useRef({});
  handlers.current = {
    find: () => setFind({ mode: 'find' }),
    replace: () => setFind({ mode: 'replace' }),
    'find-next': () => setFind({ step: 1 }),
    'find-prev': () => setFind({ step: -1 }),
    history: () => showLibrary('history'),
    backlinks: () => showLibrary('backlinks'),
    pin: togglePin,
    settings: () => invoke('show_settings'),
    capture: () => invoke('quick_capture'),
    'new-tab': () => newTab(),
    save: () => activeRef.current && flush(activeRef.current, tabByKey(activeRef.current)?.status === 'recovered' ? 'retry' : null),
    switch: () => { refreshNotes(); refreshClosed(); setSwitcher(true); },
    'close-tab': () => activeRef.current && closeTab(activeRef.current),
    'close-window': () => appWindow.close(),
    'next-tab': () => cycle(1),
    'prev-tab': () => cycle(-1),
    'copy-link': async () => { const tab = await ensureSaved(activeRef.current); if (tab) { await api.copy(`txt://note/${tab.id}`); say('Link copied'); } },
    reveal: async () => { const tab = await ensureSaved(activeRef.current); if (tab) await api.reveal(tab.id); },
    rename: () => tabAction('rename', activeRef.current),
    duplicate: () => tabAction('duplicate', activeRef.current),
    trash: () => tabAction('trash', activeRef.current),
    'reopen-closed': () => reopenClosed(),
  };
  useEffect(() => {
    const offMenu = listen('menu', event => {
      // Native menu accelerators also fire while the webview is modal.
      const modal = document.querySelector('dialog[open]');
      if (modal && (modal.getAttribute('aria-busy') === 'true' || !modal.classList.contains('library-dialog')
        || !['history', 'backlinks'].includes(event.payload))) return;
      if (switcherOpen.current) return switchCommands.current?.(event.payload);
      return Promise.resolve(handlers.current[event.payload]?.()).catch(error => say(String(error)));
    }, { target: { kind: 'WebviewWindow', label: appWindow.label } });
    const offChanged = listen('notes-changed', async ({ payload }) => {
      if (switcherOpen.current) refreshNotes();
      if (payload.by === appWindow.label) return;
      if (payload.trashed_revision) return removeTrashed(payload.id, payload.trashed_revision);
      // Only tabs with nothing unsaved: one you're typing in keeps your text,
      // and its next save gets the conflict banner instead.
      const clean = t => t && saver.clean(t.key);
      for (const tab of tabsRef.current.filter(t => t.id === payload.id && clean(t))) {
        try {
          const doc = await api.read(tab.id);
          const current = tabByKey(tab.key);
          // Checked again: you may have typed while the file was being read.
          if (!clean(current) || current.revision !== tab.revision || doc.revision === current.revision) continue;
          const version = { created: doc.created, modified: doc.modified, revision: doc.revision, savedTitle: doc.title, savedTitleSource: doc.title_source };
          // An auto title changes only the front matter: keep the editor (and
          // its caret and undo history) when the text is what's on screen.
          // Nor does it land in a title field you're in: it waits until you leave.
          if (doc.body === current.body) {
            const title = { title: doc.title, titleSource: doc.title_source };
            if (document.activeElement === titleInputs.current[tab.key]) { deferredTitles.current[tab.key] = title; update(tab.key, version); }
            else update(tab.key, { ...title, ...version });
          } else update(tab.key, { body: doc.body, savedBody: doc.body, title: doc.title, titleSource: doc.title_source, ...version, loadKey: current.loadKey + 1 });
        } catch (error) {
          if (tabByKey(tab.key) === tab && clean(tab)) update(tab.key, { status: 'error', error: String(error) });
        }
      }
    });
    const offClosed = listen('closed-changed', refreshClosed);
    const offClose = appWindow.onCloseRequested(async event => {
      if (closing.current) return event.preventDefault();
      closing.current = true;
      let accepted = false;
      try {
        await flushAll();
        if (!canLeave(tabsRef.current.map(t => t.key))) return event.preventDefault();
        await api.flushEmbeddings().catch(() => {});
        if (!canLeave(tabsRef.current.map(t => t.key))) return event.preventDefault();
        if (ready.current) {
          remember(activeRef.current);
          const resume = reopen.current && !quick && snapshotWindow(tabsRef.current, activeRef.current, positions.current);
          await checkpoint(resume ? { resume } : null);
        }
        if (!canLeave(tabsRef.current.map(t => t.key))) return event.preventDefault();
        recordClosed(tabsRef.current);
        accepted = true;
      } catch (error) {
        event.preventDefault();
        say(String(error));
      } finally {
        closing.current = false;
        if (!accepted && ready.current) await checkpoint(snapshotWindow(tabsRef.current, activeRef.current));
      }
    });
    const onKey = e => {
      if (e.isComposing || document.querySelector('dialog[open], .switcher')) return;
      if (document.querySelector('.tab-menu, .bubble-link, .bubble-submenu')) return;
      if (e.target.closest?.('.find-bar') && e.key === 'Enter') return;
      if (e.key === 'Escape') {
        if (document.querySelector('.tool-menu')) return setTools(false);
        if (document.querySelector('.find-bar')) return closeFind();
      }
      if (quick && ((e.metaKey && e.key === 'Enter' && !document.querySelector('.tool-menu')) || e.key === 'Escape')) {
        e.preventDefault();
        e.stopPropagation();
        return appWindow.close();
      }
      if (e.metaKey && /^[1-9]$/.test(e.key)) {
        const all = tabsRef.current, target = e.key === '9' ? all.at(-1) : all[Number(e.key) - 1];
        if (target) { e.preventDefault(); activate(target.key); }
      }
    };
    const onBlur = () => flushAll();
    window.addEventListener('keydown', onKey, quick);
    window.addEventListener('blur', onBlur);
    const onFocus = () => { if (switcherOpen.current) refreshNotes(); };
    window.addEventListener('focus', onFocus);
    return () => {
      offMenu.then(f => f()); offChanged.then(f => f()); offClosed.then(f => f()); offClose.then(f => f());
      window.removeEventListener('keydown', onKey, quick);
      window.removeEventListener('blur', onBlur);
      window.removeEventListener('focus', onFocus);
    };
  }, [flushAll, refreshNotes, refreshClosed, removeTrashed]);

  const openIds = useMemo(() => new Set(tabs.map(t => t.id).filter(Boolean)), [tabs]);
  const active = tabs.find(t => t.key === activeKey);
  const style = prefs?.editor;
  const pinned = pins.includes(active?.id);
  const action = name => { setTools(false); Promise.resolve(handlers.current[name]?.()).catch(e => say(String(e))); };
  return <div className={quick ? 'app-shell quick' : 'app-shell'} style={style && {
    '--editor-font': { serif: 'Georgia, serif', mono: 'ui-monospace, Menlo, monospace', system: 'inherit' }[style.font],
    '--editor-size': style.size + 'px', '--editor-width': style.width + 'px',
  }}>
    <TabBar tabs={tabs} activeKey={activeKey} label={tabLabel} onActivate={activate} onClose={key => closeTab(key)} onNew={() => newTab()}
      onMove={moveTab} onCloseOthers={closeOthers} onMenu={showTabMenu}>
      <div className="bar-spacer" data-tauri-drag-region />
      <div className="note-tools">
        <button className="bar-button" aria-label="Note actions" aria-expanded={tools} title="Note actions" onClick={() => setTools(!tools)}>
          {pinned ? <Pin size={14} fill="currentColor"/> : <Ellipsis size={16}/>}
        </button>
        {tools && <div className="tool-menu">
          {[[Pin, pinned ? 'Unpin note' : 'Pin note', 'pin', '⇧⌘P'], [History, 'Version history', 'history', '⇧⌘H'],
            [Link2, 'Backlinks', 'backlinks', '⇧⌘B'], [Search, 'Find and replace', 'replace', '⌥⌘F'],
            ...quick ? [] : [[SquarePen, 'Quick capture', 'capture', style && style.shortcut !== 'off' && !prefs.shortcut_error ? '⌃⌥⌘' + style.shortcut : '']],
            [Settings2, 'Settings', 'settings', '⌘,']].map(([Icon, label, name, keys]) =>
              <button key={name} onClick={() => action(name)}><Icon size={14}/>{label}<kbd>{keys}</kbd></button>)}
        </div>}
      </div>
      <ThemeButton />
      <button className="bar-button switch-button" aria-label="Open note (⌘P)" title="Open note (⌘P)" onClick={() => handlers.current.switch()}><Search size={14} /><kbd>⌘P</kbd></button>
    </TabBar>

    {find && active && <FindBar editor={() => editors.current[activeKey]} tab={active} request={find} close={closeFind}/>}
    <main className="note-scroll" ref={scroller}>
      {tabs.map(tab => <article key={tab.key} className="note" hidden={tab.key !== activeKey}>
        {tab.status === 'recovered' && <div className="banner" role="alert">
          <span>Recovered unsaved edits. Review them before saving.</span>
          <button onClick={() => recover(tab.key, 'retry')}>Save edits</button>
          {tab.id ? <button onClick={() => recover(tab.key, 'reload')}>Load from disk</button>
            : <button onClick={() => setDialog({ mode: 'discard', tab })}>Discard draft…</button>}
        </div>}
        {(tab.status === 'conflict' || tab.status === 'error') && <div className="banner" role="alert">
          <span>{tab.status === 'conflict' ? 'This note changed elsewhere. Your edits are still here.' : tab.error}</span>
          <button onClick={() => recover(tab.key, 'copy')}>Save a copy</button>
          {tab.status === 'conflict' ? <>
            {tab.conflictRevision && <button onClick={() => recover(tab.key, 'overwrite')}>Keep mine</button>}
            <button onClick={() => recover(tab.key, 'reload')}>Load theirs</button>
          </> : <button onClick={() => recover(tab.key, tab.id && !saver.hasEdits(tab.key) ? 'reload' : 'retry')}>Retry</button>}
        </div>}
        <input className="note-title" ref={el => { titleInputs.current[tab.key] = el; }} value={tab.titleSource === 'derived' ? '' : tab.title} placeholder="Title"
          aria-label="Title" spellCheck={false} onChange={e => onTitle(tab.key, e.target.value)} onBlur={() => onTitleBlur(tab.key)}
          onKeyDown={e => { if (e.key === 'Enter' || e.key === 'ArrowDown') { e.preventDefault(); editors.current[tab.key]?.focus('start'); } }} />
        {tab.kind === 'txt'
          ? <PlainText font={style?.font} size={style?.size} visible={tab.key === activeKey} key={`${tab.key}:${tab.loadKey}`} ref={el => { editors.current[tab.key] = el; }} body={tab.body} onChange={body => onBody(tab.key, body)} />
          : <RichText key={`${tab.key}:${tab.loadKey}`} ref={el => { editors.current[tab.key] = el; }} body={tab.body} visible={tab.key === activeKey}
              placeholder="Write something…" onChange={body => onBody(tab.key, body)} onOpenLink={openLink} copy={text => api.copy(text)} />}
      </article>)}
    </main>

    <footer className="status-bar">
      {active && <>
        {historyUnavailable && <span role="alert" title="Notes still save to disk. Some versions may be missing.">History unavailable</span>}
        {quick && <button className="capture-done" onClick={() => appWindow.close()}>Done ⌘↵</button>}
        <span role="status">{{ recovered: 'Recovered', saved: active.id ? 'Saved' : 'New note', dirty: 'Edited', conflict: 'Not saved', error: 'Not saved' }[active.status]}</span>
        <Stats key={active.key} tab={active} editor={() => editors.current[active.key]}/>
        <span>{active.kind === 'txt' ? 'Plain text' : 'Markdown'}</span>
      </>}
    </footer>

    {dialog?.mode === 'discard' ? <DiscardDraft onClose={() => setDialog(null)} onDiscard={() => {
      setDialog(null);
      const key = dialog.tab.key;
      if (!saver.discardDraft(key)) return;
      const rest = tabsRef.current.filter(t => t.key !== key);
      setTabs(rest);
      if (rest.length) activate(rest[0].key);
      else newTab();
    }}/> : dialog && <LibraryDialog key={[dialog.mode, dialog.tab.key, dialog.tab.revision].join(':')} {...dialog} onClose={() => setDialog(null)} onOpen={id => { setDialog(null); openNote(id, 'tab'); }}
      onRestore={doc => {
        const tab = tabByKey(dialog.tab.key);
        if (tab?.revision === dialog.tab.revision && saver.clean(tab.key)) {
          update(tab.key, { ...tabFromDoc(doc), key: tab.key, loadKey: tab.loadKey + 1 });
        }
        setDialog(null);
        say('Version restored');
      }}/>}
    {rename && <Rename note={rename} onSave={renameNote} onClose={() => {
      setRename(null);
      requestAnimationFrame(() => document.querySelector('.switcher-input')?.focus());
    }}/>}
    {switcher && <Switcher commands={switchCommands} onAction={manage} pins={pins} meaningEnabled={prefs?.meaning === true} notes={notes} closed={closed} openIds={openIds} api={api} onClose={() => { setSwitcher(false); requestAnimationFrame(() => editors.current[activeRef.current]?.focus?.(null)); }}
      onPick={(id, mode) => { setSwitcher(false); openNote(id, mode); }}
      onCreate={name => { setSwitcher(false); newTab(name); }} />}
    {undo.length > 0 && <div className="toast undo" role="status">
      {undo.length === 1 ? 'Moved to Trash' : undo.length + ' notes moved to Trash'}
      <button disabled={restoring} onClick={restoreTrash}>Undo</button>
    </div>}
    {toast && <div className="toast" style={undo.length ? { bottom: 64 } : undefined} role="status">{toast}</div>}
  </div>;
}

function DiscardDraft({ onClose, onDiscard }) {
  const ref = useRef(null);
  useEffect(() => { ref.current.showModal(); }, []);
  return <dialog ref={ref} className="library" aria-labelledby="discard-title" onCancel={onClose}>
    <header><h2 id="discard-title">Discard recovered draft?</h2></header>
    <p>This unsaved text will be removed. You can’t undo this.</p>
    <footer><button onClick={onClose}>Cancel</button><button className="primary" onClick={onDiscard}>Discard draft</button></footer>
  </dialog>;
}

// `.txt` notes stay plain text: no Markdown parsing, so saving never rewrites
// a character you didn't type.
const PlainText = React.forwardRef(function PlainText({ body, onChange, font, size, visible }, ref) {
  const area = useRef(null);
  const [marks, setMarks] = useState(null);
  const mirror = useRef(null);
  useEffect(() => { if (marks?.reveal) mirror.current?.querySelector('.current')?.scrollIntoView({ block: 'nearest' }); }, [marks]);
  const fit = () => {
    const el = area.current;
    if (!el || !el.clientWidth) return;
    const parent = el.closest('.note-scroll'), top = parent.scrollTop;
    el.style.height = 'auto';
    el.style.height = el.scrollHeight + 'px';
    if (top) parent.scrollTop = top;
  };
  React.useLayoutEffect(() => { if (visible) fit(); }, [font, size, visible]);
  const ending = useRef(body.match(/\r\n|\r|\n/)?.[0] || '\n');
  useEffect(() => {
    const el = area.current;
    let width = 0;
    const observer = new ResizeObserver(() => {
      if (el.clientWidth !== width) {
        width = el.clientWidth;
        if (width) fit();
      }
    });
    observer.observe(el);
    fit();
    return () => observer.disconnect();
  }, []);
  React.useImperativeHandle(ref, () => ({
    cursor: () => area.current?.selectionStart,
    restoreCursor: pos => area.current?.setSelectionRange(pos, pos),
    find: (query, exact) => matches(area.current.value, query, exact),
    highlight: (ranges, active, reveal) => { if (area.current) setMarks(ranges.length ? { ranges, active, reveal, text: area.current.value } : null); },
    replace: (ranges, replacement) => {
      const el = area.current;
      const text = replaceRanges(el.value, ranges, replacement);
      const focus = document.activeElement;
      el.focus({ preventScroll: true });
      el.select();
      document.execCommand(text ? 'insertText' : 'delete', false, text);
      if (el.value !== text) {
        el.value = text;
        fit();
        onChange(text.replaceAll('\n', ending.current));
      }
      focus?.focus({ preventScroll: true });
    },
    focus: where => { const el = area.current; el?.focus(); if (el && where === 'start') el.setSelectionRange(0, 0); else if (el && where === 'end') el.setSelectionRange(el.value.length, el.value.length); },
  }), []);
  return <div className="plain-wrap">
    {marks && <div ref={mirror} className="plain-body find-mirror" aria-hidden="true">
      {marks.ranges.map(({ from, to }, i) => <React.Fragment key={from}>
        {marks.text.slice(i ? marks.ranges[i - 1].to : 0, from)}
        <mark className={i === marks.active ? 'match current' : 'match'}>{marks.text.slice(from, to)}</mark>
      </React.Fragment>)}{marks.text.slice(marks.ranges.at(-1).to)}
    </div>}
    <textarea ref={area} className="plain-body" defaultValue={body} spellCheck aria-label="Note body" placeholder="Write something…"
    onChange={e => { fit(); onChange(e.target.value.replaceAll('\n', ending.current)); }} /></div>;
});
